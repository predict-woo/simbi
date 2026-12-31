use std::str::FromStr;
use std::time::Duration;

use super::{Cue, Entry, SessionMark, Transcript, split_voice};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("the transcript doesn't start with WEBVTT")]
    MissingHeader,
    #[error("malformed transcript block: {0:?}")]
    MalformedBlock(String),
}

impl FromStr for Transcript {
    type Err = ParseError;

    fn from_str(text: &str) -> Result<Self, ParseError> {
        let mut blocks =
            text.split("\n\n").map(|block| block.trim_matches(is_newline)).filter(|block| !block.is_empty());
        if blocks.next() != Some("WEBVTT") {
            return Err(ParseError::MissingHeader);
        }
        let mut entries = Vec::new();
        let mut continuation = false;
        for block in blocks {
            let malformed = || ParseError::MalformedBlock(block.to_owned());
            let first_line = block.split('\n').next().unwrap_or_default();
            if first_line == "NOTE continuation" {
                continuation = true;
            } else if first_line == "NOTE" || first_line.starts_with("NOTE ") {
                entries.extend(note(first_line).ok_or_else(malformed)?);
            } else {
                entries.push(Entry::Cue(cue(block, continuation).ok_or_else(malformed)?));
                continuation = false;
            }
        }
        Ok(Self { entries })
    }
}

fn cue(block: &str, continuation: bool) -> Option<Cue> {
    let mut lines = block.splitn(3, '\n');
    let index = lines.next()?.parse().ok()?;
    let (start, end) = lines.next()?.split_once(" --> ")?;
    let (start, end) = (position(start)?, position(end)?);
    let (speaker, text) = split_voice(lines.next()?)?;
    (start <= end).then(|| Cue { index, start, end, speaker: speaker.into(), text: text.into(), continuation })
}

/// The entry in a `NOTE` line. `Some(None)` for one that isn't ours: WebVTT allows
/// any comment, for example from the fixer. `None` for a malformed one of ours.
fn note(line: &str) -> Option<Option<Entry>> {
    if let Some(fields) = line.strip_prefix("NOTE gap ") {
        let start = position(field(fields, "start")?)?;
        let end = position(field(fields, "end")?)?;
        return Some(Some(Entry::Gap { start, end }));
    }
    if let Some(rest) = line.strip_prefix("NOTE session ") {
        let (session, fields) = rest.split_once(' ')?;
        let session = session.parse().ok()?;
        let offset = position(field(fields, "offset")?)?;
        let mark = |at: &str| Some(SessionMark { session, at: at.parse().ok()?, offset });
        return Some(Some(match field(fields, "start") {
            Some(start) => Entry::SessionStart(mark(start)?),
            None => Entry::SessionEnd(mark(field(fields, "end")?)?),
        }));
    }
    Some(None)
}

/// The value of `key` in `key=value other=value`.
fn field<'a>(fields: &'a str, key: &str) -> Option<&'a str> {
    fields.split(' ').filter_map(|pair| pair.split_once('=')).find(|(name, _)| *name == key).map(|(_, value)| value)
}

/// Reads `HH:MM:SS.mmm`.
fn position(text: &str) -> Option<Duration> {
    let (hours, rest) = text.split_once(':')?;
    let (minutes, rest) = rest.split_once(':')?;
    let (seconds, millis) = rest.split_once('.')?;
    if millis.len() != 3 {
        return None;
    }
    let seconds = number(hours)? * 3600 + number(minutes)? * 60 + number(seconds)?;
    Some(Duration::from_secs(seconds) + Duration::from_millis(number(millis)?))
}

/// Digits only, and few enough that hours of them still fit in a `u64` of seconds.
pub(super) fn number(digits: &str) -> Option<u64> {
    let all_digits = digits.bytes().all(|byte| byte.is_ascii_digit());
    all_digits.then(|| digits.parse::<u32>().ok())?.map(u64::from)
}

