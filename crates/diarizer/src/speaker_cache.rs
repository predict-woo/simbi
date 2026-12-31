//! The model's memory of who has spoken: a queue of recent frames and, behind
//! it, a cache of the frames that identify each speaker best.
//!
//! A port of `Nemotron3DiarizationSpeakerCache` (batch size 1). The arithmetic
//! follows the original operation by operation, because the cache decides what
//! the model sees next: one different rounding changes every later frame.

use std::ops::Range;

use crate::bundle::SpeakerCacheConfig;
use crate::topk;

/// What the encoder saw for each frame: an embedding and, once scored, the
/// probability of every speaker.
pub struct SpeakerCache {
    config: SpeakerCacheConfig,
    hidden: usize,
    speakers: usize,
    silence_embedding: Vec<f32>,
    min_positive_scores: usize,
    strong_boost_count: usize,
    weak_boost_count: usize,

    cached_embeddings: Vec<f32>,
    cached_probabilities: Vec<f32>,
    queued_embeddings: Vec<f32>,
    /// Once compressed, the cache keeps the probabilities its frames were chosen
    /// with instead of the latest ones.
    is_compressed: bool,
}

impl SpeakerCache {
    pub fn new(config: SpeakerCacheConfig, hidden: usize, speakers: usize, silence_embedding: Vec<f32>) -> Self {
        let budget = (config.speaker_cache_length / speakers - config.silence_frames_per_speaker) as f64;
        let share = |rate: f64| (budget * rate).floor() as usize;
        Self {
            min_positive_scores: share(config.min_positive_scores_rate),
            strong_boost_count: share(config.strong_boost_rate),
            weak_boost_count: share(config.weak_boost_rate),
            config,
            hidden,
            speakers,
            silence_embedding,
            cached_embeddings: Vec::new(),
            cached_probabilities: Vec::new(),
            queued_embeddings: Vec::new(),
            is_compressed: false,
        }
    }

    pub fn clear(&mut self) {
        self.cached_embeddings.clear();
        self.cached_probabilities.clear();
        self.queued_embeddings.clear();
        self.is_compressed = false;
    }

    /// Embeddings the encoder reads before the new chunk: the cache, then the queue.
    pub fn context(&self) -> [&[f32]; 2] {
        [&self.cached_embeddings, &self.queued_embeddings]
    }

    pub fn context_frames(&self) -> usize {
        self.cached_frames() + self.queued_frames()
    }

    fn cached_frames(&self) -> usize {
        self.cached_embeddings.len() / self.hidden
    }

    fn queued_frames(&self) -> usize {
        self.queued_embeddings.len() / self.hidden
    }

    fn frames_to_move(&self, queued: usize) -> usize {
        match queued.checked_sub(self.config.fifo_length) {
            None | Some(0) => 0,
            Some(excess) => self.config.speaker_cache_update_period.max(excess).min(queued),
        }
    }

    /// Queues a chunk's scored frames. `probabilities` (frames x speakers) cover the
    /// whole encoder input: [`SpeakerCache::context`], then the chunk. They are only
    /// called for when the queue overflows into the cache.
    pub fn push(&mut self, chunk: &[f32], probabilities: impl FnOnce() -> Vec<f32>) {
        let cached = self.cached_frames();
        self.queued_embeddings.extend_from_slice(chunk);
        let moved = self.frames_to_move(self.queued_frames());
        if moved == 0 {
            return;
        }

        let latest = probabilities();
        if !self.is_compressed {
            self.cached_probabilities = latest[..cached * self.speakers].to_vec();
        }
        self.cached_probabilities.extend_from_slice(&latest[self.probability_rows(cached..cached + moved)]);
        self.cached_embeddings.extend(self.queued_embeddings.drain(..moved * self.hidden));

        if self.cached_frames() > self.config.speaker_cache_length {
            self.compress();
        }
    }

    fn probability_rows(&self, frames: Range<usize>) -> Range<usize> {
        frames.start * self.speakers..frames.end * self.speakers
    }

    fn compress(&mut self) {
        let kept = self.frames_to_keep(&self.cached_probabilities);
        let mut embeddings = Vec::with_capacity(kept.len() * self.hidden);
        let mut probabilities = Vec::with_capacity(kept.len() * self.speakers);
        for frame in kept {
            match frame {
                Some(frame) => {
                    embeddings.extend_from_slice(&self.cached_embeddings[frame * self.hidden..][..self.hidden]);
                    probabilities
                        .extend_from_slice(&self.cached_probabilities[frame * self.speakers..][..self.speakers]);
                }
                None => {
                    embeddings.extend_from_slice(&self.silence_embedding);
                    probabilities.resize(probabilities.len() + self.speakers, 0.0);
                }
            }
        }
        self.cached_embeddings = embeddings;
        self.cached_probabilities = probabilities;
        self.is_compressed = true;
    }

