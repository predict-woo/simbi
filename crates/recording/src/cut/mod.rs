//! Where a live recording is cut into pieces to transcribe.
//!
//! Frames go in, decisions come out, and nothing else has a say: the same frames
//! always give the same cuts. The rules are described in
//! `docs/recording-algorithm.md`.
//!
//! Everything is counted in [frames](crate::grid::FRAME_SAMPLES).

use std::collections::VecDeque;
use std::mem;
use std::ops::Range;

use crate::speech::{Frame, SPEAKERS};

/// 0.24 s of silence after speech end a piece.
pub const SILENCE_CUT: usize = 3;
/// After 2 s of silence, what was said before is uploaded.
pub const LONG_SILENCE: usize = 25;
/// Once more than 10 s are staged, they are uploaded.
pub const STAGING_LIMIT: usize = 125;
/// A new speaker has to go on for 0.48 s to take over. Less is a flicker.
pub const SPEAKER_STABLE: usize = 6;
/// The speaker model may hear someone up to 0.24 s longer than they talked.
pub const SPEAKER_LAG: usize = 3;
/// Nothing waits for its upload longer than 30 s.
pub const LATENCY_LIMIT: usize = 375;
/// The silence kept in front of speech, about 1 s, as context for the transcription.
pub const PRE_ROLL: usize = 12;

/// What the engine decided. Frame numbers count from the start of the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Everything before `at` is staged for the next upload.
    Cut {
        at: usize,
        rule: CutRule,
    },
    /// What was staged is uploaded, as one piece.
    Flush(Flush),
    /// This silence is never uploaded, because the transcription would make up words
    /// for it. It stays in the recording.
    Discard(Range<usize>),
    /// The first speaker of the session is certain.
    FirstSpeaker {
        at: usize,
        speaker: usize,
    },
    SpeakerChange {
        at: usize,
        from: usize,
        to: usize,
    },
}

/// One upload, and one cue of the transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flush {
    pub frames: Range<usize>,
    /// `None` only until the first speaker of the session is certain.
    pub speaker: Option<usize>,
    pub reason: FlushReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutRule {
    Silence,
    SpeakerChange,
    MaxLatency,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlushReason {
    /// Nobody has spoken for 2 s.
    LongSilence,
    /// More than 10 s were staged.
    SizeLimit,
    SpeakerChange,
    /// 30 s without a pause. The cut may be in the middle of a word.
    MaxLatency,
    Stop,
}

/// Where the engine stands: `flushed <= cut <= frontier`.
///
/// Before `flushed`, everything was uploaded or discarded. What follows is staged up
/// to `cut`, and still open up to `frontier`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CutState {
    pub flushed: usize,
    pub cut: usize,
    pub frontier: usize,
    /// How many frames the silence has lasted.
    pub silence_run: usize,
    /// Who is heard best right now.
    pub dominant: Option<usize>,
    /// For how many frames.
    pub dominant_run: usize,
    /// Whose turn it is: the speaker of the audio that isn't uploaded yet.
    pub speaker: Option<usize>,
}

#[derive(Debug, Default)]
pub struct CutEngine {
    state: CutState,
    /// Whether there is a voice, for each frame from `flushed` to `frontier`.
    unflushed_voice: VecDeque<bool>,
    /// The last frame in which each speaker was heard best.
    last_heard: [Option<usize>; SPEAKERS],
    decisions: Vec<Decision>,
}

impl CutEngine {
    pub fn state(&self) -> &CutState {
        &self.state
    }

    /// Takes the next frame.
    ///
    /// The order of the rules matters. A cut in silence comes first, because the
    /// speaker change looks at whether one was made. The latency limit comes last, so
    /// that every better place to cut has had its chance.
    pub fn push(&mut self, frame: &Frame) -> Vec<Decision> {
        let at = self.state.frontier;
        self.state.frontier += 1;
        self.unflushed_voice.push_back(frame.voice);

        if frame.voice {
            self.state.silence_run = 0;
        } else {
            self.state.silence_run += 1;
            self.cut_in_silence();
        }

        let dominant = frame.dominant();
        self.follow_dominant(dominant);
        if let Some(speaker) = dominant {
            if self.state.dominant_run == SPEAKER_STABLE {
                self.hand_over_to(speaker, at);
            }
            self.last_heard[speaker] = Some(at);
        }

        if self.state.frontier - self.state.flushed >= LATENCY_LIMIT {
            // More than fits the staging, so the cut also uploads it.
            self.cut(self.state.frontier, CutRule::MaxLatency);
        }
        self.finish_step()
    }

