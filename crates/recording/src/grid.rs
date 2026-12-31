//! The units everything is counted in: samples of 16 kHz mono and frames of 80 ms.

use std::time::Duration;

use simbi_audio::duration_of;

/// [`simbi_audio::SAMPLE_RATE`], to count with.
pub const SAMPLE_RATE: usize = simbi_audio::SAMPLE_RATE as usize;

/// One frame, 80 ms: the grid on which the models answer and audio is cut.
pub const FRAME_SAMPLES: usize = 1_280;

/// One step of the voice detector, 256 ms.
pub const VOICE_CHUNK_SAMPLES: usize = 4_096;

/// Files count in milliseconds.
pub(crate) const SAMPLES_PER_MS: u64 = SAMPLE_RATE as u64 / 1_000;

/// Where a frame starts.
pub fn frame_time(frame: usize) -> Duration {
    duration_of((frame * FRAME_SAMPLES) as u64)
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
