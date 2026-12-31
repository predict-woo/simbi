//! From samples to the encoder's input embeddings.

use crate::accelerate::{self, DFT_LENGTH, RealDft};

pub const FFT_SIZE: usize = DFT_LENGTH;
pub const HOP: usize = 160;
pub const WINDOW: usize = 400;
pub const MEL_BANDS: usize = 128;
pub const FFT_BINS: usize = FFT_SIZE / 2 + 1;

const PREEMPHASIS: f32 = 0.97;
/// Keeps the logarithm finite: 2^-24.
const LOG_GUARD: f32 = 1.0 / 16_777_216.0;

/// Where a chunk sits in the stream, which decides how its edges are padded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChunkEdge {
    /// The start of the stream: analysis windows are centred on their frame.
    First,
    Middle,
    /// The end of the stream: padded so the last frames are complete.
    Last,
}

impl ChunkEdge {
    fn padding(self) -> (usize, usize) {
        match self {
            Self::First => (FFT_SIZE / 2, FFT_SIZE / 2),
            Self::Middle => (0, 0),
            Self::Last => (0, FFT_SIZE / 2 - HOP),
        }
    }

    fn frame_count(self, samples: usize) -> usize {
        match self {
            Self::First => samples / HOP,
            Self::Middle | Self::Last => {
                let length = samples + self.padding().1;
                if length >= FFT_SIZE { (length - FFT_SIZE) / HOP + 1 } else { 0 }
            }
        }
    }
}

/// The log-mel front end of one streaming chunk, matching
/// `NemotronAsrStreamingFeatureExtractor` and the Hugging Face processor:
/// preemphasis, STFT with a symmetric Hann window centred in the frame, power,
/// Slaney mel filters, `log(x + 2^-24)`. Only the frames the processor keeps are
/// returned.
pub struct FeatureExtractor {
    window: Vec<f32>,
    /// (bins x bands), row-major.
    mel_filters: Vec<f32>,
    dft: RealDft,
    frame: [f32; FFT_SIZE],
}

impl FeatureExtractor {
    /// `mel_filters` is row-major (bands x bins).
    pub fn new(window: &[f32], mel_filters: &[f32]) -> Self {
        assert!(window.len() == WINDOW && mel_filters.len() == MEL_BANDS * FFT_BINS);
        let mut padded = vec![0.0; FFT_SIZE];
        padded[(FFT_SIZE - WINDOW) / 2..][..WINDOW].copy_from_slice(window);
        Self {
            window: padded,
            mel_filters: accelerate::transpose(mel_filters, MEL_BANDS, FFT_BINS),
            dft: RealDft::new(),
            frame: [0.0; FFT_SIZE],
        }
    }

    /// Features of one chunk, row-major (frames x bands).
    pub fn extract(&mut self, samples: &[f32], edge: ChunkEdge) -> Vec<f32> {
        let frames = edge.frame_count(samples.len());
        if frames == 0 {
            return Vec::new();
        }
        let signal = preemphasized(samples, edge.padding());
        let mut power = vec![0.0; frames * FFT_BINS];
        for (i, row) in power.as_chunks_mut::<FFT_BINS>().0.iter_mut().enumerate() {
            accelerate::multiply(&signal[i * HOP..][..FFT_SIZE], &self.window, &mut self.frame);
            let (real, imaginary) = self.dft.forward(&self.frame);
            // Undo vDSP's factor of two (halving is exact) and its packing of the Nyquist term.
            row[0] = squared_magnitude(0.5 * real[0], 0.0);
            row[FFT_SIZE / 2] = squared_magnitude(0.5 * imaginary[0], 0.0);
            for bin in 1..FFT_SIZE / 2 {
                row[bin] = squared_magnitude(0.5 * real[bin], 0.5 * imaginary[bin]);
            }
        }
        let mut mel = accelerate::matrix_product(&power, &self.mel_filters, frames, FFT_BINS, MEL_BANDS);
        for value in &mut mel {
            *value = (*value + LOG_GUARD).ln();
        }
        mel
    }
}

fn preemphasized(samples: &[f32], (left, right): (usize, usize)) -> Vec<f32> {
    let mut signal = vec![0.0; left + samples.len() + right];
    signal[left] = samples[0];
    for i in 1..samples.len() {
        signal[left + i] = samples[i] - PREEMPHASIS * samples[i - 1];
    }
    signal
}

/// The original takes the magnitude, then squares it; the rounding matters.
fn squared_magnitude(real: f32, imaginary: f32) -> f32 {
    let magnitude = (real * real + imaginary * imaginary).sqrt();
    magnitude * magnitude
}

/// Stacks consecutive mel frames and projects each stack to one embedding.
pub struct Embedder {
    /// (stacked bands x hidden), row-major.
    projection: Vec<f32>,
    hidden: usize,
    factor: usize,
}

impl Embedder {
    /// `weight` is row-major (hidden x stacked bands).
    pub fn new(weight: &[f32], hidden: usize, factor: usize) -> Self {
        Self { projection: accelerate::transpose(weight, hidden, MEL_BANDS * factor), hidden, factor }
    }

    /// One `hidden`-wide row per `factor` frames; the last stack is zero-padded.
    pub fn embed(&self, features: &[f32]) -> Vec<f32> {
        let stack = MEL_BANDS * self.factor;
        let rows = features.len().div_ceil(stack);
        let mut stacked = features.to_vec();
        stacked.resize(rows * stack, 0.0);
        accelerate::matrix_product(&stacked, &self.projection, rows, stack, self.hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_counts_follow_the_edge() {
        assert_eq!(ChunkEdge::First.frame_count(1_600), 10);
        assert_eq!(ChunkEdge::Middle.frame_count(FFT_SIZE - 1), 0);
        assert_eq!(ChunkEdge::Middle.frame_count(FFT_SIZE + HOP), 2);
        assert_eq!(ChunkEdge::Last.frame_count(FFT_SIZE - 96), 1);
    }

    #[test]
    fn the_last_stack_is_padded() {
        let hidden = 2;
        let factor = 8;
        let embedder = Embedder::new(&vec![1.0; hidden * MEL_BANDS * factor], hidden, factor);
        let nine_frames = vec![1.0; 9 * MEL_BANDS];
        let full = (MEL_BANDS * factor) as f32;
        let padded = MEL_BANDS as f32;
        assert_eq!(embedder.embed(&nine_frames), [full, full, padded, padded]);
    }
}
