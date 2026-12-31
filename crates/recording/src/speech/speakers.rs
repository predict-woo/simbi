use simbi_diarizer::{StreamingDiarizer, sigmoid};

use super::{ModelError, Probabilities, SPEAKERS, SpeakerDetector};
use crate::models::Borrowed;

/// The speaker model answers every 10 ms, eight times per frame.
pub(crate) const ROWS_PER_FRAME: usize = 8;

/// Nemotron-3-Diarization on the Neural Engine, borrowed from
/// [`SpeechModels`](crate::models::SpeechModels) for as long as this lives.
pub struct NemotronSpeakers {
    /// `None` after it failed.
    model: Option<Borrowed<StreamingDiarizer>>,
    pooler: FramePooler,
}

impl NemotronSpeakers {
    pub(crate) fn new(model: Borrowed<StreamingDiarizer>) -> Self {
        Self { model: Some(model), pooler: FramePooler::default() }
    }

    fn run(
        &mut self,
        step: impl FnOnce(&mut StreamingDiarizer) -> Result<Vec<f32>, simbi_diarizer::Error>,
    ) -> Result<Vec<Probabilities>, ModelError> {
        let Some(mut model) = self.model.take() else {
            return Err(simbi_diarizer::Error::InvalidState("the speaker model failed before".into()).into());
        };
        match step(&mut model) {
            Ok(logits) => {
                self.model = Some(model);
                Ok(self.pooler.pool(&logits))
            }
            Err(error) => {
                // Whatever is wrong with it, the next recording gets another one.
                model.discard();
                Err(error.into())
            }
        }
    }
}

impl SpeakerDetector for NemotronSpeakers {
    fn push(&mut self, samples: &[f32]) -> Result<Vec<Probabilities>, ModelError> {
        self.run(|model| model.push(samples))
    }

    fn finish(&mut self) -> Result<Vec<Probabilities>, ModelError> {
        let mut frames = self.run(StreamingDiarizer::finish)?;
        frames.extend(self.pooler.finish());
        Ok(frames)
    }
}

/// Turns rows of 10 ms into frames of 80 ms: each speaker's mean probability over the
/// frame, added up in order and then divided, as the model does for its own memory.
#[derive(Default)]
struct FramePooler {
    /// Of the frame that isn't complete yet.
    sums: Probabilities,
    rows: usize,
}

impl FramePooler {
    fn pool(&mut self, logits: &[f32]) -> Vec<Probabilities> {
        let (rows, rest) = logits.as_chunks::<SPEAKERS>();
        assert!(rest.is_empty(), "the model answers in whole rows");
        rows.iter().filter_map(|row| self.add(row)).collect()
    }

    /// Returns the frame that this row completes.
    fn add(&mut self, logits: &Probabilities) -> Option<Probabilities> {
        for (sum, logit) in self.sums.iter_mut().zip(logits) {
            *sum += sigmoid(*logit);
        }
        self.rows += 1;
        if self.rows == ROWS_PER_FRAME { self.finish() } else { None }
    }

    /// The mean of the rows there are.
    fn finish(&mut self) -> Option<Probabilities> {
        let FramePooler { sums, rows } = std::mem::take(self);
        (rows > 0).then(|| sums.map(|sum| sum / rows as f32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows with these probabilities for the first two speakers and none for the rest.
    fn rows(probabilities: impl IntoIterator<Item = (f32, f32)>) -> Vec<f32> {
        let logit = |p: f32| (p / (1.0 - p)).ln();
        let row = |(first, second)| {
            let mut row = [f32::NEG_INFINITY; SPEAKERS];
            row[..2].copy_from_slice(&[logit(first), logit(second)]);
            row
        };
        probabilities.into_iter().flat_map(row).collect()
    }

    #[track_caller]
    fn assert_close(frame: Probabilities, first: f32, second: f32) {
        assert!((frame[0] - first).abs() < 1e-5 && (frame[1] - second).abs() < 1e-5, "{frame:?}");
        assert_eq!(frame[2..], [0.0; SPEAKERS - 2]);
    }

    #[test]
    fn a_frame_is_the_mean_of_its_rows() {
        let ramp = (0..8).map(|row| (0.9, 0.1 + 0.1 * row as f32));
        let frames = FramePooler::default().pool(&rows(ramp.chain([(0.2, 0.2); 8])));
        assert_eq!(frames.len(), 2);
        assert_close(frames[0], 0.9, 0.45);
        assert_close(frames[1], 0.2, 0.2);
    }

    #[test]
    fn rows_of_an_incomplete_frame_wait_for_the_next_call() {
        let mut pooler = FramePooler::default();
        assert_eq!(pooler.pool(&rows([(0.8, 0.1); 12])).len(), 1);
        let second = pooler.pool(&rows([(0.4, 0.1); 4]));
        assert_eq!(second.len(), 1);
        assert_close(second[0], 0.6, 0.1);
    }

    #[test]
    fn the_last_frame_is_the_mean_of_the_rows_it_has() {
        let mut pooler = FramePooler::default();
        assert!(pooler.pool(&rows([(0.7, 0.3); 3])).is_empty());
        assert_close(pooler.finish().unwrap(), 0.7, 0.3);
        assert_eq!(pooler.finish(), None, "nothing is left");
    }

    #[test]
    fn one_step_of_the_model_makes_nine_frames() {
        let frames = FramePooler::default().pool(&[0.0; 9 * ROWS_PER_FRAME * SPEAKERS]);
        assert_eq!(frames, [[0.5; SPEAKERS]; 9]);
    }
}
