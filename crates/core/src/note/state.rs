use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::{FileError, FileName, NoteFolder, WallClock, json};

/// A note's bookkeeping, `.simbi/state.json`.
///
/// Four writers share the file: the recording pipeline, the converter
/// (`conversions`), the import pipeline (`imports`, `active_import`) and the
/// transcript fixer (`fixer`). Each changes its own part through
/// [`NoteState::update`], or [`RecordingState::save`] for a recording, which keep
/// the parts of the others as they are on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NoteState {
    #[serde(flatten)]
    pub recording: RecordingState,
    /// The note's transcript fixer, reused across sessions and app launches.
    #[serde(flatten)]
    pub fixer: Option<FixerThread>,
    /// Attached files and how turning them into Markdown went.
    pub conversions: BTreeMap<FileName, Conversion>,
    /// Imported recordings and how that went.
    pub imports: BTreeMap<FileName, MediaImport>,
    /// The import that is running. Found when none is, it means the app died.
    pub active_import: Option<ActiveImport>,
}

/// Where a note's next cue and session start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RecordingState {
    /// Cues are numbered from 1, across sessions.
    pub next_cue_index: u32,
    /// Finished sessions.
    pub session_count: u32,
    /// Length of `audio.webm` in 16 kHz samples, over all finished sessions.
    pub total_samples: u64,
    pub last_session_end: Option<WallClock>,
    /// The session being recorded. Found when none is, it means the app died.
    pub active_session: Option<ActiveSession>,
}

impl Default for RecordingState {
    fn default() -> Self {
        Self { next_cue_index: 1, session_count: 0, total_samples: 0, last_session_end: None, active_session: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveSession {
    /// Sessions are numbered from 1.
    #[serde(rename = "n")]
    pub number: u32,
    /// Where the session starts in the note's audio.
    pub base_samples: u64,
    #[serde(rename = "wallStart")]
    pub started: WallClock,
}

/// A saved Codex thread, and the instructions it was started with. One that was
/// started with others is replaced, not resumed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixerThread {
    #[serde(rename = "fixerThreadId")]
    pub id: String,
    #[serde(rename = "fixerInstructionsVersion", default)]
    pub instructions_version: u32,
    /// The [`fingerprint`](crate::instructions::fingerprint) of the exact text,
    /// which the user can edit.
    #[serde(rename = "fixerInstructionsHash")]
    pub instructions_hash: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversion {
    pub status: ConversionStatus,
    /// The Codex thread that did it, archived once it ends.
    pub thread_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConversionStatus {
    Converting,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaImport {
    pub status: ImportStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportStatus {
    Analyzing,
    Transcribing,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredImport", into = "StoredImport")]
pub struct ActiveImport {
    pub file_name: FileName,
    /// The number of the session it becomes.
    pub session: u32,
    /// Length of the note's audio before the import, in samples.
    pub base_samples: u64,
    pub phase: ImportPhase,
}

/// How far an import got decides what happens to it after a crash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPhase {
    /// Writing `audio.webm` and cutting cues. Rolled back.
    Preparing {
        /// Whether the import may have written to `audio.webm`. Until then the
        /// file's bytes are someone else's, such as those of a session that
        /// crashed, and a rollback must not cut them off.
        audio_touched: bool,
    },
    /// Everything is on disk and the cues are being uploaded. Resumed.
    Transcribing,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredImport {
    file_name: FileName,
    n: u32,
    base_samples: u64,
    phase: u8,
    #[serde(default)]
    audio_touched: bool,
}

impl TryFrom<StoredImport> for ActiveImport {
    type Error = String;

    fn try_from(stored: StoredImport) -> Result<Self, String> {
        let phase = match stored.phase {
            1 => ImportPhase::Preparing { audio_touched: stored.audio_touched },
            2 => ImportPhase::Transcribing,
            other => return Err(format!("unknown import phase {other}")),
        };
        Ok(Self { file_name: stored.file_name, session: stored.n, base_samples: stored.base_samples, phase })
    }
}

impl From<ActiveImport> for StoredImport {
    fn from(import: ActiveImport) -> Self {
        let (phase, audio_touched) = match import.phase {
            ImportPhase::Preparing { audio_touched } => (1, audio_touched),
            ImportPhase::Transcribing => (2, true),
        };
        Self { file_name: import.file_name, n: import.session, base_samples: import.base_samples, phase, audio_touched }
    }
}

/// Held from reading a state file until the changed one is written.
static UPDATING: Mutex<()> = Mutex::new(());

impl NoteState {
    /// The stored state; a fresh one when the note has none.
    pub fn load(note: &NoteFolder) -> Result<Self, FileError> {
        Ok(json::read(&note.state_file())?.unwrap_or_default())
    }

    /// Like [`NoteState::load`], but an unreadable file counts as no state too.
    pub fn current(note: &NoteFolder) -> Self {
        Self::load(note).unwrap_or_else(|error| {
            tracing::warn!(target: "files", "starting over with an unreadable note state: {error}");
            Self::default()
        })
    }

    /// Changes the stored state and returns what `change` returns.
    pub fn update<R>(note: &NoteFolder, change: impl FnOnce(&mut Self) -> R) -> Result<R, FileError> {
        let _updating = UPDATING.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = Self::current(note);
        let result = change(&mut state);
        note.create_dir(&note.state_dir()).map_err(|error| FileError::io(note.path(), error))?;
        json::write(&note.state_file(), &state)?;
        Ok(result)
    }
}

impl RecordingState {
    /// Stores the recording part of the note's state. The pipeline keeps its own
    /// copy for a whole session, while others go on changing their parts.
    pub fn save(&self, note: &NoteFolder) -> Result<(), FileError> {
        NoteState::update(note, |state| state.recording = self.clone())
    }
}

#[cfg(test)]
mod tests;
