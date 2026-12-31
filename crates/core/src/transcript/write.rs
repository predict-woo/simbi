use std::fmt;
use std::time::Duration;

use super::{Cue, Entry, SessionMark};

/// The start of a new transcript.
pub fn header(note_name: &str) -> String {
    format!("WEBVTT\n\nNOTE simbi note=\"{note_name}\"\n")
}

/// The tag that opens every cue. Renaming a speaker replaces exactly this.
pub fn voice_tag(speaker: &str) -> String {
    format!("<v {speaker}>")
}

/// A cue's payload: who, then what.
pub fn voice(speaker: &str, text: &str) -> String {
    voice_tag(speaker) + text
}

/// The speaker and the text of a cue's payload, or `None` without a voice tag.
pub fn split_voice(payload: &str) -> Option<(&str, &str)> {
    payload.strip_prefix("<v ")?.split_once('>')
}

/// A position as `HH:MM:SS.mmm`.
struct Position(Duration);

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let millis = (self.0.as_nanos() + 500_000) / 1_000_000;
        let (seconds, millis) = (millis / 1000, millis % 1000);
        write!(f, "{:02}:{:02}:{:02}.{millis:03}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }
}

impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cue(Cue { index, start, end, speaker, text, continuation }) => {
                if *continuation {
                    f.write_str("\nNOTE continuation\n")?;
                }
                writeln!(f, "\n{index}\n{} --> {}\n{}", Position(*start), Position(*end), voice(speaker, text))
            }
            // A note must not contain "-->", so positions are written as key=value.
            Self::Gap { start, end } => writeln!(f, "\nNOTE gap start={} end={}", Position(*start), Position(*end)),
            Self::SessionStart(SessionMark { session, at, offset }) => {
                writeln!(f, "\nNOTE session {session} start={at} offset={}", Position(*offset))
            }
            Self::SessionEnd(SessionMark { session, at, offset }) => {
                writeln!(f, "\nNOTE session {session} end={at} offset={}", Position(*offset))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_are_rounded_to_milliseconds() {
        for (micros, written) in [
            (0, "00:00:00.000"),
            (7_360_000, "00:00:07.360"),
            (3_730_250_400, "01:02:10.250"),
            (500, "00:00:00.001"),
            (59_999_500, "00:01:00.000"),
            (360_000_000_000, "100:00:00.000"),
        ] {
            assert_eq!(Position(Duration::from_micros(micros)).to_string(), written);
        }
    }

    #[test]
    fn a_payload_starts_with_the_voice_tag() {
        assert_eq!(voice("Alice", "hi"), voice_tag("Alice") + "hi");
    }

    #[test]
    fn a_payload_splits_back_into_speaker_and_text() {
        let payload = voice("Dana K.", "a > b, right?");
        assert_eq!(split_voice(&payload), Some(("Dana K.", "a > b, right?")));
        assert_eq!(split_voice("no tag"), None);
        assert_eq!(split_voice("<v unfinished"), None);
    }
}
