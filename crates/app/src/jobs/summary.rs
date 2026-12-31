//! Writing the AI notes, `summary.md`.
//!
//! Codex writes the file itself. While it starts over, the old one waits in the note's state
//! folder, and comes back if nothing replaces it.

use std::fs;
use std::io::{self, ErrorKind};

use gpui_kit::{Context, EventEmitter, Task};
use simbi_codex::Jobs as Agents;
use simbi_core::NoteFolder;

pub struct Summary {
    note: NoteFolder,
    state: SummaryState,
}

pub enum SummaryState {
    Idle,
    Writing {
        /// There is nothing to show until it is done. The file alone would not say so: it
        /// appears some seconds before.
        is_first: bool,
        _run: Task<()>,
    },
    /// The last attempt didn't work.
    Failed,
}

/// The AI notes are as good as they get, whether that worked or not.
pub struct SummaryEnded;

impl EventEmitter<SummaryEnded> for Summary {}

impl Summary {
    pub fn new(note: NoteFolder) -> Self {
        // The app may have quit in the middle of starting over.
        settle_previous(&note, false);
        Self { note, state: SummaryState::Idle }
    }

    /// AI notes that are being written for the first time forever, for looking at that.
    pub fn made_up(note: NoteFolder) -> Self {
        Self { note, state: SummaryState::Writing { is_first: true, _run: Task::ready(()) } }
    }

    pub fn state(&self) -> &SummaryState {
        &self.state
    }

    pub fn is_writing(&self) -> bool {
        matches!(self.state, SummaryState::Writing { .. })
    }

    /// Brings the AI notes up to date, or writes new ones without looking at the old ones.
    /// Whatever the user typed has to be saved before.
    pub fn start(&mut self, agents: Agents, from_scratch: bool, cx: &mut Context<Self>) {
        if from_scratch && let Err(error) = set_aside(&self.note) {
            tracing::error!("setting the AI notes aside failed: {error}");
        }
        let note = self.note.clone();
        let is_first = !note.summary_file().exists();
        let run = cx.spawn(async move |this, cx| {
            let result = agents.summarize(&note).await;
            if let Err(error) = &result {
                tracing::error!("writing the AI notes failed: {error}");
            }
            settle_previous(&note, result.is_err());
            // Nobody is told when the note was closed for good meanwhile.
            _ = this.update(cx, |this, cx| {
                this.state = if result.is_ok() { SummaryState::Idle } else { SummaryState::Failed };
                cx.emit(SummaryEnded);
                cx.notify();
            });
        });
        self.state = SummaryState::Writing { is_first, _run: run };
        cx.notify();
    }

    /// The user has seen that it failed.
    pub fn forget_failure(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, SummaryState::Failed) {
            self.state = SummaryState::Idle;
            cx.notify();
        }
    }
}

fn set_aside(note: &NoteFolder) -> io::Result<()> {
    let previous = note.previous_summary_file();
    if let Some(folder) = previous.parent() {
        note.create_dir(folder)?;
    }
    absent_is_fine(fs::rename(note.summary_file(), previous))
}

/// Ends what [`set_aside`] began: a new file replaces the old one for good, and without one, or
/// after a failure, the old one comes back.
fn settle_previous(note: &NoteFolder, has_failed: bool) {
    let (summary, previous) = (note.summary_file(), note.previous_summary_file());
    let settled = if summary.exists() && !has_failed {
        absent_is_fine(fs::remove_file(previous))
    } else {
        absent_is_fine(fs::rename(previous, summary))
    };
    if let Err(error) = settled {
        tracing::error!("putting the previous AI notes back failed: {error}");
    }
}

fn absent_is_fine(result: io::Result<()>) -> io::Result<()> {
    result.or_else(|error| if error.kind() == ErrorKind::NotFound { Ok(()) } else { Err(error) })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _folder: tempfile::TempDir,
        note: NoteFolder,
    }

    fn note_with(summary: &str) -> Fixture {
        let folder = tempfile::tempdir().unwrap();
        let note = NoteFolder::new(folder.path().join("Standup"));
        fs::create_dir(note.path()).unwrap();
        fs::write(note.summary_file(), summary).unwrap();
        Fixture { _folder: folder, note }
    }

    fn summary(note: &NoteFolder) -> Option<String> {
        fs::read_to_string(note.summary_file()).ok()
    }

    #[test]
    fn starting_over_replaces_the_old_notes_for_good() {
        let Fixture { note, _folder } = note_with("old");
        set_aside(&note).unwrap();
        assert_eq!(summary(&note), None);
        fs::write(note.summary_file(), "new").unwrap();
        settle_previous(&note, false);
        assert_eq!(summary(&note).unwrap(), "new");
        assert!(!note.previous_summary_file().exists());
    }

    #[test]
    fn a_failure_brings_the_old_notes_back_over_a_half_written_file() {
        let Fixture { note, _folder } = note_with("old");
        set_aside(&note).unwrap();
        fs::write(note.summary_file(), "half").unwrap();
        settle_previous(&note, true);
        assert_eq!(summary(&note).unwrap(), "old");
    }

    #[test]
    fn a_failed_update_keeps_the_file_that_was_there_all_along() {
        let Fixture { note, _folder } = note_with("old");
        settle_previous(&note, true);
        assert_eq!(summary(&note).unwrap(), "old");
    }

    #[test]
    fn notes_set_aside_by_a_launch_that_ended_come_back() {
        let Fixture { note, _folder } = note_with("old");
        set_aside(&note).unwrap();
        Summary::new(note.clone());
        assert_eq!(summary(&note).unwrap(), "old");
    }
}
