//! The units everything is counted in: samples of 16 kHz mono and frames of 80 ms.

use std::time::Duration;

/// The one sample rate of the pipeline. Captured sound is resampled to it.
pub const SAMPLE_RATE: usize = 16_000;

/// One frame, 80 ms: the grid on which the models answer and audio is cut.
pub const FRAME_SAMPLES: usize = 1_280;

/// One step of the voice detector, 256 ms.
pub const VOICE_CHUNK_SAMPLES: usize = 4_096;

/// Files count in milliseconds.
pub(crate) const SAMPLES_PER_MS: u64 = SAMPLE_RATE as u64 / 1_000;

const NANOS_PER_SAMPLE: u64 = 1_000_000_000 / SAMPLE_RATE as u64;

/// How long `samples` last. Exact: a sample is a whole number of nanoseconds.
pub fn samples_time(samples: u64) -> Duration {
    Duration::from_nanos(samples * NANOS_PER_SAMPLE)
}

/// The first sample at or after `time`.
pub fn samples_at(time: Duration) -> u64 {
    // Millennia fit.
    (time.as_nanos() as u64).div_ceil(NANOS_PER_SAMPLE)
}

/// Where a frame starts.
pub fn frame_time(frame: usize) -> Duration {
    samples_time((frame * FRAME_SAMPLES) as u64)
}

/// The step of the voice detector that decides about `frame`: the one its middle
/// falls in. The two grids share an edge only every 1.28 s.
pub(crate) fn voice_chunk(frame: usize) -> usize {
    (frame * FRAME_SAMPLES + FRAME_SAMPLES / 2) / VOICE_CHUNK_SAMPLES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_exactly_80_ms() {
        assert_eq!(frame_time(1), Duration::from_millis(80));
        assert_eq!(samples_time(1), Duration::from_nanos(62_500));
    }

    #[test]
    fn a_time_between_two_samples_counts_as_the_later() {
        assert_eq!(samples_at(Duration::from_secs(3)), 48_000);
        assert_eq!(samples_at(Duration::from_millis(1)), 16);
        assert_eq!(samples_at(Duration::from_nanos(62_501)), 2);
    }

    #[test]
    fn five_voice_chunks_cover_sixteen_frames() {
        let chunks: Vec<_> = (0..17).map(voice_chunk).collect();
        assert_eq!(chunks, [0, 0, 0, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5]);
    }

    #[test]
    fn a_frames_voice_chunk_is_complete_within_4_frames() {
        for frame in 0..1_000 {
            let ready = (voice_chunk(frame) + 1) * VOICE_CHUNK_SAMPLES;
            assert!(ready <= (frame + 4) * FRAME_SAMPLES, "frame {frame}");
        }
    }
}