    /// Ends the session: uploads what is left, unless it is all silence.
    pub fn stop(&mut self) -> Vec<Decision> {
        let CutState { flushed, cut, frontier, .. } = self.state;
        if frontier > flushed && !self.has_voice_before(frontier) {
            // Discarding needs an empty staging, and only speech is ever staged.
            self.discard(frontier);
        } else {
            if frontier > cut {
                self.cut(frontier, CutRule::Stop);
            }
            self.flush(FlushReason::Stop);
        }
        self.finish_step()
    }

    fn cut_in_silence(&mut self) {
        let CutState { frontier, silence_run, .. } = self.state;
        // Without speech there is nothing to seal: the silence at the start of a session,
        // or one that goes on after a forced cut.
        if silence_run == SILENCE_CUT && self.has_voice_before(frontier) {
            self.cut(frontier, CutRule::Silence);
        }
        if silence_run == LONG_SILENCE {
            self.flush(FlushReason::LongSilence);
        }
        // From then on only the newest silence is kept, in case someone speaks again.
        if silence_run >= LONG_SILENCE && self.state.cut == self.state.flushed {
            let kept = frontier - PRE_ROLL;
            if kept > self.state.cut {
                self.discard(kept);
            }
        }
    }

    fn follow_dominant(&mut self, dominant: Option<usize>) {
        let goes_on = dominant.is_some() && dominant == self.state.dominant;
        self.state.dominant_run = match dominant {
            None => 0,
            Some(_) if goes_on => self.state.dominant_run + 1,
            Some(_) => 1,
        };
        self.state.dominant = dominant;
    }

    /// `speaker` has now been heard best long enough. If it isn't their turn yet, what
    /// was said before belongs to someone else and is uploaded.
    fn hand_over_to(&mut self, speaker: usize, at: usize) {
        let Some(from) = self.state.speaker else {
            self.state.speaker = Some(speaker);
            self.decisions.push(Decision::FirstSpeaker { at, speaker });
            return;
        };
        if from == speaker {
            return;
        }
        // The waiting only delays the decision. It is made on the frames where one
        // speaker ended and the other began.
        let began = at + 1 - self.state.dominant_run;
        let ended = self.last_heard[from].expect("whose turn it is was heard") + 1;
        let middle = usize::midpoint(ended, began);
        let already_cut = ended <= self.state.cut + SPEAKER_LAG;
        // Without a voice before the middle there is only silence to upload. That
        // happens when the old speaker flickers in a pause that is being discarded.
        if !already_cut && self.has_voice_before(middle) {
            self.cut(middle, CutRule::SpeakerChange);
        }
        self.flush(FlushReason::SpeakerChange);
        self.decisions.push(Decision::SpeakerChange { at, from, to: speaker });
        self.state.speaker = Some(speaker);
    }

    fn cut(&mut self, at: usize, rule: CutRule) {
        debug_assert!(self.state.cut < at && at <= self.state.frontier, "cut at {at} in {:?}", self.state);
        self.state.cut = at;
        self.decisions.push(Decision::Cut { at, rule });
        if self.state.cut - self.state.flushed > STAGING_LIMIT {
            let forced = rule == CutRule::MaxLatency;
            self.flush(if forced { FlushReason::MaxLatency } else { FlushReason::SizeLimit });
        }
    }

    /// Uploads what is staged, if anything is.
    fn flush(&mut self, reason: FlushReason) {
        let frames = self.state.flushed..self.state.cut;
        if !frames.is_empty() {
            self.advance_flushed(frames.end);
            self.decisions.push(Decision::Flush(Flush { frames, speaker: self.state.speaker, reason }));
        }
    }

    /// Skips the silence before `end`.
    fn discard(&mut self, end: usize) {
        debug_assert_eq!(self.state.cut, self.state.flushed, "staged audio is never discarded");
        self.decisions.push(Decision::Discard(self.state.flushed..end));
        self.advance_flushed(end);
        self.state.cut = end;
    }

    fn advance_flushed(&mut self, to: usize) {
        self.unflushed_voice.drain(..to - self.state.flushed);
        self.state.flushed = to;
    }

    /// Whether a voice is in what isn't flushed yet, up to `end`.
    fn has_voice_before(&self, end: usize) -> bool {
        let frames = end.saturating_sub(self.state.flushed);
        self.unflushed_voice.iter().take(frames).any(|voice| *voice)
    }

    fn finish_step(&mut self) -> Vec<Decision> {
        let CutState { flushed, cut, frontier, .. } = self.state;
        debug_assert!(flushed <= cut && cut <= frontier);
        debug_assert_eq!(self.unflushed_voice.len(), frontier - flushed);
        mem::take(&mut self.decisions)
    }
}

#[cfg(test)]
mod tests;
