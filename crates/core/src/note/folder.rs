use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::FileName;

/// A note's folder, and where everything in it lives.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NoteFolder(PathBuf);

impl NoteFolder {
    /// The name of [`NoteFolder::files_dir`].
    pub const FILES: &str = "files";
    /// The name of [`NoteFolder::context_dir`].
    pub const CONTEXT: &str = "context";

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// Whether the folder at `path` is a note: whether it has a `note.md`.
    pub fn exists_at(path: &Path) -> bool {
        Self::new(path).note_file().exists()
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The note's title.
    pub fn name(&self) -> FileName {
        FileName::of(&self.0)
    }

    /// What the user wrote. Its existence makes the folder a note.
    pub fn note_file(&self) -> PathBuf {
        self.0.join("note.md")
    }

    /// One WebM/Opus recording that holds every session.
    pub fn audio_file(&self) -> PathBuf {
        self.0.join("audio.webm")
    }

    /// One WebVTT transcript that holds every session.
    pub fn transcript_file(&self) -> PathBuf {
        self.0.join("transcript.vtt")
    }

    /// The AI notes. Their tab shows as soon as the file exists.
    pub fn summary_file(&self) -> PathBuf {
        self.0.join("summary.md")
    }

    /// Attached originals, never modified.
    pub fn files_dir(&self) -> PathBuf {
        self.0.join(Self::FILES)
    }

    /// Markdown versions of the attached files.
    pub fn context_dir(&self) -> PathBuf {
        self.0.join(Self::CONTEXT)
    }

    /// The Markdown version of the attached file `file_name`.
    pub fn context_file(&self, file_name: &str) -> PathBuf {
        self.context_dir().join(format!("{file_name}.md"))
    }

    /// Hidden bookkeeping.
    pub fn state_dir(&self) -> PathBuf {
        self.0.join(".simbi")
    }

    pub fn state_file(&self) -> PathBuf {
        self.state_dir().join("state.json")
    }

    /// Cues waiting for transcription: `<cue>.webm` and `<cue>.json`.
    pub fn pending_dir(&self) -> PathBuf {
        self.state_dir().join("pending")
    }

    /// Cues whose transcription failed for good (`[inaudible]` in the transcript).
    /// They are tried once more whenever the note is opened.
    pub fn failed_dir(&self) -> PathBuf {
        self.state_dir().join("failed")
    }

    /// The AI notes while a regeneration runs, to put back if it fails.
    pub fn previous_summary_file(&self) -> PathBuf {
        self.state_dir().join("previous-summary.md")
    }

    /// Where the fixer thread works on a copy of the transcript.
    pub fn fixer_worktree(&self) -> PathBuf {
        self.state_dir().join("fixer-worktree")
    }

    pub fn fixer_transcript_file(&self) -> PathBuf {
        self.fixer_worktree().join("transcript.vtt")
    }

    /// How the note's texts look beyond what Markdown can say, such as the widths of columns.
    pub fn layout_dir(&self) -> PathBuf {
        self.state_dir().join("layout")
    }

    pub fn layout_file(&self, text_name: &str) -> PathBuf {
        self.layout_dir().join(format!("{text_name}.json"))
    }

    /// Creates `dir`, a folder somewhere inside this note.
    ///
    /// Fails when the note itself is gone: a job that outlives a rename or a delete
    /// must not bring back an empty note under the old name.
    pub fn create_dir(&self, dir: &Path) -> io::Result<()> {
        fs::metadata(&self.0)?;
        fs::create_dir_all(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_of_a_note_has_its_place() {
        let note = NoteFolder::new("/tmp/Simbi/Standup");
        let places = [
            (note.note_file(), "note.md"),
            (note.audio_file(), "audio.webm"),
            (note.transcript_file(), "transcript.vtt"),
            (note.summary_file(), "summary.md"),
            (note.files_dir(), "files"),
            (note.context_file("deck.pdf"), "context/deck.pdf.md"),
            (note.state_dir(), ".simbi"),
            (note.state_file(), ".simbi/state.json"),
            (note.pending_dir(), ".simbi/pending"),
            (note.failed_dir(), ".simbi/failed"),
            (note.previous_summary_file(), ".simbi/previous-summary.md"),
            (note.fixer_worktree(), ".simbi/fixer-worktree"),
            (note.fixer_transcript_file(), ".simbi/fixer-worktree/transcript.vtt"),
        ];
        for (path, expected) in places {
            assert_eq!(path, Path::new("/tmp/Simbi/Standup").join(expected));
        }
        assert_eq!(note.name(), "Standup");
    }

    #[test]
    fn a_folder_is_created_in_an_existing_note_only() {
        let parent = tempfile::tempdir().unwrap();
        let note = NoteFolder::new(parent.path().join("Standup"));

        let error = note.create_dir(&note.pending_dir()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(!note.path().exists(), "a renamed note must not come back");

        fs::create_dir(note.path()).unwrap();
        note.create_dir(&note.pending_dir()).unwrap();
        assert!(note.pending_dir().is_dir());
    }
}
