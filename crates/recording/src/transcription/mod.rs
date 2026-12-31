//! From a cue's audio to its line in the transcript.

mod edits;
mod fixer;
mod outbox;
mod recovery;
pub(crate) mod segment;
mod task;
pub(crate) mod timeline;
mod uploads;

use std::sync::Arc;

use simbi_codex::{TranscriptFixer, TranscriptionClient, TranscriptionError};
use simbi_core::transcript::Entry;
use simbi_core::transcript::speaker::RenameError;
use simbi_core::{FileName, NoteFolder};
use tokio::sync::{mpsc, oneshot, watch};

use segment::Segment;
use timeline::Timeline;

/// What a cue says whose transcription failed for good.
pub const INAUDIBLE: &str = "[inaudible]";

/// Turns audio into text.
pub trait Transcriber: Send + Sync + 'static {
    /// The text of one WebM/Opus file. A single attempt: trying again is up to
    /// [`Transcription`].
    fn transcribe(&self, webm: Vec<u8>) -> impl Future<Output = Result<String, TranscriptionError>> + Send;
}

impl Transcriber for TranscriptionClient {
    async fn transcribe(&self, webm: Vec<u8>) -> Result<String, TranscriptionError> {
        TranscriptionClient::transcribe(self, webm).await
    }
}

/// Everything that writes a note's `transcript.vtt`, and the uploads behind it.
///
/// **Keep one for each open note**, for as long as it has something to do: it is the
/// file's only writer. Clones talk to the same one. What isn't transcribed yet is on
/// disk, so quitting at any moment loses nothing; the next [`Transcription::open`]
/// goes on with it.
#[derive(Clone, Debug)]
pub struct Transcription {
    commands: mpsc::UnboundedSender<Command>,
    status: watch::Receiver<TranscriptionStatus>,
}

/// Where a note's transcription stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptionStatus {
    /// Why nothing moves. The audio is safe, and it goes on by itself.
    pub hold: Option<Hold>,
    /// Cues that wait for their upload.
    pub waiting: usize,
    /// Cues that are being uploaded.
    pub uploading: usize,
    /// Everything recorded and imported so far is in the transcript.
    pub complete: bool,
    /// The file whose cues are among them.
    pub importing: Option<FileName>,
    /// This file was being imported when the app quit, too early to go on. The user
    /// has to import it again.
    pub interrupted_import: Option<FileName>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// There is no ChatGPT sign-in, or ChatGPT doesn't accept it.
    SignedOut,
    /// ChatGPT can't be reached.
    Offline,
    /// ChatGPT asks to wait or answers with errors.
    ServerBusy,
    /// The note's files can't be written, for example because the disk is full.
    CannotSave,
}

/// Why nothing can be added to a note right now. The text is for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Busy {
    #[error("This note is being recorded already.")]
    Recording,
    #[error("A file is being imported into this note. Wait for it to finish first.")]
    Import,
    #[error("An earlier recording can't be saved. Check that your disk has free space.")]
    CannotSave,
    /// The note was moved or deleted.
    #[error("This note is not there any more.")]
    Retired,
}

/// The note was moved or deleted while something waited for it. The text is for the
/// user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("This note is not there any more.")]
pub struct Retired;

/// What happened to a cue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CueEvent {
    /// Its text is known, or it was given up on.
    Transcribed { cue: u32, text: String },
    /// It is in the transcript.
    Written { cue: u32 },
}

/// The next thing in a transcript.
#[derive(Clone, Debug)]
pub(crate) enum Item {
    Entry(Entry),
    /// A cue whose audio is in the pending folder.
    Segment(Segment),
}

