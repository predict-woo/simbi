//! What is about to be written to `transcript.vtt`, in the order of the timeline.

use std::collections::{HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use simbi_core::transcript::{Entry, header};
use simbi_core::{NoteFolder, write_atomically};

use super::edits::{self, CueEdits};
use super::recovery::Mark;
use super::segment::Segment;

/// Writes the transcript, and nobody else does while it exists.
///
/// Uploads finish in any order, but a cue is written only after everything before it.
/// Every write leaves a valid file.
pub(super) struct Outbox {
    path: PathBuf,
    note_name: String,
    queue: VecDeque<Slot>,
}

enum Slot {
    Ready(Entry),
    /// Its text is on the way.
    Awaiting(Segment),
}

impl Outbox {
    pub fn new(note: &NoteFolder) -> Self {
        Self { path: note.transcript_file(), note_name: note.name().as_str().into(), queue: VecDeque::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// The session marks among it.
    pub fn marks(&self) -> HashSet<Mark> {
        let mark = |slot: &Slot| if let Slot::Ready(entry) = slot { Mark::of(entry) } else { None };
        self.queue.iter().filter_map(mark).collect()
    }

    pub fn append(&mut self, entry: Entry) {
        self.queue.push_back(Slot::Ready(entry));
    }

    /// Keeps a place for a cue until its text is known.
    pub fn reserve(&mut self, segment: Segment) {
        self.queue.push_back(Slot::Awaiting(segment));
    }

    pub fn fill_in(&mut self, cue: u32, text: &str) {
        let slot = self.queue.iter_mut().find(|slot| matches!(slot, Slot::Awaiting(segment) if segment.cue == cue));
        if let Some(slot) = slot
            && let Slot::Awaiting(segment) = slot
        {
            *slot = Slot::Ready(Entry::Cue(segment.clone().into_cue(edits::valid_text(text))));
        }
    }

    /// Writes everything up to the first cue without text and reports the cues among
    /// it. After an error the rest is still here, to try again.
    pub fn flush(&mut self, mut written: impl FnMut(u32)) -> io::Result<()> {
        while let Some(Slot::Ready(entry)) = self.queue.front() {
            self.write(entry)?;
            if let Some(cue) = entry.as_cue() {
                written(cue.index);
            }
            self.queue.pop_front();
        }
        Ok(())
    }

    fn write(&self, entry: &Entry) -> io::Result<()> {
        if !self.path.exists() {
            write_atomically(&self.path, header(&self.note_name))?;
        }
        let mut file = OpenOptions::new().read(true).append(true).open(&self.path)?;
        let end = file.metadata()?.len();
        let mut block = entry.to_string();
        if !ends_with_newline(&mut file, end)? {
            // Another editor took it away. The entry would become part of the last cue.
            block.insert(0, '\n');
        }
        file.write_all(block.as_bytes()).inspect_err(|_| {
            // A full disk can take half an entry, and it is written again whole.
            if let Err(error) = file.set_len(end) {
                tracing::error!("half an entry stays in the transcript: {error}");
            }
        })
    }

    /// Edits what is in the file already. Returns whether anything changed.
    pub fn edit(&self, edits: &CueEdits) -> io::Result<bool> {
        if edits.is_empty() || !self.path.exists() {
            return Ok(false);
        }
        match edits::apply(&fs::read_to_string(&self.path)?, edits) {
            Some(edited) => write_atomically(&self.path, edited).map(|()| true),
            None => Ok(false),
        }
    }
}

fn ends_with_newline(file: &mut fs::File, end: u64) -> io::Result<bool> {
    let Some(last) = end.checked_sub(1) else { return Ok(true) };
    let mut byte = [0];
    file.seek(SeekFrom::Start(last))?;
    file.read_exact(&mut byte)?;
    Ok(byte == *b"\n")
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    use super::*;
    use crate::testing::{segment, temporary_note, transcript};

    fn gap() -> Entry {
        Entry::Gap { start: Duration::ZERO, end: Duration::from_secs(1) }
    }

    fn flush(outbox: &mut Outbox) -> Vec<u32> {
        let mut written = Vec::new();
        outbox.flush(|cue| written.push(cue)).unwrap();
        written
    }

    #[test]
    fn cues_are_written_in_order_whichever_text_comes_first() {
        let (_folder, note) = temporary_note();
        let mut outbox = Outbox::new(&note);
        outbox.reserve(segment(1));
        outbox.append(gap());
        outbox.reserve(segment(2));
        outbox.reserve(segment(3));

        outbox.fill_in(2, "second");
        assert!(flush(&mut outbox).is_empty());
        assert!(!note.transcript_file().exists(), "nothing is written before its turn");

        outbox.fill_in(1, "first");
        assert_eq!(flush(&mut outbox), [1, 2]);
        assert_eq!(transcript(&note), ["1 Speaker 1: first", "gap", "2 Speaker 1: second"]);
        assert!(!outbox.is_empty());

        outbox.fill_in(3, "third");
        assert_eq!(flush(&mut outbox), [3]);
        assert!(outbox.is_empty());
    }

    #[test]
    fn a_new_transcript_starts_with_the_name_of_the_note() {
        let (_folder, note) = temporary_note();
        let mut outbox = Outbox::new(&note);
        outbox.append(gap());
        flush(&mut outbox);
        let text = fs::read_to_string(note.transcript_file()).unwrap();
        assert!(text.starts_with("WEBVTT\n\nNOTE simbi note=\"Standup\"\n\nNOTE gap "), "{text}");
    }

    #[test]
    fn text_is_made_safe_for_the_file() {
        let (_folder, note) = temporary_note();
        let mut outbox = Outbox::new(&note);
        outbox.reserve(segment(1));
        outbox.fill_in(1, " a --> b\n\nc ");
        flush(&mut outbox);
        assert_eq!(transcript(&note), ["1 Speaker 1: a → b c"]);
    }

    #[test]
    fn an_entry_that_cannot_be_written_is_kept_and_written_later() {
        let (_folder, note) = temporary_note();
        let mut outbox = Outbox::new(&note);
        outbox.append(gap());
        flush(&mut outbox);
        fs::set_permissions(note.transcript_file(), fs::Permissions::from_mode(0o444)).unwrap();

        outbox.reserve(segment(1));
        outbox.fill_in(1, "kept");
        let mut written = Vec::new();
        assert!(outbox.flush(|cue| written.push(cue)).is_err());
        assert!(written.is_empty() && !outbox.is_empty());

        fs::set_permissions(note.transcript_file(), fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(flush(&mut outbox), [1]);
        assert_eq!(transcript(&note), ["gap", "1 Speaker 1: kept"]);
    }

    #[test]
    fn a_missing_line_break_at_the_end_is_put_back() {
        let (_folder, note) = temporary_note();
        let mut outbox = Outbox::new(&note);
        outbox.reserve(segment(1));
        outbox.fill_in(1, "first");
        flush(&mut outbox);
        let text = fs::read_to_string(note.transcript_file()).unwrap();
        fs::write(note.transcript_file(), text.trim_end()).unwrap();

        outbox.reserve(segment(2));
        outbox.fill_in(2, "second");
        flush(&mut outbox);
        assert_eq!(transcript(&note), ["1 Speaker 1: first", "2 Speaker 1: second"]);
    }

    #[test]
    fn a_note_that_is_gone_does_not_come_back() {
        let (_folder, note) = temporary_note();
        fs::remove_dir_all(note.path()).unwrap();
        let mut outbox = Outbox::new(&note);
        outbox.append(gap());
        assert!(outbox.flush(|_| {}).is_err());
        assert!(!note.path().exists());
    }
}
