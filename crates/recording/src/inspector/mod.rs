//! What the pipeline inspector shows: every step of a recording, and how it adds up.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::Duration;

use crate::cut::{CutRule, CutState, Decision, Flush, FlushReason};
use crate::grid::frame_time;
use crate::speech::Frame;

/// Something a recording did.
#[derive(Clone, Debug, PartialEq)]
pub enum InspectorEvent {
    /// It has listened to more sound.
    Step(InspectorStep),
    /// A piece of audio waits for its upload.
    CueQueued {
        cue: u32,
        flush: Flush,
    },
    CueTranscribed {
        cue: u32,
        text: String,
    },
}

/// Frames count from the start of the session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InspectorStep {
    pub recording: bool,
    /// Where the session starts on the note's timeline.
    pub session_start: Duration,
    /// How many samples of the session have been heard.
    pub samples: usize,
    /// How many voice chunks have an answer.
    pub voice_chunks: usize,
    /// How many frames the speaker model has answered for.
    pub speaker_frames: usize,
    pub state: CutState,
    /// The number of the first one of `frames`.
    pub first_frame: usize,
    /// Frames that both models have answered for since the last step.
    pub frames: Vec<Frame>,
    pub decisions: Vec<Decision>,
}

const MAX_FRAMES: usize = 2_500;
const MAX_CUES: usize = 40;
const MAX_LOG: usize = 60;
const MAX_CUTS: usize = 200;

/// The recent past of a recording, ready to be drawn. Feed it every
/// [`InspectorEvent`]; it survives missing some.
#[derive(Clone, Debug, Default)]
pub struct InspectorTimeline {
    pub latest: InspectorStep,
    /// The number of the first one of `frames`.
    pub first_frame: usize,
    pub frames: VecDeque<Frame>,
    pub cues: VecDeque<InspectedCue>,
    /// Silence that is never uploaded.
    pub discarded: Vec<Range<usize>>,
    pub cuts: VecDeque<(usize, CutRule)>,
    /// The newest entry comes first.
    pub log: VecDeque<LogEntry>,
    next_log_id: u64,
    trimming: Option<Trimming>,
}

/// A silence that is being discarded, which makes a single entry of the log.
#[derive(Clone, Copy, Debug)]
struct Trimming {
    log_id: u64,
    frames: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectedCue {
    pub cue: u32,
    pub flush: Flush,
    /// `None` while it is on its way.
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub id: u64,
    /// Position on the note's timeline.
    pub time: Duration,
    /// The rule behind it, see [`rule_of_cut`].
    pub rule: &'static str,
    pub message: String,
}

/// The short name of a rule, as `docs/recording-algorithm.md` calls it.
pub fn rule_of_cut(rule: CutRule) -> &'static str {
    match rule {
        CutRule::Silence => "R1",
        CutRule::SpeakerChange => "R4",
        CutRule::MaxLatency => "R5",
        CutRule::Stop => "STOP",
    }
}

pub fn rule_of_flush(reason: FlushReason) -> &'static str {
    match reason {
        FlushReason::SizeLimit => "R2",
        FlushReason::LongSilence => "R3",
        FlushReason::SpeakerChange => "R4",
        FlushReason::MaxLatency => "R5",
        FlushReason::Stop => "STOP",
    }
}

impl InspectorTimeline {
    pub fn apply(&mut self, event: InspectorEvent) {
        match event {
            InspectorEvent::Step(step) => {
                self.add_frames(step.first_frame, &step.frames);
                self.latest = step;
                for decision in std::mem::take(&mut self.latest.decisions) {
                    self.add_decision(decision);
                }
            }
            InspectorEvent::CueQueued { cue, flush } => {
                let length = frame_time(flush.frames.len()).as_secs_f64();
                let speaker = flush.speaker.map(|speaker| format!(" [Speaker {}]", speaker + 1)).unwrap_or_default();
                let message = format!("flush {length:.1} s → upload (cue {cue}){speaker}");
                self.add_log(flush.frames.end, rule_of_flush(flush.reason), message);
                self.cues.push_back(InspectedCue { cue, flush, text: None });
                trim(&mut self.cues, MAX_CUES);
            }
            InspectorEvent::CueTranscribed { cue, text } => {
                if let Some(inspected) = self.cues.iter_mut().find(|inspected| inspected.cue == cue) {
                    inspected.text = Some(text);
                }
            }
        }
    }