pub(crate) enum Command {
    /// Answers right away.
    Record(oneshot::Sender<Result<Timeline, Busy>>),
    /// Answers once no recording and no other import is in the way.
    Import(oneshot::Sender<Timeline>),
    Release,
    Add(Vec<Item>),
    /// What was added last is this file, which counts as imported when it is written.
    Imported(FileName),
    Follow(mpsc::UnboundedSender<CueEvent>),
    Fix {
        fixer: TranscriptFixer,
        written: Option<u32>,
    },
    Rename {
        from: String,
        to: String,
        done: oneshot::Sender<Result<(), RenameError>>,
    },
    RetryFailed,
    WhenComplete(oneshot::Sender<()>),
    Retire(oneshot::Sender<()>),
}

impl Transcription {
    /// Opens a note and goes on with whatever an earlier run left: it closes a session
    /// that was interrupted, uploads waiting cues, and gives cues that ended up
    /// [`INAUDIBLE`] another try. Has to be called on a tokio runtime.
    pub fn open(note: NoteFolder, transcriber: Arc<impl Transcriber>) -> Self {
        let (commands, received) = mpsc::unbounded_channel();
        let (status_sender, status) = watch::channel(TranscriptionStatus::default());
        tokio::spawn(task::Task::new(note, transcriber, commands.downgrade(), received, status_sender).run());
        Self { commands, status }
    }

    pub fn status(&self) -> watch::Receiver<TranscriptionStatus> {
        self.status.clone()
    }

    /// Returns once everything added so far is in the transcript. Offline or signed
    /// out that can take as long as it likes.
    pub async fn complete(&self) -> Result<(), Retired> {
        self.ask(Command::WhenComplete).await
    }

    /// Renames a speaker throughout the transcript.
    pub async fn rename_speaker(&self, from: &str, to: &str) -> Result<(), RenameError> {
        let (from, to) = (from.to_owned(), to.to_owned());
        let renamed = self.ask(|done| Command::Rename { from, to, done }).await;
        renamed.unwrap_or_else(|retired| Err(RenameError::Io(std::io::Error::other(retired))))
    }

    /// Tries cues that say [`INAUDIBLE`] again, as opening the note does. Cues that
    /// ChatGPT turned down once more are left alone from then on.
    pub fn retry_failed(&self) {
        self.send(Command::RetryFailed);
    }

    /// Lets `fixer` correct what is transcribed, until everything is and no recording
    /// is going on. It starts with cue `written`, if there is one already, and
    /// replaces the fixer before it. A fixer that is behind never holds anything up.
    pub(crate) fn fix_with(&self, fixer: TranscriptFixer, written: Option<u32>) {
        self.send(Command::Fix { fixer, written });
    }

    /// Leaves the note's folder alone, so that it can be renamed, moved or deleted. A
    /// recording and an import end first. Returns when nothing touches the folder any
    /// more. Open the note again at its new place.
    ///
    /// All of that also happens if nobody waits for it.
    pub fn retire(&self) -> impl Future<Output = ()> + use<> {
        let (done, retired) = oneshot::channel();
        self.send(Command::Retire(done));
        async move {
            // An error means that it is retired already.
            _ = retired.await;
        }
    }

    /// Every event of every cue, until the work that is going on is over and written.
    pub(crate) fn follow(&self) -> mpsc::UnboundedReceiver<CueEvent> {
        let (follower, events) = mpsc::unbounded_channel();
        self.send(Command::Follow(follower));
        events
    }

    pub(crate) async fn claim_for_recording(&self) -> Result<Timeline, Busy> {
        self.ask(Command::Record).await.unwrap_or(Err(Busy::Retired))
    }

    pub(crate) async fn claim_for_import(&self) -> Result<Timeline, Retired> {
        self.ask(Command::Import).await
    }

    async fn ask<T>(&self, command: impl FnOnce(oneshot::Sender<T>) -> Command) -> Result<T, Retired> {
        let (answer, answered) = oneshot::channel();
        self.send(command(answer));
        answered.await.map_err(|_| Retired)
    }

    fn send(&self, command: Command) {
        // Fails when the note is retired. Whoever waits for an answer notices.
        _ = self.commands.send(command);
    }
}
