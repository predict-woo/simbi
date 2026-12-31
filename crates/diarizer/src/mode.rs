use crate::features::{FFT_SIZE, HOP, WINDOW};

/// The streaming modes of the model card. More look-ahead costs latency and buys
/// accuracy. Lengths are in 80 ms encoder frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StreamingMode {
    /// 1.04 s.
    #[default]
    LowLatency,
    /// 0.64 s.
    VeryLowLatency,
    /// 0.32 s.
    UltraLowLatency,
}

impl StreamingMode {
    pub fn chunk_length(self) -> usize {
        match self {
            Self::LowLatency => 9,
            Self::VeryLowLatency => 6,
            Self::UltraLowLatency => 3,
        }
    }

    pub fn right_context(self) -> usize {
        match self {
            Self::LowLatency => 4,
            Self::VeryLowLatency => 2,
            Self::UltraLowLatency => 1,
        }
    }

    fn mel_frames_per_step(self, factor: usize) -> usize {
        (self.chunk_length() + self.right_context()) * factor
    }

    /// Samples the first chunk needs (centred analysis windows).
    pub(crate) fn first_chunk_samples(self, factor: usize) -> usize {
        (self.mel_frames_per_step(factor) - 1) * HOP + WINDOW / 2
    }

    /// Samples every later chunk spans, from [`chunk_start`] of its first mel frame.
    pub(crate) fn chunk_samples(self, factor: usize) -> usize {
        self.mel_frames_per_step(factor) * HOP + WINDOW
    }
}

/// First sample of a later chunk whose first mel frame is `mel_frame`.
pub(crate) fn chunk_start(mel_frame: usize) -> usize {
    mel_frame * HOP - FFT_SIZE / 2
}
