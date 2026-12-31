use std::collections::VecDeque;

use super::{Detectors, Frame, ModelError, Probabilities, SPEAKERS, SpeakerDetector, VoiceDetector};
use crate::grid::{FRAME_SAMPLES, SAMPLE_RATE, VOICE_CHUNK_SAMPLES, voice_chunk};

/// Silence that follows a recording's last sample, so that both models answer for
/// every frame before it. Longer than either of them lags behind.
static TAIL: [f32; 2 * SAMPLE_RATE] = [0.0; 2 * SAMPLE_RATE];

/// Listens to a live recording and lines the answers of both models up, frame by frame.
///
/// Recording comes first, so a model that fails is let go and the rest goes on without
/// it: without speakers there are no more speaker changes, and without the voice
/// detector everything counts as speech.
///
/// Frames come out as soon as both models have answered for them, at most 14 frames
/// after they started. When they come out has no influence on where audio is cut.
pub(crate) struct Listener {
    voice: Option<Box<dyn VoiceDetector>>,
    speakers: Option<Box<dyn SpeakerDetector>>,
    samples: usize,
    /// One per voice chunk since the beginning.
    verdicts: Vec<bool>,
    /// Answers for the frames from `next_frame` on.
    rows: VecDeque<Probabilities>,
    next_frame: usize,
    /// The speaker heard in the newest frame.
    newest_speaker: Option<usize>,
}

impl Listener {
    pub fn new(Detectors { voice, speakers }: Detectors) -> Self {
        Self {
            voice: Some(voice),
            speakers: Some(speakers),
            samples: 0,
            verdicts: Vec::new(),
            rows: VecDeque::new(),
            next_frame: 0,
            newest_speaker: None,
        }
    }

    /// Voice chunks and frames that each model has answered for.
    pub fn progress(&self) -> (usize, usize) {
        (self.verdicts.len(), self.next_frame + self.rows.len())
    }

    /// The speaker heard in the newest frame, even if it isn't released yet.
    pub fn newest_speaker(&self) -> Option<usize> {
        self.newest_speaker
    }

