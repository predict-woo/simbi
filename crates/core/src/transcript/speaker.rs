//! Speaker names: the default ones, and renaming a speaker throughout a transcript.

use std::{fs, io};

use super::{ParseError, Transcript, voice_tag};
use crate::{NoteFolder, write_atomically};

const PREFIX: &str = "Speaker ";

/// The default name of the speaker in `slot`, counted from 0: "Speaker 1" for 0.
pub fn label(slot: usize) -> String {
    format!("{PREFIX}{}", slot + 1)
}

/// The slot a default name stands for, or `None` for a speaker with a real name.
/// Speakers keep their color by it.
pub fn slot(name: &str) -> Option<usize> {
    name.strip_prefix(PREFIX)?.parse::<usize>().ok()?.checked_sub(1)
}

#[derive(Debug, thiserror::Error)]
pub enum RenameError {
    /// Empty, or it would end the voice tag early.
    #[error("a speaker's name can't be empty or contain \">\" or line breaks")]
    InvalidName,
    #[error("renaming would leave an invalid transcript: {0}")]
    WouldInvalidate(#[from] ParseError),
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// `transcript` with the speaker `from` called `to` in every session. Nothing but
/// the voice tags changes.
pub fn rename(transcript: &str, from: &str, to: &str) -> Result<String, RenameError> {
    if to.contains(['>', '\n']) || to.trim().is_empty() {
        return Err(RenameError::InvalidName);
    }
    let renamed = transcript.replace(&voice_tag(from), &voice_tag(to.trim()));
    renamed.parse::<Transcript>()?;
    Ok(renamed)
}

/// Renames a speaker in the note's transcript file.
pub fn rename_in_note(note: &NoteFolder, from: &str, to: &str) -> Result<(), RenameError> {
    let path = note.transcript_file();
    let renamed = rename(&fs::read_to_string(&path)?, from, to)?;
    Ok(write_atomically(&path, renamed)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temporary_note;

    const TRANSCRIPT: &str = "\
WEBVTT

NOTE simbi note=\"Rename Test\"

NOTE session 1 start=2026-07-16T10:00:00+09:00 offset=00:00:00.000

1
00:00:00.000 --> 00:00:02.000
<v Speaker 1>Hello there.

2
00:00:02.500 --> 00:00:04.000
<v Speaker 2>Hi!

NOTE session 1 end=2026-07-16T10:01:00+09:00 offset=00:00:04.500

NOTE session 2 start=2026-07-16T10:05:00+09:00 offset=00:00:04.500

3
00:00:05.000 --> 00:00:07.000
<v Speaker 1>Back again.
";

    #[test]
    fn default_names_count_from_1() {
        assert_eq!(label(0), "Speaker 1");
        assert_eq!(label(3), "Speaker 4");
    }

    #[test]
    fn a_default_name_leads_back_to_its_slot() {
        for expected in 0..8 {
            assert_eq!(slot(&label(expected)), Some(expected));
        }
    }

    #[test]
    fn other_names_have_no_slot() {
        for name in ["Alice", "Speaker ", "Speaker zero", "Speaker 0", "Speaker -2"] {
            assert_eq!(slot(name), None, "{name}");
        }
    }

    #[test]
    fn a_rename_reaches_every_session_and_changes_nothing_else() {
        let renamed = rename(TRANSCRIPT, "Speaker 1", " Alice Kim ").unwrap();
        assert_eq!(renamed.replace("<v Alice Kim>", "<v Speaker 1>"), TRANSCRIPT);

        let transcript: Transcript = renamed.parse().unwrap();
        let speakers: Vec<_> = transcript.cues().map(|cue| cue.speaker.as_str()).collect();
        assert_eq!(speakers, ["Alice Kim", "Speaker 2", "Alice Kim"]);
    }

    #[test]
    fn names_that_would_break_the_tag_or_the_file_are_refused() {
        for name in ["  ", "a>b", "a\nb"] {
            assert!(matches!(rename(TRANSCRIPT, "Speaker 1", name), Err(RenameError::InvalidName)), "{name:?}");
        }
    }

    #[test]
    fn a_broken_transcript_is_left_alone() {
        assert!(matches!(rename("WEBVTT\n\nbroken", "A", "B"), Err(RenameError::WouldInvalidate(_))));
    }

    #[test]
    fn renaming_an_unknown_speaker_changes_nothing() {
        assert_eq!(rename(TRANSCRIPT, "Speaker 9", "Nobody").unwrap(), TRANSCRIPT);
    }

    #[test]
    fn a_rename_in_a_note_leaves_a_valid_file() {
        let (_folder, note) = temporary_note();
        fs::write(note.transcript_file(), TRANSCRIPT).unwrap();
        rename_in_note(&note, "Speaker 2", "Bob Park").unwrap();
        let transcript = Transcript::load(&note.transcript_file()).unwrap();
        assert!(transcript.cues().any(|cue| cue.speaker == "Bob Park" && cue.text == "Hi!"));
    }
}
