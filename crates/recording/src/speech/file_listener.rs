use super::{Detectors, Frame, ModelError, Probabilities, SPEAKERS};
use crate::grid::{FRAME_SAMPLES, VOICE_CHUNK_SAMPLES, voice_chunk};

/// Listens to a whole file and lines the answers of both models up at the end.
///
/// A model that fails makes this fail: unlike a recording, a file can be imported once
/// more.
pub(crate) struct FileListener {
    detectors: Detectors,
    samples: usize,
    last_sample: f32,
    verdicts: Vec<bool>,
    rows: Vec<Probabilities>,
}

impl FileListener {
    pub fn new(detectors: Detectors) -> Self {
        Self { detectors, samples: 0, last_sample: 0.0, verdicts: Vec::new(), rows: Vec::new() }
    }

    pub fn push(&mut self, samples: &[f32]) -> Result<(), ModelError> {
        self.samples += samples.len();
        self.last_sample = samples.last().copied().unwrap_or(self.last_sample);
        self.verdicts.extend(self.detectors.voice.push(samples)?);
        self.rows.extend(self.detectors.speakers.push(samples)?);
        Ok(())
    }

    /// Every frame of the file, the last of which may be cut short.
    pub fn finish(mut self) -> Result<Vec<Frame>, ModelError> {
        // The voice detector only takes whole chunks. It hears the last sample for as
        // long as one is missing, which adds no click.
        let missing = self.samples.next_multiple_of(VOICE_CHUNK_SAMPLES) - self.samples;
        self.verdicts.extend(self.detectors.voice.push(&vec![self.last_sample; missing])?);
        self.rows.extend(self.detectors.speakers.finish()?);
        let frame = |frame| Frame {
            // What a model leaves out counts as silence.
            voice: self.verdicts.get(voice_chunk(frame)).copied().unwrap_or(false),
            speakers: self.rows.get(frame).copied().unwrap_or([0.0; SPEAKERS]),
        };
        Ok((0..self.samples.div_ceil(FRAME_SAMPLES)).map(frame).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::scripted::{Script, only};

    const SCRIPT: Script = Script::new(|frame| (frame >= 5).then_some(1), |chunk| chunk != 1);

    fn listen(script: Script, samples: usize) -> Result<Vec<Frame>, ModelError> {
        let mut listener = FileListener::new(script.detectors());
        vec![0.0; samples].chunks(10_000).try_for_each(|block| listener.push(block))?;
        listener.finish()
    }

    #[test]
    fn every_frame_gets_both_answers() {
        // 3 voice chunks, the last of them incomplete, and 9.5 frames.
        let heard = listen(SCRIPT, 9 * FRAME_SAMPLES + 640).unwrap();
        let expected = |frame| Frame {
            voice: voice_chunk(frame) != 1,
            // The model has no answer for half a frame.
            speakers: only((5..9).contains(&frame).then_some(1)),
        };
        assert_eq!(heard, (0..10).map(expected).collect::<Vec<_>>());
    }

    #[test]
    fn an_empty_file_has_no_frames() {
        assert!(listen(SCRIPT, 0).unwrap().is_empty());
    }

    #[test]
    fn a_model_that_fails_is_an_error() {
        for script in [SCRIPT.voice_fails_at_push(2), SCRIPT.speakers_fail_at_push(2), SCRIPT.speakers_fail_at_finish()]
        {
            assert!(listen(script, 30_000).is_err());
        }
    }
}
