//! Everything a note shows at first, read in one go in the background.

use std::path::Path;

use simbi_core::NoteFolder;

use crate::documents::{FileText, read_file};
use crate::transcript::TranscriptFile;

pub struct NoteSnapshot {
    pub note: NoteFolder,
    pub my_notes: FileText,
    pub ai_notes: FileText,
    pub transcript: TranscriptFile,
}

impl NoteSnapshot {
    pub fn read(note: NoteFolder) -> Self {
        Self {
            my_notes: read(&note.note_file()),
            ai_notes: read(&note.summary_file()),
            transcript: TranscriptFile::read(&note),
            note,
        }
    }
}

fn read(path: &Path) -> FileText {
    read_file(path).unwrap_or_else(|error| {
        tracing::error!("reading {} failed: {error}", path.display());
        FileText::Unreadable
    })
}