    /// Takes the next samples and returns the frames that both models have answered for.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Frame> {
        self.samples += samples.len();
        self.ask_voice(samples);
        self.ask_speakers(|speakers| speakers.push(samples));
        self.fill_in(self.samples / VOICE_CHUNK_SAMPLES, self.samples / FRAME_SAMPLES);
        self.release()
    }

    /// Ends the recording and returns the frames that are left, the last of which may
    /// be cut short.
    pub fn finish(mut self) -> Vec<Frame> {
        let frames = self.samples.div_ceil(FRAME_SAMPLES);
        let chunks = frames.checked_sub(1).map_or(0, |last| voice_chunk(last) + 1);
        self.ask_voice(&TAIL);
        self.ask_speakers(|speakers| speakers.push(&TAIL));
        self.ask_speakers(|speakers| speakers.finish());
        self.fill_in(chunks, frames);
        // What a working model still owes counts as silence, and what the tail added goes.
        self.verdicts.resize(self.verdicts.len().max(chunks), false);
        self.rows.resize(frames.saturating_sub(self.next_frame), [0.0; SPEAKERS]);
        self.release()
    }

    fn ask_voice(&mut self, samples: &[f32]) {
        let Some(voice) = &mut self.voice else { return };
        match voice.push(samples) {
            Ok(verdicts) => self.verdicts.extend(verdicts),
            Err(error) => {
                tracing::error!("the voice detector failed, everything counts as speech now: {error}");
                self.voice = None;
            }
        }
    }

    fn ask_speakers(&mut self, ask: impl FnOnce(&mut dyn SpeakerDetector) -> Result<Vec<Probabilities>, ModelError>) {
        let Some(speakers) = &mut self.speakers else { return };
        match ask(speakers.as_mut()) {
            Ok(rows) => {
                if let Some(speakers) = rows.last() {
                    self.newest_speaker = Frame { voice: true, speakers: *speakers }.dominant();
                }
                self.rows.extend(rows);
            }
            Err(error) => {
                tracing::error!("telling speakers apart failed, no more speaker changes: {error}");
                self.speakers = None;
                self.newest_speaker = None;
            }
        }
    }

    /// Answers in place of a model that failed.
    fn fill_in(&mut self, chunks: usize, frames: usize) {
        if self.voice.is_none() && self.verdicts.len() < chunks {
            self.verdicts.resize(chunks, true);
        }
        let rows = frames.saturating_sub(self.next_frame);
        if self.speakers.is_none() && self.rows.len() < rows {
            self.rows.resize(rows, [0.0; SPEAKERS]);
        }
    }

    fn release(&mut self) -> Vec<Frame> {
        let mut frames = Vec::new();
        while let Some(voice) = self.verdicts.get(voice_chunk(self.next_frame)).copied()
            && let Some(speakers) = self.rows.pop_front()
        {
            frames.push(Frame { voice, speakers });
            self.next_frame += 1;
        }
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::scripted::{Script, only};

    /// Someone speaks for as long as it lasts.
    const TALKING: Script = Script::new(|_| Some(0), |_| true);

    /// Feeds `frames` frames in batches of one voice chunk's odd length.
    fn listen(script: Script, frames: usize) -> Vec<Frame> {
        let mut listener = Listener::new(script.detectors());
        let audio = vec![0.0; frames * FRAME_SAMPLES];
        let mut heard: Vec<_> = audio.chunks(1_600).flat_map(|batch| listener.push(batch)).collect();
        heard.extend(listener.finish());
        heard
    }

    #[test]
    fn every_frame_comes_out_once_with_both_answers() {
        let heard = listen(Script::new(|frame| (frame < 20).then_some(1), |chunk| chunk.is_multiple_of(2)), 50);
        let expected: Vec<_> = (0..50)
            .map(|frame| Frame {
                voice: voice_chunk(frame).is_multiple_of(2),
                speakers: only((frame < 20).then_some(1)),
            })
            .collect();
        assert_eq!(heard, expected);
    }

    #[test]
    fn a_frame_waits_until_both_models_have_answered() {
        let mut listener = Listener::new(TALKING.detectors());
        // Nine frames make the speaker model answer, but the third voice chunk isn't full.
        assert_eq!(listener.push(&vec![0.0; 9 * FRAME_SAMPLES]).len(), 6);
        assert_eq!(listener.progress(), (2, 9));
        assert_eq!(listener.push(&vec![0.0; FRAME_SAMPLES]).len(), 3);
    }

    #[test]
    fn the_newest_speaker_is_known_whether_or_not_the_frame_is_out() {
        let mut listener = Listener::new(Script::new(|frame| (frame < 18).then_some(1), |_| true).detectors());
        assert_eq!(listener.newest_speaker(), None);
        for (frames, speaker) in [(9, Some(1)), (3, Some(1)), (6, Some(1)), (9, None)] {
            listener.push(&vec![0.0; frames * FRAME_SAMPLES]);
            assert_eq!(listener.newest_speaker(), speaker);
        }
    }

    #[test]
    fn a_recording_may_end_within_a_frame() {
        let mut listener = Listener::new(TALKING.detectors());
        let mut heard = listener.push(&vec![0.0; 12 * FRAME_SAMPLES + 1]);
        heard.extend(listener.finish());
        assert_eq!(heard.len(), 13);
        assert!(heard.iter().all(|frame| frame.voice && frame.dominant() == Some(0)));
    }

    #[test]
    fn nothing_was_heard_of_no_audio() {
        assert!(Listener::new(TALKING.detectors()).finish().is_empty());
    }

    #[test]
    fn without_speakers_the_voice_is_still_heard() {
        let heard = listen(TALKING.speakers_fail_at_push(12), 60);
        assert_eq!(heard.len(), 60);
        assert!(heard.iter().all(|frame| frame.voice));
        let known = heard.iter().take_while(|frame| frame.dominant() == Some(0)).count();
        assert!((9..=15).contains(&known), "{known} frames were known before the failure");
        assert!(heard[known..].iter().all(|frame| frame.dominant().is_none()));
    }

    #[test]
    fn speakers_that_fail_at_the_end_cost_only_the_end() {
        let heard = listen(TALKING.speakers_fail_at_finish(), 40);
        assert_eq!(heard.len(), 40);
        assert!(heard[..36].iter().all(|frame| frame.dominant() == Some(0)));
    }

    #[test]
    fn without_a_voice_detector_everything_counts_as_speech() {
        let silence = Script::new(|_| Some(2), |_| false);
        let heard = listen(silence.voice_fails_at_push(10), 60);
        assert_eq!(heard.len(), 60);
        assert!(!heard[0].voice);
        assert!(heard[20..].iter().all(|frame| frame.voice && frame.dominant() == Some(2)));
    }
}
