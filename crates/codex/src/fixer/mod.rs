mod review;
#[cfg(test)]
mod tests;

use simbi_core::{ModelChoice, NoteFolder};
use tokio::sync::{mpsc, oneshot, watch};

use crate::app_server::AppServer;
use review::Review;

/// A note's transcript fixer: a Codex thread that corrects what transcription
/// misheard and gives speakers their names, in new cues as they arrive.
///
/// It edits a copy, so that the transcript keeps a single writer. After each pass that
/// writer gets a [`FixerPass`] to merge.
///
/// Fixing is polish. No failure here ever reaches the recording: without Codex the
/// transcript stays as it was transcribed.
#[derive(Debug)]
pub struct TranscriptFixer {
    server: AppServer,
    note: NoteFolder,
    model: ModelChoice,
    instructions: String,
    status: watch::Sender<FixerStatus>,
}

/// Tells a running fixer how the recording goes on. Clones talk to the same fixer.
///
/// When all are gone, the fixer still reviews the cues it knows of, and then ends.
#[derive(Clone, Debug)]
pub struct FixerHandle {
    progress: watch::Sender<Progress>,
    status: watch::Receiver<FixerStatus>,
}

/// What a pass made of the transcript. Diff `after` against `before` and apply the
/// changed cues to the live transcript, which may have grown since.
///
/// **Drop it when that is done.** The next pass starts from the live transcript, so it
/// waits until then.
#[derive(Debug)]
pub struct FixerPass {
    /// The transcript as the fixer got it.
    pub before: String,
    /// The fixer's copy after it worked on it. Never equal to `before`, and not
    /// necessarily valid.
    pub after: String,
    _merged: oneshot::Sender<()>,
}

/// What the fixer is up to, for showing it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixerStatus {
    /// It has no Codex thread: it is starting, or Codex isn't available.
    #[default]
    Off,
    /// It has a thread and waits for new cues.
    Waiting,
    /// A pass is running.
    Working,
    /// The recording is over and nothing is left to do: every cue is reviewed, or
    /// can't be. A cue that was still being transcribed can put it back to work.
    Done,
}

/// How far the recording is.
#[derive(Clone, Copy, Debug, Default)]
struct Progress {
    newest_cue: u32,
    stage: Stage,
}

/// In the order they follow each other. There is no way back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    #[default]
    Recording,
    Finishing,
    Cancelled,
}

impl TranscriptFixer {
    /// `instructions` is what a new thread is told first. A note's saved thread is
    /// only reused if it was started with the same text.
    pub fn new(server: AppServer, note: NoteFolder, model: ModelChoice, instructions: String) -> Self {
        Self { server, note, model, instructions, status: watch::Sender::default() }
    }

    pub fn status(&self) -> watch::Receiver<FixerStatus> {
        self.status.subscribe()
    }

    /// Opens the note's Codex thread and starts working, in the background. Merge
    /// every pass that comes out of the channel.
    pub fn start(self) -> (FixerHandle, mpsc::Receiver<FixerPass>) {
        let (progress, watched) = watch::channel(Progress::default());
        let handle = FixerHandle { progress, status: self.status.subscribe() };
        let (passes, received) = mpsc::channel(1);
        tokio::spawn(Review::new(self, watched, passes).run());
        (handle, received)
    }
}

impl FixerHandle {
    pub fn status(&self) -> watch::Receiver<FixerStatus> {
        self.status.clone()
    }

    /// Cue `index` is in `transcript.vtt`. All new cues are reviewed together as soon
    /// as the running pass is over.
    pub fn cue_written(&self, index: u32) {
        self.progress.send_modify(|progress| progress.newest_cue = progress.newest_cue.max(index));
    }

    /// The recording is over. The fixer reviews what is left, and from then on its status
    /// is [`FixerStatus::Done`] whenever it has nothing to do, whether or not Codex
    /// managed the last pass. Cues that are still being transcribed can follow.
    pub fn finish(&self) {
        self.advance(Stage::Finishing);
    }

    /// Stops at once and for good, without merging. Returns when nothing works in the
    /// note's folder any more, so that it can be moved.
    pub async fn cancel(&self) {
        self.advance(Stage::Cancelled);
        let mut status = self.status.clone();
        // Fails once the task has ended, and its side of the channel with it.
        while status.changed().await.is_ok() {}
    }

    fn advance(&self, stage: Stage) {
        self.progress.send_modify(|progress| progress.stage = progress.stage.max(stage));
    }
}