    /// Frames keep their numbers, or everything would be drawn in the wrong place: an
    /// inspector may open in the middle of a recording and may miss some.
    fn add_frames(&mut self, first: usize, frames: &[Frame]) {
        if frames.is_empty() {
            return;
        }
        let end = self.first_frame + self.frames.len();
        if first < end {
            // Another session. Its frames have nothing to do with those before.
            *self = Self { log: std::mem::take(&mut self.log), next_log_id: self.next_log_id, ..Self::default() };
        }
        if self.frames.is_empty() {
            self.first_frame = first;
        }
        self.frames.resize(first - self.first_frame, Frame::default());
        self.frames.extend(frames);
        self.first_frame += trim(&mut self.frames, MAX_FRAMES);
        self.discarded.retain(|discarded| discarded.end > self.first_frame);
    }

    fn add_decision(&mut self, decision: Decision) {
        if !matches!(decision, Decision::Discard(_)) {
            self.trimming = None;
        }
        match decision {
            Decision::Cut { at, rule } => {
                self.cuts.push_back((at, rule));
                trim(&mut self.cuts, MAX_CUTS);
                let message = match rule {
                    CutRule::Silence => "silence cut: speech tail sealed into staging",
                    CutRule::SpeakerChange => "speaker cut at the turn midpoint",
                    CutRule::MaxLatency => "forced cut: unflushed span hit 30 s",
                    CutRule::Stop => "final cut at session stop",
                };
                _ = self.add_log(at, rule_of_cut(rule), message.into());
            }
            // Its cue comes next and says more.
            Decision::Flush(_) => {}
            Decision::Discard(frames) => self.add_discarded(frames),
            Decision::FirstSpeaker { at, speaker } => {
                let message = format!("first stable speaker → Speaker {} (no cut, no flush)", speaker + 1);
                _ = self.add_log(at, "R4", message);
            }
            Decision::SpeakerChange { at, from, to } => {
                _ = self.add_log(at, "R4", format!("speaker change: Speaker {} → Speaker {}", from + 1, to + 1));
            }
        }
    }

    /// Silence is discarded frame by frame.
    fn add_discarded(&mut self, frames: Range<usize>) {
        let before = self.trimming.map_or(0, |trimming| trimming.frames);
        let length = before + frames.len();
        let message = format!("trimming silence: {:.1} s discarded, never uploaded", frame_time(length).as_secs_f64());
        let entry = self.trimming.and_then(|trimming| self.log.iter_mut().find(|entry| entry.id == trimming.log_id));
        let log_id = match entry {
            Some(entry) => {
                entry.message = message;
                entry.id
            }
            None => self.add_log(frames.start, "R6", message),
        };
        self.trimming = Some(Trimming { log_id, frames: length });
        match self.discarded.last_mut().filter(|last| last.end == frames.start) {
            Some(last) => last.end = frames.end,
            None => self.discarded.push(frames),
        }
    }

    fn add_log(&mut self, frame: usize, rule: &'static str, message: String) -> u64 {
        let id = self.next_log_id;
        self.next_log_id += 1;
        self.log.push_front(LogEntry { id, time: self.latest.session_start + frame_time(frame), rule, message });
        self.log.truncate(MAX_LOG);
        id
    }
}

/// Drops the oldest entries beyond `limit` and returns how many.
fn trim<T>(entries: &mut VecDeque<T>, limit: usize) -> usize {
    entries.drain(..entries.len().saturating_sub(limit)).len()
}

#[cfg(test)]
mod tests;
