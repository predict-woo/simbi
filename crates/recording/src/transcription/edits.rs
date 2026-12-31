//! Changing cues that are in the transcript already.

use std::collections::HashMap;

use simbi_core::Transcript;
use simbi_core::transcript::{split_voice, voice};

/// A change to one cue. Its number and its times are never changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CueEdit {
    pub speaker: Option<Change>,
    pub text: Option<Change>,
}

/// Applies only while the cue still says `from`, so that an edit made from an older
/// copy never undoes a newer one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Change {
    pub from: String,
    pub to: String,
}

impl Change {
    fn between(from: &str, to: &str) -> Option<Self> {
        (from != to).then(|| Self { from: from.into(), to: to.into() })
    }

    fn applies_to(&self, current: &str) -> bool {
        self.from == current
    }
}

pub(super) type CueEdits = HashMap<u32, CueEdit>;

/// What was changed between two versions of a transcript, as far as it may be: the
/// text and the speaker of cues that are in both. New and removed cues, other numbers
/// and other times don't count, and neither does a version that isn't valid.
pub(super) fn between(before: &str, after: &str) -> CueEdits {
    let (Ok(before), Ok(after)) = (before.parse::<Transcript>(), after.parse::<Transcript>()) else {
        return CueEdits::new();
    };
    let before: HashMap<_, _> = before.cues().map(|cue| (cue.index, cue)).collect();
    let edit = |cue: &simbi_core::transcript::Cue| {
        let old = before.get(&cue.index)?;
        let edit = CueEdit {
            speaker: Change::between(&old.speaker, &cue.speaker),
            text: Change::between(&old.text, &cue.text),
        };
        (edit != CueEdit::default()).then_some((cue.index, edit))
    };
    after.cues().filter_map(edit).collect()
}

/// Applies the edits. Everything else stays as it is, byte by byte. `None` when that
/// changes nothing, or when the result isn't a valid transcript.
pub(super) fn apply(transcript: &str, edits: &CueEdits) -> Option<String> {
    let edited: Vec<_> = transcript.split("\n\n").map(|block| edit(block, edits)).collect();
    let edited = edited.join("\n\n");
    if edited == transcript {
        return None;
    }
    if let Err(error) = edited.parse::<Transcript>() {
        tracing::error!("edits would break the transcript, so they are dropped: {error}");
        return None;
    }
    Some(edited)
}

fn edit(block: &str, edits: &CueEdits) -> String {
    let changed = || {
        let cue = CueBlock::parse(block)?;
        let edit = edits.get(&cue.index)?;
        let speaker = edit.speaker.as_ref().filter(|change| change.applies_to(cue.speaker));
        let text = edit.text.as_ref().filter(|change| change.applies_to(cue.text));
        let payload = voice(
            &speaker.map_or(cue.speaker.to_owned(), |change| valid_speaker(&change.to)),
            &text.map_or(cue.text.to_owned(), |change| valid_text(&change.to)),
        );
        Some([cue.before, &payload, cue.after].concat())
    };
    changed().unwrap_or_else(|| block.to_owned())
}

/// Every cue and what it says, even if other parts of the transcript aren't valid.
pub(super) fn texts(transcript: &str) -> HashMap<u32, &str> {
    transcript.split("\n\n").filter_map(CueBlock::parse).map(|cue| (cue.index, cue.text)).collect()
}

/// A cue as it is in the file.
struct CueBlock<'a> {
    index: u32,
    /// Everything up to the payload.
    before: &'a str,
    speaker: &'a str,
    text: &'a str,
    /// Line breaks.
    after: &'a str,
}

impl<'a> CueBlock<'a> {
    fn parse(block: &'a str) -> Option<Self> {
        let end = block.trim_end_matches('\n').len();
        let (body, after) = block.split_at(end);
        let mut lines = body.trim_start_matches('\n').splitn(3, '\n');
        let index = lines.next()?.parse().ok()?;
        lines.next()?.contains(" --> ").then_some(())?;
        let payload = lines.next()?;
        let before = &body[..body.len() - payload.len()];
        let (speaker, text) = split_voice(payload)?;
        Some(Self { index, before, speaker, text, after })
    }
}

/// Text that a cue can hold: one line, without the arrow that WebVTT reserves.
pub(super) fn valid_text(text: &str) -> String {
    one_line(text).replace("-->", "→")
}

