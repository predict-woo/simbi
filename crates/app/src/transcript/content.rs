//! A transcript as the lines that show it.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::SharedString;
use simbi_core::transcript::{Entry, LoadError, Transcript, citation, speaker};
use simbi_core::{NoteFolder, WallClock};

/// What was found at a note's `transcript.vtt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptFile {
    Missing,
    /// It does not parse, perhaps only because it is being written.
    Damaged,
    Read(Content),
}

impl TranscriptFile {
    pub fn read(note: &NoteFolder) -> Self {
        match Transcript::load(&note.transcript_file()) {
            Ok(transcript) => Self::Read(Content::new(&transcript)),
            Err(LoadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => Self::Missing,
            Err(error) => {
                tracing::debug!("the transcript can't be read: {error}");
                Self::Damaged
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Content {
    lines: Vec<Line>,
    /// Everyone who speaks, in the order they are first heard. Their place is their color,
    /// which stays the same when somebody new joins or gets a name.
    speakers: Vec<SharedString>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub start: Duration,
    pub end: Duration,
    pub kind: LineKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineKind {
    Speech {
        speaker: SharedString,
        /// The speaker's place among all speakers.
        slot: usize,
        text: SharedString,
        /// Goes on in the middle of the previous line's sentence.
        continues: bool,
    },
    Silence,
    Session {
        number: u32,
        at: WallClock,
    },
}

impl Content {
    fn new(transcript: &Transcript) -> Self {
        let mut speakers: Vec<SharedString> = Vec::new();
        let mut slot_of = |name: &str| {
            speakers.iter().position(|speaker| speaker == name).unwrap_or_else(|| {
                speakers.push(name.to_owned().into());
                speakers.len() - 1
            })
        };
        let lines = transcript
            .entries
            .iter()
            .filter_map(|entry| {
                Some(match entry {
                    Entry::Cue(cue) => Line {
                        start: cue.start,
                        end: cue.end,
                        kind: LineKind::Speech {
                            slot: slot_of(&cue.speaker),
                            speaker: cue.speaker.clone().into(),
                            text: cue.text.clone().into(),
                            continues: cue.continuation,
                        },
                    },
                    Entry::Gap { start, end } => Line { start: *start, end: *end, kind: LineKind::Silence },
                    Entry::SessionStart(mark) => Line {
                        start: mark.offset,
                        end: mark.offset,
                        kind: LineKind::Session { number: mark.session, at: mark.at },
                    },
                    // The next session's start says it already.
                    Entry::SessionEnd(_) => return None,
                })
            })
            .collect();
        Self { lines, speakers }
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub fn has_speech(&self) -> bool {
        !self.speakers.is_empty()
    }

    /// The color slot of the speaker `name`. If nothing they said is here yet, it is the one
    /// they are going to have.
    pub fn slot_of(&self, name: &str) -> usize {
        let known = |name: &str| self.speakers.iter().position(|speaker| speaker == name);
        known(name).unwrap_or_else(|| {
            // Speakers are numbered in the order in which they are heard, so these come first.
            let before = 0..speaker::slot(name).unwrap_or_default();
            self.speakers.len() + before.filter(|slot| known(&speaker::label(*slot)).is_none()).count()
        })
    }

    /// The line being spoken at `position`, or else the last one before. Until someone speaks it
    /// is the first one.
    pub fn line_at(&self, position: Duration) -> Option<usize> {
        let last = self.speech().take_while(|(_, line)| line.start <= position).last();
        last.or_else(|| self.speech().next()).map(|(index, _)| index)
    }

    /// The line a citation of `position` means.
    ///
    /// AI notes cite the start of a line, rounded down to the second, so that is what counts
    /// first.
    pub fn line_cited_at(&self, position: Duration) -> Option<usize> {
        self.line_starting_at(position).map(|(index, _)| index).or_else(|| self.line_at(position))
    }

    /// Where to listen for what a citation of `position` means. A second earlier someone else
    /// may still be speaking.
    pub fn start_cited_at(&self, position: Duration) -> Duration {
        self.line_starting_at(position).map_or(position, |(_, line)| line.start)
    }

    /// The line that starts in the second after `position`.
    fn line_starting_at(&self, position: Duration) -> Option<(usize, &Line)> {
        let second = position..position + Duration::from_secs(1);
        self.speech().find(|(_, line)| second.contains(&line.start))
    }

    /// The whole conversation, for pasting it somewhere else.
    pub fn as_text(&self) -> String {
        let lines = self.lines.iter().filter_map(|line| match &line.kind {
            LineKind::Speech { speaker, text, .. } => {
                Some(format!("{speaker} ({}): {text}", citation::render(line.start)))
            }
            LineKind::Silence | LineKind::Session { .. } => None,
        });
        lines.collect::<Vec<_>>().join("\n")
    }

    fn speech(&self) -> impl Iterator<Item = (usize, &Line)> {
        self.lines.iter().enumerate().filter(|(_, line)| matches!(line.kind, LineKind::Speech { .. }))
    }

    /// What has to be drawn again to show `new` instead: which lines go, and how many come.
    pub fn difference(&self, new: &Self) -> (Range<usize>, usize) {
        let (old, new) = (&self.lines, &new.lines);
        let start = old.iter().zip(new).take_while(|(old, new)| old == new).count();
        let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(old, new)| old == new).count();
        (start..old.len() - end, new.len() - start - end)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const TRANSCRIPT: &str = "\
WEBVTT

NOTE simbi note=\"Standup\"

NOTE session 1 start=2026-07-16T10:00:00+09:00 offset=00:00:00.000

1
00:00:01.000 --> 00:00:03.000
<v Speaker 2>Shall we start?</v>

2
00:00:03.500 --> 00:00:05.000
<v Speaker 1>Yes.</v>

NOTE session 1 end=2026-07-16T10:01:00+09:00 offset=00:00:10.000
";

    pub fn content(text: &str) -> Content {
        Content::new(&text.parse().unwrap())
    }

    fn slots(content: &Content) -> Vec<usize> {
        let slot = |line: &Line| match line.kind {
            LineKind::Speech { slot, .. } => Some(slot),
            _ => None,
        };
        content.lines().iter().filter_map(slot).collect()
    }

    #[test]
    fn a_session_shows_where_it_starts_but_not_where_it_ends() {
        let content = content(TRANSCRIPT);
        assert_eq!(content.lines().len(), 3);
        assert!(matches!(content.lines()[0].kind, LineKind::Session { number: 1, .. }));
        assert!(content.has_speech());
    }

    #[test]
    fn speakers_keep_their_color_when_they_get_a_name() {
        let before = content(TRANSCRIPT);
        assert_eq!(slots(&before), [0, 1]);
        assert_eq!(slots(&content(&TRANSCRIPT.replace("Speaker 2", "Zoe"))), [0, 1]);
        assert_eq!((before.slot_of("Speaker 1"), before.slot_of("Speaker 3")), (1, 2));
        assert_eq!(["Speaker 1", "Speaker 2"].map(|name| Content::default().slot_of(name)), [0, 1]);
    }

    #[test]
    fn a_position_belongs_to_the_line_that_was_spoken_last() {
        let content = content(TRANSCRIPT);
        let millis = Duration::from_millis;
        assert_eq!(
            [0, 1000, 3200, 3500, 5000].map(|at| content.line_at(millis(at))),
            [Some(1), Some(1), Some(1), Some(2), Some(2)],
            "before the first line it is that one"
        );
    }

    #[test]
    fn a_citation_means_the_line_that_starts_in_its_second() {
        let content = content(TRANSCRIPT);
        let cited = |seconds| content.line_cited_at(Duration::from_secs(seconds));
        // The first line is still being spoken when second 3 begins, but it is the second one
        // that starts there.
        assert_eq!([0, 1, 2, 3, 4, 9].map(cited), [Some(1), Some(1), Some(1), Some(2), Some(2), Some(2)]);
    }

    #[test]
    fn a_citation_is_heard_from_the_start_of_its_line_or_else_from_its_second() {
        let content = content(TRANSCRIPT);
        let heard = |seconds| content.start_cited_at(Duration::from_secs(seconds)).as_millis();
        assert_eq!([0, 1, 2, 3, 4].map(heard), [0, 1000, 2000, 3500, 4000]);
    }

    #[test]
    fn only_what_differs_is_drawn_again() {
        let old = content(TRANSCRIPT);
        let corrected = content(&TRANSCRIPT.replace("Yes.", "Yes!"));
        assert_eq!(old.difference(&corrected), (2..3, 1));
        assert_eq!(old.difference(&old), (3..3, 0));
        assert_eq!(Content::default().difference(&old), (0..0, 3));
        assert_eq!(old.difference(&Content::default()), (0..3, 0));
    }
}
