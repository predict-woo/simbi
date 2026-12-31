//! Models that say what a test wants to hear.

use super::{BURST, Detectors, ModelError, Probabilities, SPEAKERS, SpeakerDetector, VoiceDetector};
use crate::grid::{FRAME_SAMPLES, VOICE_CHUNK_SAMPLES};

/// What the models answer, and when they give up.
#[derive(Clone, Copy)]
pub(crate) struct Script {
    /// Who speaks in a frame.
    speaker: fn(usize) -> Option<usize>,
    /// Whether a voice chunk holds a voice.
    voice: fn(usize) -> bool,
    speakers_fail_at_push: Option<usize>,
    speakers_fail_at_finish: bool,
    voice_fails_at_push: Option<usize>,
}

impl Script {
    pub const fn new(speaker: fn(usize) -> Option<usize>, voice: fn(usize) -> bool) -> Self {
        Self { speaker, voice, speakers_fail_at_push: None, speakers_fail_at_finish: false, voice_fails_at_push: None }
    }
}

#[cfg(test)]
impl Script {
    /// Fails at the push of this number, counted from 1.
    pub const fn speakers_fail_at_push(self, push: usize) -> Self {
        Self { speakers_fail_at_push: Some(push), ..self }
    }

    pub const fn speakers_fail_at_finish(self) -> Self {
        Self { speakers_fail_at_finish: true, ..self }
    }

    pub const fn voice_fails_at_push(self, push: usize) -> Self {
        Self { voice_fails_at_push: Some(push), ..self }
    }
}

impl Script {
    pub fn detectors(self) -> Detectors {
        Detectors {
            voice: Box::new(ScriptedVoice { script: self, samples: 0, chunks: 0, pushes: 0 }),
            speakers: Box::new(ScriptedSpeakers { script: self, samples: 0, frames: 0, pushes: 0 }),
        }
    }
}

/// The probabilities of one certain speaker, or of nobody.
pub(crate) fn only(speaker: Option<usize>) -> Probabilities {
    let mut probabilities = [0.0; SPEAKERS];
    if let Some(speaker) = speaker {
        probabilities[speaker] = 1.0;
    }
    probabilities
}

fn failure() -> ModelError {
    simbi_diarizer::Error::InvalidState("scripted failure".into()).into()
}

struct ScriptedVoice {
    script: Script,
    samples: usize,
    chunks: usize,
    pushes: usize,
}

impl VoiceDetector for ScriptedVoice {
    fn push(&mut self, samples: &[f32]) -> Result<Vec<bool>, ModelError> {
        self.pushes += 1;
        if self.script.voice_fails_at_push.is_some_and(|push| self.pushes >= push) {
            return Err(failure());
        }
        self.samples += samples.len();
        let chunks = self.chunks..self.samples / VOICE_CHUNK_SAMPLES;
        self.chunks = chunks.end;
        Ok(chunks.map(self.script.voice).collect())
    }
}

struct ScriptedSpeakers {
    script: Script,
    samples: usize,
    frames: usize,
    pushes: usize,
}

impl ScriptedSpeakers {
    fn answer(&mut self, up_to: usize) -> Vec<Probabilities> {
        let frames = self.frames..up_to;
        self.frames = up_to;
        frames.map(|frame| only((self.script.speaker)(frame))).collect()
    }
}

impl SpeakerDetector for ScriptedSpeakers {
    fn push(&mut self, samples: &[f32]) -> Result<Vec<Probabilities>, ModelError> {
        self.pushes += 1;
        if self.script.speakers_fail_at_push.is_some_and(|push| self.pushes >= push) {
            return Err(failure());
        }
        self.samples += samples.len();
        Ok(self.answer(self.samples / FRAME_SAMPLES / BURST * BURST))
    }

    fn finish(&mut self) -> Result<Vec<Probabilities>, ModelError> {
        if self.script.speakers_fail_at_finish {
            return Err(failure());
        }
        Ok(self.answer(self.samples / FRAME_SAMPLES))
    }
}