/// A name that a voice tag can hold: a `>` would end it.
fn valid_speaker(speaker: &str) -> String {
    one_line(&speaker.replace('>', ""))
}

fn one_line(text: &str) -> String {
    let lines: Vec<_> = text
        .split(|c| matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}'))
        .filter(|line| !line.is_empty())
        .collect();
    lines.join(" ").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIVE: &str = "WEBVTT

NOTE simbi note=\"Standup\"

1
00:00:00.000 --> 00:00:02.000
<v Speaker 1>Hello their.

NOTE fixer was here

2
00:00:02.000 --> 00:00:04.000
<v Speaker 2>I use cooper netties.
";

    fn apply_between(live: &str, before: &str, after: &str) -> String {
        apply(live, &between(before, after)).unwrap_or_else(|| live.into())
    }

    #[test]
    fn corrected_text_and_names_are_applied_and_nothing_else_changes() {
        let after = LIVE.replace("their", "there").replace("Speaker 2", "Bob").replace("cooper netties", "Kubernetes");
        assert_eq!(apply_between(LIVE, LIVE, &after), after);
    }

    #[test]
    fn cues_that_were_written_meanwhile_stay() {
        let new = "\n3\n00:00:04.000 --> 00:00:05.000\n<v Speaker 1>New.\n";
        let after = LIVE.replace("their", "there");
        assert_eq!(apply_between(&(LIVE.to_owned() + new), LIVE, &after), after + new);
    }

    #[test]
    fn an_edit_never_undoes_a_newer_one() {
        // The user renamed the speaker while the fixer worked on its copy.
        let live = LIVE.replace("Speaker 1", "Alice");
        let after = LIVE.replace("their", "there").replace("Speaker 1", "Bob");
        assert_eq!(apply_between(&live, LIVE, &after), live.replace("their", "there"));
    }

    #[test]
    fn new_removed_and_renumbered_cues_and_other_times_are_ignored() {
        let extra = LIVE.to_owned() + "\n9\n00:00:04.000 --> 00:00:05.000\n<v Speaker 1>Made up.\n";
        let removed = LIVE.split("\n\n2\n").next().unwrap().to_owned() + "\n";
        let renumbered = LIVE.replace("\n\n2\n", "\n\n7\n");
        let retimed = LIVE.replace("00:00:04.000", "00:09:00.000");
        for after in [extra, removed, renumbered, retimed] {
            assert_eq!(between(LIVE, &after), CueEdits::new(), "{after}");
        }
    }

    #[test]
    fn an_invalid_version_changes_nothing() {
        assert_eq!(between(LIVE, "I fixed the transcript for you!"), CueEdits::new());
        assert_eq!(between("", LIVE), CueEdits::new());
    }

    #[test]
    fn edits_are_made_safe_for_the_file() {
        let edit = CueEdit {
            speaker: Change::between("Speaker 1", "A > B\n"),
            text: Change::between("Hello their.", " one\n\ntwo --> three\r\n "),
        };
        let edited = apply(LIVE, &CueEdits::from([(1, edit)])).unwrap();
        assert!(edited.contains("<v A  B>one two → three\n"), "{edited}");
        edited.parse::<Transcript>().unwrap();
    }

    #[test]
    fn a_cue_of_several_lines_keeps_them_when_only_its_speaker_changes() {
        let live = LIVE.replace("Hello their.", "Hello\nthere.");
        let after = live.replace("Speaker 1", "Alice");
        assert_eq!(apply_between(&live, &live, &after), after);
    }

    #[test]
    fn edits_that_break_the_transcript_are_dropped() {
        let broken = LIVE.replace("NOTE fixer was here", "broken block");
        let edits = between(LIVE, &LIVE.replace("their", "there"));
        assert_eq!(apply(&broken, &edits), None);
    }

    #[test]
    fn cues_are_found_even_in_a_broken_transcript() {
        let broken = LIVE.replace("NOTE fixer was here", "broken block") + "\n\n3\n00:00";
        assert_eq!(texts(&broken), HashMap::from([(1, "Hello their."), (2, "I use cooper netties.")]));
    }

    #[test]
    fn blank_lines_between_cues_are_kept() {
        let live = LIVE.replace("\n\n2\n", "\n\n\n\n2\n") + "\n\n";
        let after = live.replace("their", "there").replace("cooper", "Cooper");
        assert_eq!(apply_between(&live, &live, &after), after);
    }
}