    /// The frames a compressed cache holds, grouped by speaker in arrival order.
    /// `None` is the learned silence embedding.
    fn frames_to_keep(&self, probabilities: &[f32]) -> Vec<Option<usize>> {
        let frames = probabilities.len() / self.speakers;
        let mut scores = self.frame_scores(probabilities);
        let latest_boost = self.config.latest_frames_score_boost as f32;
        for score in scores.iter_mut().skip(self.config.speaker_cache_length * self.speakers) {
            *score += latest_boost;
        }
        self.boost_best(&mut scores, self.strong_boost_count, (-2.0 * 0.5f64.ln()) as f32);
        self.boost_best(&mut scores, self.weak_boost_count, (-(0.5f64.ln())) as f32);

        // Speaker by speaker, each followed by its silence frames, which always win a place.
        let rows = frames + self.config.silence_frames_per_speaker;
        let mut by_speaker = vec![f32::INFINITY; rows * self.speakers];
        for (speaker, column) in by_speaker.chunks_exact_mut(rows).enumerate() {
            for (frame, score) in column[..frames].iter_mut().enumerate() {
                *score = scores[frame * self.speakers + speaker];
            }
        }

        let best = topk::largest(&by_speaker, self.config.speaker_cache_length);
        let places = best.len();
        // Frames nobody spoke in don't earn a place: silence fills the rest, after the speakers.
        let mut chosen = best.into_iter().filter(|&i| by_speaker[i] != f32::NEG_INFINITY).collect::<Vec<_>>();
        chosen.sort_unstable();
        let mut kept = chosen.into_iter().map(|i| Some(i % rows).filter(|&frame| frame < frames)).collect::<Vec<_>>();
        kept.resize(places, None);
        kept
    }

    /// How well each frame identifies each speaker: high when the speaker is alone
    /// and certain, `-inf` when they are not speaking.
    fn frame_scores(&self, probabilities: &[f32]) -> Vec<f32> {
        let threshold = self.config.prediction_score_threshold as f32;
        let log_half = 0.5f64.ln() as f32;
        let mut scores = Vec::with_capacity(probabilities.len());
        for frame in probabilities.chunks_exact(self.speakers) {
            let log_absent = |p: &f32| (1.0 - p).max(threshold).ln();
            // Sequential, the order `torch.sum` adds in.
            let all_absent = frame.iter().map(log_absent).reduce(|sum, value| sum + value).unwrap_or(0.0);
            scores.extend(frame.iter().map(|p| {
                let score = p.max(threshold).ln() - log_absent(p) + all_absent - log_half;
                if *p > 0.5 { score } else { f32::NEG_INFINITY }
            }));
        }
        // A speaker with enough frames of their own drops the ones they share.
        for speaker in 0..self.speakers {
            let own = |scores: &[f32]| scores.iter().skip(speaker).step_by(self.speakers).filter(|s| **s > 0.0).count();
            if own(&scores) >= self.min_positive_scores {
                for score in scores.iter_mut().skip(speaker).step_by(self.speakers).filter(|s| **s <= 0.0) {
                    *score = f32::NEG_INFINITY;
                }
            }
        }
        scores
    }

    /// Raises the `count` highest scores of every speaker.
    fn boost_best(&self, scores: &mut [f32], count: usize, boost: f32) {
        for speaker in 0..self.speakers {
            let column = scores.iter().skip(speaker).step_by(self.speakers).copied().collect::<Vec<_>>();
            for frame in topk::largest(&column, count) {
                scores[frame * self.speakers + speaker] += boost;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIDDEN: usize = 1;
    const SPEAKERS: usize = 2;

    /// Room for 4 queued and 8 cached frames, one of them silence per speaker.
    fn cache() -> SpeakerCache {
        let config = SpeakerCacheConfig {
            fifo_length: 4,
            speaker_cache_update_period: 3,
            speaker_cache_length: 8,
            silence_frames_per_speaker: 1,
            prediction_score_threshold: 0.25,
            latest_frames_score_boost: 0.05,
            strong_boost_rate: 0.75,
            weak_boost_rate: 1.5,
            min_positive_scores_rate: 0.5,
        };
        SpeakerCache::new(config, HIDDEN, SPEAKERS, vec![-1.0])
    }

    /// Pushes `frames` numbered frames in which only `speaker` talks.
    fn push(cache: &mut SpeakerCache, first: usize, frames: usize, speaker: usize) {
        let chunk = (first..first + frames).map(|i| i as f32).collect::<Vec<_>>();
        let rows = cache.context_frames() + frames;
        cache.push(&chunk, || (0..rows * SPEAKERS).map(|i| if i % SPEAKERS == speaker { 0.9 } else { 0.1 }).collect());
    }

    #[test]
    fn frames_wait_in_the_queue_until_it_overflows() {
        let mut cache = cache();
        cache.push(&[0.0, 1.0, 2.0, 3.0], || panic!("no probabilities needed yet"));
        assert!(cache.context()[0].is_empty());
        push(&mut cache, 4, 1, 0);
        assert_eq!(cache.context(), [&[0.0, 1.0, 2.0][..], &[3.0, 4.0][..]]);
    }

    #[test]
    fn an_overfull_cache_keeps_its_length_and_a_silence_frame_per_speaker() {
        let mut cache = cache();
        for step in 0..8 {
            push(&mut cache, step * 3, 3, 0);
        }
        let [cached, _] = cache.context();
        assert_eq!(cached.len(), 8);
        assert!(cached.iter().filter(|e| **e == -1.0).count() >= SPEAKERS);
        assert!(cached.iter().any(|e| *e >= 0.0));
    }

    #[test]
    fn clearing_forgets_everything() {
        let mut cache = cache();
        for step in 0..8 {
            push(&mut cache, step * 3, 3, 1);
        }
        cache.clear();
        assert_eq!(cache.context_frames(), 0);
    }
}
