//! One note: its folder, its bookkeeping, and the names a note can have.

mod folder;
mod state;

pub use folder::NoteFolder;
pub use state::{
    ActiveImport, ActiveSession, Conversion, ConversionStatus, FixerThread, ImportPhase, ImportStatus, MediaImport,
    NoteState, RecordingState,
};
