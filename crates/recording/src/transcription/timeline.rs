//! Adding to the end of a note.

use std::ops::Range;

use simbi_audio::webm;
use simbi_core::note::{ActiveImport, ActiveSession, ImportPhase, ImportStatus, MediaImport, RecordingState};
use simbi_core::transcript::{Entry, SessionMark};
use simbi_core::{FileError, FileName, NoteFolder, NoteState, WallClock};
use tokio::sync::{mpsc, watch};

use super::segment::{Segment, Segments};
use super::{Command, Item};
use crate::grid::samples_time;

/// The right to add audio and cues to a note. There is one at a time, so a recording
/// and an import can never mix up a note's timeline.
///
/// Dropping it gives the right back. Whatever its owner didn't finish is then treated
/// like after a crash: a session is closed, an import is undone.
#[derive(Debug)]
pub(crate) struct Timeline {
    pub note: NoteFolder,
    /// As stored, except while something is being added. Nobody else changes it.
    pub state: RecordingState,
    pub(super) commands: mpsc::UnboundedSender<Command>,
    pub(super) retired: watch::Receiver<bool>,
}

/// A cue's audio couldn't be saved. The text is for the user.
#[derive(Debug, thiserror::Error)]
pub enum StageError {
    #[error(transparent)]
    Audio(#[from] webm::Error),
    #[error("The recording can't be saved. Check that your disk has free space.")]
    File(#[from] FileError),
    #[error("The recording can't be saved. Check that your disk has free space.")]
    Folder(#[from] std::io::Error),
}

impl Timeline {
    /// Changes to `true` when the note's folder must not be touched any more.
    pub fn retired(&self) -> watch::Receiver<bool> {
        self.retired.clone()
    }

    /// Notes that a session has begun, so that a crash can't lose it. This has to
    /// happen before any of its audio is written.
    pub fn begin_session(&mut self) -> Result<(), FileError> {
        let session = ActiveSession {
            number: self.state.session_count + 1,
            base_samples: self.state.total_samples,
            started: WallClock::now(),
        };
        let begun = RecordingState { active_session: Some(session.clone()), ..self.state.clone() };
        begun.save(&self.note)?;
        self.state = begun;
        let mark =
            SessionMark { session: session.number, at: session.started, offset: samples_time(session.base_samples) };
        self.add([Item::Entry(Entry::SessionStart(mark))]);
        Ok(())
    }

    /// Ends the session after `samples`.
    pub fn end_session(&mut self, samples: u64) -> Result<(), FileError> {
        let session = self.state.active_session.clone().expect("a session that ends has begun");
        let ended = RecordingState {
            session_count: session.number,
            total_samples: session.base_samples + samples,
            last_session_end: Some(WallClock::now()),
            active_session: None,
            ..self.state.clone()
        };
        ended.save(&self.note)?;
        self.state = ended;
        self.add([Item::Entry(self.last_session_end())]);
        Ok(())
    }

    /// Notes that a file is being imported, so that a crash can't leave half of it.
    pub fn begin_import(&mut self, file: &FileName) -> Result<(), FileError> {
        let import = ActiveImport {
            file_name: file.clone(),
            session: self.state.session_count + 1,
            base_samples: self.state.total_samples,
            phase: ImportPhase::Preparing { audio_touched: false },
        };
        NoteState::update(&self.note, |state| {
            state.imports.insert(file.clone(), MediaImport { status: ImportStatus::Analyzing });
            state.active_import = Some(import);
        })
    }

    /// Has to happen before the import writes to the note's audio.
    pub fn import_writes_audio(&mut self) -> Result<(), FileError> {
        NoteState::update(&self.note, |state| {
            if let Some(import) = &mut state.active_import {
                import.phase = ImportPhase::Preparing { audio_touched: true };
            }
        })
    }

    /// Makes the audio and the staged cues of an import part of the note, all at once.
    pub fn complete_import(&mut self, samples: u64, cues: u32) -> Result<(), FileError> {
        let imported = RecordingState {
            next_cue_index: self.state.next_cue_index + cues,
            session_count: self.state.session_count + 1,
            total_samples: self.state.total_samples + samples,
            last_session_end: Some(WallClock::now()),
            active_session: None,
        };
        NoteState::update(&self.note, |state| {
            state.recording = imported.clone();
            if let Some(import) = &mut state.active_import {
                import.phase = ImportPhase::Transcribing;
                state.imports.insert(import.file_name.clone(), MediaImport { status: ImportStatus::Transcribing });
            }
        })?;
        self.state = imported;
        Ok(())
    }

    /// Queues what a completed import adds to the transcript.
    pub fn add_import(&self, base_samples: u64, items: Vec<Item>, file: FileName) {
        let Some(at) = self.state.last_session_end else { return };
        let start = SessionMark { session: self.state.session_count, at, offset: samples_time(base_samples) };
        let [start, end] = [Entry::SessionStart(start), self.last_session_end()].map(Item::Entry);
        self.add([start].into_iter().chain(items).chain([end]));
        self.send(Command::Imported(file));
    }

    /// Notes that a file couldn't be imported, before anything was written.
    pub fn import_failed(&self, file: &FileName) {
        let failed = NoteState::update(&self.note, |state| {
            state.imports.insert(file.clone(), MediaImport { status: ImportStatus::Failed });
        });
        if let Err(error) = failed {
            tracing::error!("saving that an import failed failed: {error}");
        }
    }

    pub fn last_session_end(&self) -> Entry {
        Entry::SessionEnd(SessionMark {
            session: self.state.session_count,
            at: self.state.last_session_end.unwrap_or_else(WallClock::now),
            offset: samples_time(self.state.total_samples),
        })
    }

    /// Saves the audio of the next cue, which lies at `samples` in the note's audio,
    /// and queues it for transcription.
    pub fn add_cue(&mut self, samples: Range<u64>, speaker: usize, audio: &[f32]) -> Result<u32, StageError> {
        let segment = self.stage(self.state.next_cue_index, samples, speaker, audio)?;
        let cue = segment.cue;
        self.state.next_cue_index += 1;
        if let Err(error) = self.state.save(&self.note) {
            // Not a reason to stop: recovery sees which numbers are used.
            tracing::error!("saving the number of the next cue failed: {error}");
        }
        self.add([Item::Segment(segment)]);
        Ok(cue)
    }

    /// Saves the audio of a cue without queueing it.
    pub fn stage(&self, cue: u32, samples: Range<u64>, speaker: usize, audio: &[f32]) -> Result<Segment, StageError> {
        let pending = Segments::pending(&self.note);
        self.note.create_dir(pending.folder())?;
        webm::write_clip(&pending.audio(cue), audio)?;
        let (start, end) = (samples_time(samples.start), samples_time(samples.end));
        let segment = Segment { cue, start, end, speaker, continuation: false };
        pending.describe(&segment)?;
        Ok(segment)
    }

    pub fn add(&self, items: impl IntoIterator<Item = Item>) {
        self.send(Command::Add(items.into_iter().collect()));
    }

    pub fn send(&self, command: Command) {
        // Nobody listens once the note is retired. Everything is on disk.
        _ = self.commands.send(command);
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        self.send(Command::Release);
    }
}
