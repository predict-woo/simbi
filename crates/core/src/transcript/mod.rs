//! `transcript.vtt`: what was said, by whom and when.
//!
//! The file only grows. The header is written once, then every [`Entry`] is one
//! append, after which the file is valid WebVTT again. Reading is strict: one
//! malformed block rejects the whole file, so that a view can keep showing the last
//! good version while someone is editing it.

pub mod citation;
mod parse;
pub mod speaker;
mod write;

use std::path::Path;
use std::time::Duration;
use std::{fs, io};

use crate::WallClock;

pub use parse::{ParseError, is_newline};
pub use write::{header, split_voice, voice, voice_tag};

/// A parsed transcript. Parse one from text with [`str::parse`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transcript {
    pub entries: Vec<Entry>,
}

/// One block of a transcript. Times are positions in the note's audio, kept to the
/// millisecond.
///
/// `Display` writes the block as it is appended to the file, leading blank line
/// included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Cue(Cue),
    /// A long silence, which has audio but no cue.
    Gap {
        start: Duration,
        end: Duration,
    },
    SessionStart(SessionMark),
    SessionEnd(SessionMark),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    /// Counts from 1, across sessions.
    pub index: u32,
    pub start: Duration,
    pub end: Duration,
    pub speaker: String,
    pub text: String,
    /// Goes on in the middle of the previous cue's sentence.
    pub continuation: bool,
}

/// Where a recording session starts or ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionMark {
    /// Counts from 1.
    pub session: u32,
    pub at: WallClock,
    pub offset: Duration,
}

/// Why a transcript could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Parse(#[from] ParseError),
}

impl Transcript {
    pub fn load(path: &Path) -> Result<Self, LoadError> {
        Ok(fs::read_to_string(path)?.parse()?)
    }

    pub fn cues(&self) -> impl Iterator<Item = &Cue> {
        self.entries.iter().filter_map(Entry::as_cue)
    }

    /// Whether anything was said. Notes get a summary and a title only then.
    pub fn has_cues(&self) -> bool {
        self.cues().next().is_some()
    }

    /// The entry to show for `position` in the audio, as an index into `entries`:
    /// the cue being spoken, else the last one that started before, else the first.
    pub fn cue_at(&self, position: Duration) -> Option<usize> {
        let cues = || self.entries.iter().enumerate().filter_map(|(at, entry)| Some((at, entry.as_cue()?)));
        cues()
            .find(|(_, cue)| (cue.start..cue.end).contains(&position))
            .or_else(|| cues().rfind(|(_, cue)| cue.start <= position))
            .or_else(|| cues().next())
            .map(|(at, _)| at)
    }
}

impl Entry {
    pub fn as_cue(&self) -> Option<&Cue> {
        match self {
            Self::Cue(cue) => Some(cue),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temporary_note;

    fn cue(start: u64, end: u64) -> Entry {
        Entry::Cue(Cue {
            index: 1,
            start: Duration::from_secs(start),
            end: Duration::from_secs(end),
            speaker: "A".into(),
            text: "words".into(),
            continuation: false,
        })
    }

    fn session_start() -> Entry {
        let at = "1970-01-01T00:00:00Z".parse().unwrap();
        Entry::SessionStart(SessionMark { session: 1, at, offset: Duration::ZERO })
    }

    #[test]
    fn a_position_leads_to_the_cue_around_it_or_the_nearest_before() {
        let gap = Entry::Gap { start: Duration::from_secs(15), end: Duration::from_secs(30) };
        let transcript = Transcript { entries: vec![session_start(), cue(10, 15), gap, cue(30, 40)] };
        let at = |seconds| transcript.cue_at(Duration::from_secs(seconds));
        assert_eq!(at(12), Some(1), "inside a cue");
        assert_eq!(at(20), Some(1), "after it, before the next");
        assert_eq!(at(99), Some(3), "after all of them");
        assert_eq!(at(3), Some(1), "before all of them");

        assert_eq!(Transcript::default().cue_at(Duration::ZERO), None);
        assert_eq!(Transcript { entries: vec![session_start()] }.cue_at(Duration::ZERO), None);
    }

    #[test]
    fn a_transcript_has_cues_once_something_was_said() {
        let (_folder, note) = temporary_note();
        let path = note.transcript_file();
        let has_cues = || Transcript::load(&path).is_ok_and(|transcript| transcript.has_cues());
        assert!(!has_cues(), "no file");

        let mut text = header("Standup") + &session_start().to_string();
        fs::write(&path, &text).unwrap();
        assert!(!has_cues(), "a session but no words");

        text += &cue(0, 1).to_string();
        fs::write(&path, &text).unwrap();
        assert!(has_cues());

        fs::write(&path, text + "\nbroken\n").unwrap();
        assert!(!has_cues(), "not a valid transcript");
    }
}
