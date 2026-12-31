use std::future::pending;
use std::time::Duration;
use std::{fs, io};

use simbi_core::instructions::fingerprint;
use simbi_core::note::FixerThread;
use simbi_core::{FileError, NoteFolder, NoteState, transcript, write_atomically};
use tokio::select;
use tokio::sync::{mpsc, oneshot, watch};

use super::{FixerPass, FixerStatus, Progress, Stage, TranscriptFixer};
use crate::app_server::AppServerError;
use crate::jobs::JobError;
use crate::thread::{Access, Turn};

/// Goes up whenever threads that were started by an older version can't go on: when the
/// folder they work in, what is merged, or what they are told about new cues changes.
/// The user's own changes to the instructions are noticed by their fingerprint.
pub const CONTRACT_VERSION: u32 = 2;

/// A pass that hangs must not hold up the ones after it.
const PASS_LIMIT: Duration = Duration::from_secs(900);

/// The task behind a [`super::FixerHandle`].
#[derive(Debug)]
pub struct Review {
    fixer: TranscriptFixer,
    progress: watch::Receiver<Progress>,
    passes: mpsc::Sender<FixerPass>,
    /// The turn that is running or being started.
    turn: Option<Turn>,
}

#[derive(Debug, thiserror::Error)]
enum FixerError {
    #[error(transparent)]
    Job(#[from] JobError),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    File(#[from] FileError),
}

impl From<AppServerError> for FixerError {
    fn from(error: AppServerError) -> Self {
        Self::Job(error.into())
    }
}

/// A thread that is ready for cues.
struct Thread {
    id: String,
    /// The transcript that was copied for a new thread, which is reading its
    /// instructions and may already start fixing.
    reading: Option<String>,
}

impl Review {
    pub fn new(fixer: TranscriptFixer, progress: watch::Receiver<Progress>, passes: mpsc::Sender<FixerPass>) -> Self {
        Self { fixer, progress, passes, turn: None }
    }

    pub async fn run(mut self) {
        let progress = self.progress.clone();
        select! {
            biased;
            () = cancelled(progress) => {
                if let Some(turn) = self.turn.take() {
                    turn.interrupt().await;
                }
                self.show(FixerStatus::Off);
            }
            () = self.work() => {}
        }
    }

    async fn work(&mut self) {
        match self.open_thread().await {
            Ok(thread) => self.review_cues(thread).await,
            Err(error) => {
                tracing::warn!("the transcript fixer can't start: {error}");
                if self.progress.wait_for(|progress| progress.stage == Stage::Finishing).await.is_ok() {
                    self.show(FixerStatus::Done);
                }
            }
        }
    }

    // MARK: Thread

    /// Resumes the note's thread, or starts one when there is none, its instructions
    /// are outdated, or Codex no longer has it.
    async fn open_thread(&mut self) -> Result<Thread, FixerError> {
        let note = self.fixer.note.clone();
        note.create_dir(&note.fixer_worktree())?;
        let instructions_hash = Some(fingerprint(&self.fixer.instructions));
        let saved = NoteState::current(&note).fixer.filter(|saved| {
            saved.instructions_version == CONTRACT_VERSION && saved.instructions_hash == instructions_hash
        });
        if let Some(FixerThread { id, .. }) = saved {
            match self.fixer.server.resume_thread(&id).await {
                Ok(()) => return Ok(Thread { id, reading: None }),
                Err(error) => {
                    tracing::warn!("resuming the transcript fixer failed, starting a new one: {error}");
                }
            }
        }

        let name = format!("[simbi] fixer: {}", note.name());
        let access = Access::Write(&note.fixer_worktree());
        let id = self.fixer.server.start_thread(&note.fixer_worktree(), access, &name).await?;
        // Without its instructions the thread is of no use, so it is saved after them.
        let instructions = self.fixer.instructions.clone();
        let before = self.start_pass(&id, &instructions).await?;
        let thread = FixerThread { id: id.clone(), instructions_version: CONTRACT_VERSION, instructions_hash };
        if let Err(error) = NoteState::update(&note, |state| state.fixer = Some(thread)) {
            tracing::warn!("the next recording will need a new fixer thread: {error}");
        }
        Ok(Thread { id, reading: Some(before) })
    }

    // MARK: Passes