/// Whether `c` ends a line. The line breaks of Unicode, not only of WebVTT.
pub fn is_newline(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{header, voice};

    fn cue(index: u32, start: u64, end: u64, speaker: &str, text: &str) -> Cue {
        Cue {
            index,
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            speaker: speaker.into(),
            text: text.into(),
            continuation: false,
        }
    }

    #[test]
    fn a_whole_transcript_survives_writing_and_reading() {
        let mark = |at: &str, offset| SessionMark {
            session: 1,
            at: at.parse().unwrap(),
            offset: Duration::from_millis(offset),
        };
        let entries = vec![
            Entry::SessionStart(mark("2026-07-15T13:40:00+09:00", 0)),
            Entry::Cue(cue(1, 0, 7_360, "Speaker 1", "So the main thing for today is the pipeline refactor.")),
            Entry::Gap { start: Duration::from_millis(7_360), end: Duration::from_millis(12_480) },
            Entry::Cue(cue(2, 12_480, 19_360, "Speaker 2", "Right, and I think we should land it before Thursday.")),
            Entry::Cue(Cue {
                continuation: true,
                ..cue(3, 19_500, 24_000, "Speaker 2", "…and this cue continues mid-sentence.")
            }),
            Entry::SessionEnd(mark("2026-07-15T13:52:10+09:00", 730_240)),
        ];
        let text = entries.iter().fold(header("2026-07-15 Standup"), |text, entry| text + &entry.to_string());
        assert_eq!(text.parse(), Ok(Transcript { entries }));
    }

    #[test]
    fn a_written_payload_is_what_the_parser_accepts() {
        let text = header("n") + "\n1\n00:00:00.000 --> 00:00:01.000\n" + &voice("Speaker 2", "hello") + "\n";
        assert_eq!(text.parse(), Ok(Transcript { entries: vec![Entry::Cue(cue(1, 0, 1000, "Speaker 2", "hello"))] }));
    }

    #[test]
    fn one_malformed_block_rejects_the_file() {
        assert_eq!("not a vtt file".parse::<Transcript>(), Err(ParseError::MissingHeader));
        for block in [
            "1\n00:00:00.000 --> garbage\n<v A>x",
            "1\n00:00:05.000 --> 00:00:01.000\n<v A>backwards",
            "1\n00:00:00.000 --> 00:00:01.000\nno voice tag",
            "1\n00:00:00.000 --> 00:00:01.000",
            "one\n00:00:00.000 --> 00:00:01.000\n<v A>x",
            "1\n00:00:00.00 --> 00:00:01.000\n<v A>x",
            "1\n99999999999999999999:00:00.000 --> 00:00:01.000\n<v A>x",
            "NOTE gap start=xx end=yy",
            "NOTE session 1 offset=00:00:00.000",
            "NOTE session 1 start=yesterday offset=00:00:00.000",
            "STYLE\n::cue {}",
        ] {
            let text = format!("WEBVTT\n\n{block}\n");
            assert_eq!(text.parse::<Transcript>(), Err(ParseError::MalformedBlock(block.into())));
        }
    }

    #[test]
    fn unknown_notes_are_legal_and_ignored() {
        let text = "WEBVTT\n\nNOTE fixer pass 3 reviewed cues 1..4\n\nNOTE\nmore\n\n\
                    1\n00:00:00.000 --> 00:00:01.000\n<v Speaker 1>hi\n";
        assert_eq!(text.parse::<Transcript>().unwrap().entries.len(), 1);
    }

    #[test]
    fn a_cue_may_have_several_lines_or_no_words() {
        let text = "WEBVTT\n\n\n1\n00:00:00.000 --> 00:00:01.000\n<v A>two\nlines\n\n\n\n\
                    2\n00:00:01.000 --> 00:00:01.000\n<v A>\n";
        let transcript: Transcript = text.parse().unwrap();
        assert_eq!(transcript.cues().map(|cue| cue.text.as_str()).collect::<Vec<_>>(), ["two\nlines", ""]);
    }
}
