//! Streaming speaker diarization with Nemotron-3-Diarization on the Neural Engine.
//!
//! Ported from predict-woo/nemotron-diarization-coreml @ 859056f (Apache-2.0, see
//! `THIRD-PARTY-LICENSES.md`), trimmed to the streaming path Simbi runs. The
//! chunking, front end and speaker cache reproduce the Hugging Face streaming
//! forward step for step: keep the arithmetic identical, because the port is
//! verified frame for frame.

mod accelerate;
mod bundle;
mod encoder;
mod features;
mod mode;
mod speaker_cache;
mod topk;

use std::path::Path;

pub use mode::StreamingMode;

use bundle::ModelBundle;
use encoder::Encoder;
use features::{ChunkEdge, Embedder, FeatureExtractor, MEL_BANDS};
use mode::chunk_start;
use speaker_cache::SpeakerCache;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid model bundle: {0}")]
    InvalidBundle(String),
    #[error("invalid state: {0}")]
    InvalidState(String),
    #[error("model error: {0}")]
    Model(#[from] simbi_coreml::Error),
    #[error("model error: unexpected {0}")]
    Unexpected(String),
}

impl Error {
    fn unreadable(path: &Path, error: &dyn std::fmt::Display) -> Self {
        Self::InvalidBundle(format!("{}: {error}", path.display()))
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Listens to 16 kHz mono audio and says who is speaking.
///
/// Push audio in blocks of any size. Whenever a chunk and its look-ahead have
/// arrived, one encoder step runs and the chunk's speaker logits come back: one
/// row per 10 ms, one column per speaker, in order of first arrival. The sigmoid
/// of a logit is the probability that the speaker is talking.
pub struct StreamingDiarizer {
    mode: StreamingMode,
    speakers: usize,
    /// Mel frames per embedding.
    factor: usize,
    features: FeatureExtractor,
    embedder: Embedder,
    encoder: Encoder,
    cache: SpeakerCache,
    stream: Stream,
}

/// How far into the audio the diarizer is.
#[derive(Default)]
struct Stream {
    /// Samples still needed, starting at `offset`.
    audio: Vec<f32>,
    offset: usize,
    /// First mel frame of the next chunk; 0 until the first chunk ran.
    next_mel_frame: usize,
    finished: bool,
}

impl Stream {
    fn end(&self) -> usize {
        self.offset + self.audio.len()
    }

    fn started(&self) -> bool {
        self.next_mel_frame > 0
    }

    fn discard_before(&mut self, sample: usize) {
        if let Some(done) = sample.checked_sub(self.offset) {
            self.audio.drain(..done);
            self.offset = sample;
        }
    }
}

impl StreamingDiarizer {
    /// Loads a model bundle. Blocks: the first load on a machine compiles the model
    /// for the Neural Engine (about a minute, then cached by macOS); later loads
    /// take under a second.
    pub fn load(bundle: &Path, mode: StreamingMode) -> Result<Self> {
        let bundle = ModelBundle::open(bundle)?;
        let config = &bundle.config;
        if config.model_layout != "ane" {
            return Err(Error::InvalidBundle(format!(
                "model layout {}: only Neural Engine bundles run here",
                config.model_layout
            )));
        }
        let cache = &config.speaker_cache;
        let longest_step = cache.speaker_cache_length + cache.fifo_length + mode.chunk_length() + mode.right_context();
        if longest_step > config.max_sequence_length {
            return Err(Error::InvalidBundle(format!(
                "model length {} is shorter than the longest step, {longest_step}",
                config.max_sequence_length
            )));
        }
        Ok(Self {
            mode,
            speakers: config.num_speakers,
            factor: config.subsampling_factor,
            features: FeatureExtractor::new(&bundle.window, &bundle.mel_filters),
            embedder: Embedder::new(&bundle.stacking_weight, config.hidden_size, config.subsampling_factor),
            encoder: Encoder::load(&bundle.encoder_path(), config)?,
            cache: SpeakerCache::new(cache.clone(), config.hidden_size, config.num_speakers, bundle.silence_embedding),
            stream: Stream::default(),
        })
    }

    pub fn speakers(&self) -> usize {
        self.speakers
    }

    /// Runs the model once so that the first real step isn't slow.
    pub fn warm_up(&mut self) -> Result<()> {
        self.encoder.warm_up()
    }

    /// Forgets the stream and everyone in it. The model stays loaded.
    pub fn reset(&mut self) {
        self.cache.clear();
        self.stream = Stream::default();
    }

    /// Appends audio and scores every chunk that is now complete.
    pub fn push(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
        if self.stream.finished {
            return Err(Error::InvalidState("push after finish".into()));
        }
        self.stream.audio.extend_from_slice(samples);
        let mut logits = Vec::new();
        let look_ahead = self.mode.right_context();
        let advance = self.mode.chunk_length() * self.factor;
        if !self.stream.started() {
            let end = self.mode.first_chunk_samples(self.factor);
            if self.stream.end() < end {
                return Ok(logits);
            }
            logits.extend(self.step(0, end, ChunkEdge::First, look_ahead)?);
            self.stream.next_mel_frame = advance;
        }
        loop {
            let start = chunk_start(self.stream.next_mel_frame);
            let end = start + self.mode.chunk_samples(self.factor);
            self.stream.discard_before(start);
            if self.stream.end() < end {
                return Ok(logits);
            }
            logits.extend(self.step(start, end, ChunkEdge::Middle, look_ahead)?);
            self.stream.next_mel_frame += advance;
        }
    }

    /// Ends the stream and scores what is left of it, without look-ahead.
    /// [`StreamingDiarizer::reset`] starts a new one.
    pub fn finish(&mut self) -> Result<Vec<f32>> {
        if self.stream.finished {
            return Err(Error::InvalidState("finish called twice".into()));
        }
        self.stream.finished = true;
        let end = self.stream.end();
        match (self.stream.started(), end) {
            (false, 0) => Ok(Vec::new()),
            // Shorter than one chunk: a single centred one.
            (false, _) => self.step(0, end, ChunkEdge::First, 0),
            (true, _) => self.step(chunk_start(self.stream.next_mel_frame), end, ChunkEdge::Last, 0),
        }
    }

    /// One encoder step over the samples `start..end`, whose last `look_ahead`
    /// embeddings only inform the ones before them.
    fn step(&mut self, start: usize, end: usize, edge: ChunkEdge, look_ahead: usize) -> Result<Vec<f32>> {
        let audio = &self.stream.audio[start - self.stream.offset..end - self.stream.offset];
        let features = self.features.extract(audio, edge);
        if features.is_empty() {
            return Ok(Vec::new());
        }
        let mel_frames = features.len() / MEL_BANDS;
        let embeddings = self.embedder.embed(&features);
        let frames = mel_frames.div_ceil(self.factor);
        let scored = frames
            .checked_sub(look_ahead)
            .filter(|scored| *scored > 0)
            .ok_or_else(|| Error::InvalidState("a chunk without scored frames".into()))?;

        let context = self.cache.context_frames();
        let [cached, queued] = self.cache.context();
        let logits = self.encoder.run(&[cached, queued, &embeddings])?;
        let hidden = embeddings.len() / frames;
        self.cache.push(&embeddings[..scored * hidden], || pooled_probabilities(&logits, self.factor, self.speakers));

        // The chunk's own frames, without the padding of the last stack.
        let rows = (scored * self.factor).min(mel_frames);
        let first = context * self.factor * self.speakers;
        Ok(logits[first..first + rows * self.speakers].to_vec())
    }
}

/// Speaker probabilities per embedding: the mean over its logit frames, added up
/// in order and then divided, as the original's `avg_pool1d` does.
fn pooled_probabilities(logits: &[f32], factor: usize, speakers: usize) -> Vec<f32> {
    let mut pooled = Vec::with_capacity(logits.len() / factor);
    for group in logits.chunks_exact(factor * speakers) {
        pooled.extend((0..speakers).map(|speaker| {
            let probabilities = group.iter().skip(speaker).step_by(speakers).map(|&logit| sigmoid(logit));
            probabilities.reduce(|sum, p| sum + p).unwrap_or(0.0) / factor as f32
        }));
    }
    pooled
}

/// The probability a logit stands for.
pub fn sigmoid(logit: f32) -> f32 {
    1.0 / (1.0 + (-logit).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pooling_averages_each_speaker_over_its_frames() {
        // Two logit frames per embedding, two speakers.
        let logits = [0.0, f32::INFINITY, 0.0, f32::NEG_INFINITY];
        assert_eq!(pooled_probabilities(&logits, 2, 2), [0.5, 0.5]);
    }
}