    /// Reviews cues for as long as anyone can report new ones.
    async fn review_cues(&mut self, thread: Thread) {
        if let Some(before) = thread.reading
            && let Err(error) = self.end_pass(before).await
        {
            tracing::warn!("the transcript fixer's first turn failed: {error}");
        }
        // The last cue that is reviewed, and the last one that a pass included.
        let (mut reviewed, mut tried) = (0, 0);
        let mut finishing = false;
        loop {
            // A failed pass is not repeated right away: whatever stopped it, such as a
            // usage limit, would stop it again. Its cues join the next one, and there is
            // one more try at the end of the recording.
            let is_due =
                |progress: &Progress| progress.newest_cue > tried || (progress.stage == Stage::Finishing && !finishing);
            if !is_due(&self.progress.borrow()) {
                self.show(if finishing { FixerStatus::Done } else { FixerStatus::Waiting });
            }
            let Ok(progress) = self.progress.wait_for(is_due).await.map(|progress| *progress) else { return };
            finishing = progress.stage == Stage::Finishing;
            if progress.newest_cue == reviewed {
                continue;
            }
            tried = progress.newest_cue;
            match self.review(&thread.id, reviewed + 1, tried).await {
                Ok(()) => reviewed = tried,
                Err(error) => {
                    tracing::warn!("the pass over cues {}..{tried} failed: {error}", reviewed + 1);
                }
            }
        }
    }

    async fn review(&mut self, thread: &str, first: u32, last: u32) -> Result<(), FixerError> {
        let prompt = if first == last {
            format!("Cue {last} is new: review and fix.")
        } else {
            format!("Cues {first}..{last} are new: review and fix.")
        };
        let before = match self.start_pass(thread, &prompt).await {
            // As after a restart of the server.
            Err(FixerError::Job(JobError::Server(error))) if !error.is_undecided() => {
                tracing::info!("the transcript fixer's thread has to be loaded again: {error}");
                self.fixer.server.resume_thread(thread).await?;
                self.start_pass(thread, &prompt).await?
            }
            started => started?,
        };
        self.end_pass(before).await
    }

    /// Gives the fixer a fresh copy of the transcript and starts a turn. Returns the
    /// copy's text.
    async fn start_pass(&mut self, thread: &str, prompt: &str) -> Result<String, FixerError> {
        let before = copy_transcript(&self.fixer.note)?;
        self.show(FixerStatus::Working);
        // Kept here while it starts: a cancelled fixer has to stop it even then.
        let turn = self.turn.insert(Turn::new(&self.fixer.server, thread));
        // The note itself is read-only to the agent.
        let worktree = self.fixer.note.fixer_worktree();
        if let Err(error) = turn.start(prompt, Access::Write(&worktree), &self.fixer.model).await {
            self.turn = None;
            return Err(error.into());
        }
        Ok(before)
    }

    /// Waits for the turn and has its edits merged, also those of a turn that failed on
    /// the way.
    async fn end_pass(&mut self, before: String) -> Result<(), FixerError> {
        let result = match &mut self.turn {
            Some(turn) => turn.end(PASS_LIMIT).await,
            None => Ok(None),
        };
        self.turn = None;
        self.merge(before).await;
        result?;
        Ok(())
    }

    /// Returns once the live transcript has the edits, because the next copy must
    /// include them.
    async fn merge(&self, before: String) {
        let after = match fs::read_to_string(self.fixer.note.fixer_transcript_file()) {
            Ok(after) => after,
            Err(error) => {
                tracing::warn!("the transcript fixer's copy can't be read: {error}");
                return;
            }
        };
        if after == before {
            return;
        }
        let (merged, done) = oneshot::channel();
        if self.passes.send(FixerPass { before, after, _merged: merged }).await.is_ok() {
            // It is dropped rather than sent on.
            _ = done.await;
        }
    }

    fn show(&self, status: FixerStatus) {
        self.fixer.status.send_if_modified(|shown| std::mem::replace(shown, status) != status);
    }
}

fn copy_transcript(note: &NoteFolder) -> io::Result<String> {
    // There is no file before the first cue.
    let text = fs::read_to_string(note.transcript_file()).unwrap_or_else(|_| transcript::header(note.name().as_str()));
    note.create_dir(&note.fixer_worktree())?;
    write_atomically(&note.fixer_transcript_file(), &text)?;
    Ok(text)
}

async fn cancelled(mut progress: watch::Receiver<Progress>) {
    if progress.wait_for(|progress| progress.stage == Stage::Cancelled).await.is_err() {
        // Nobody is left who could.
        pending().await
    }
}
