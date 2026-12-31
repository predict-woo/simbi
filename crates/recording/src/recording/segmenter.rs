use std::collections::VecDeque;
use std::ops::Range;

use super::Inspector;
use crate::cut::{CutEngine, Decision, Flush};
use crate::grid::FRAME_SAMPLES;
use crate::inspector::{InspectorEvent, InspectorStep};
use crate::speech::{Detectors, Frame, Listener};
use crate::transcription::timeline::{StageError, Timeline};
use simbi_audio::duration_of;

/// Turns the sound of a session into cues that wait for their text.
///
/// It runs the models and encodes audio, so it blocks.
pub(super) struct Segmenter {
    pub timeline: Timeline,
    /// `None` once the session has ended.
    listener: Option<Listener>,
    engine: CutEngine,
    /// Position of the session in the note's audio.
    base: u64,
    /// Samples heard in this session.
    heard: usize,
    /// The end of the session, from the first sample that is neither uploaded nor
    /// discarded.
    audio: VecDeque<f32>,
    /// What is cut but not on disk yet. Empty, unless the disk refused it.
    unsaved: VecDeque<Piece>,
    inspector: Inspector,
}

struct Piece {
    flush: Flush,
    audio: Vec<f32>,
}

impl Segmenter {
    pub fn new(timeline: Timeline, detectors: Detectors, inspector: Inspector) -> Self {
        Self {
            base: timeline.state.total_samples,
            timeline,
            listener: Some(Listener::new(detectors)),
            engine: CutEngine::default(),
            heard: 0,
            audio: VecDeque::new(),
            unsaved: VecDeque::new(),
            inspector,
        }
    }

    /// The speaker heard last. A guess that later frames may change.
    pub fn speaker(&self) -> Option<usize> {
        self.listener.as_ref()?.newest_speaker()
    }

    pub fn push(&mut self, samples: &[f32]) -> Result<(), StageError> {
        self.heard += samples.len();
        self.audio.extend(samples);
        let Some(listener) = &mut self.listener else { return Ok(()) };
        let frames = listener.push(samples);
        let progress = listener.progress();
        self.decide(&frames, progress, false)
    }

    /// Ends the session and cuts the rest.
    pub fn finish(mut self) -> (Timeline, Result<(), StageError>) {
        let Some(listener) = self.listener.take() else { return (self.timeline, Ok(())) };
        let progress = listener.progress();
        let frames = listener.finish();
        let result = self.decide(&frames, progress, true);
        (self.timeline, result)
    }

    fn decide(
        &mut self,
        frames: &[Frame],
        (voice_chunks, speaker_frames): (usize, usize),
        last: bool,
    ) -> Result<(), StageError> {
        let first_frame = self.engine.state().frontier;
        let mut decisions: Vec<_> = frames.iter().flat_map(|frame| self.engine.push(frame)).collect();
        if last {
            decisions.extend(self.engine.stop());
        }
        for decision in &decisions {
            match decision {
                Decision::Flush(flush) => {
                    let audio = self.take_audio(&flush.frames);
                    self.unsaved.push_back(Piece { flush: flush.clone(), audio });
                }
                Decision::Discard(frames) => _ = self.take_audio(frames),
                Decision::Cut { .. } | Decision::FirstSpeaker { .. } | Decision::SpeakerChange { .. } => {}
            }
        }
        self.tell(|this| {
            InspectorEvent::Step(InspectorStep {
                recording: !last,
                session_start: duration_of(this.base),
                samples: this.heard,
                voice_chunks,
                speaker_frames,
                state: *this.engine.state(),
                first_frame,
                frames: frames.to_vec(),
                decisions,
            })
        });
        self.save()
    }

    /// Takes out the next frames. The session may end within the last one.
    fn take_audio(&mut self, frames: &Range<usize>) -> Vec<f32> {
        let length = (frames.len() * FRAME_SAMPLES).min(self.audio.len());
        self.audio.drain(..length).collect()
    }

    fn save(&mut self) -> Result<(), StageError> {
        while let Some(Piece { flush, audio }) = self.unsaved.front() {
            let start = self.base + (flush.frames.start * FRAME_SAMPLES) as u64;
            // Speech before the first speaker is certain has to belong to someone.
            let speaker = flush.speaker.unwrap_or(0);
            let cue = self.timeline.add_cue(start..start + audio.len() as u64, speaker, audio)?;
            let Some(Piece { flush, .. }) = self.unsaved.pop_front() else { break };
            self.tell(|_| InspectorEvent::CueQueued { cue, flush });
        }
        Ok(())
    }

    fn tell(&self, event: impl FnOnce(&Self) -> InspectorEvent) {
        if self.inspector.receiver_count() > 0 {
            // Fails if the last one has just left.
            _ = self.inspector.send(event(self));
        }
    }
}
