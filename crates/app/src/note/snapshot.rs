//! Everything a note shows at first, read in one go in the background.

use simbi_core::NoteFolder;

use crate::documents::{FileText, read_text};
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
            my_notes: read_text(&note.note_file()),
            ai_notes: read_text(&note.summary_file()),
            transcript: TranscriptFile::read(&note),
            note,
        }
    }
}
