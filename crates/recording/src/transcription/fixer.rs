//! The one fixer that works on a note's transcript.

use simbi_codex::{FixerHandle, FixerPass, TranscriptFixer};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

#[derive(Default)]
pub(super) struct Fixer {
    /// One that waits until the one before it has stopped.
    starting: JoinSet<Running>,
    running: Option<Running>,
    /// The newest cue it should know about.
    newest_cue: Option<u32>,
}

struct Running {
    handle: FixerHandle,
    passes: mpsc::Receiver<FixerPass>,
}

impl Fixer {
    /// Starts `fixer`, once the one before it has stopped: two of them would work on
    /// the same copy.
    pub fn replace(&mut self, fixer: TranscriptFixer, written: Option<u32>) {
        let mut before = std::mem::replace(self, Self { newest_cue: written, ..Self::default() });
        self.starting.spawn(async move {
            before.cancel().await;
            let (handle, passes) = fixer.start();
            Running { handle, passes }
        });
    }

    pub fn cue_written(&mut self, cue: u32) {
        self.newest_cue = self.newest_cue.max(Some(cue));
        if let Some(fixer) = &self.running {
            fixer.handle.cue_written(cue);
        }
    }

    /// No more cues are coming.
    pub fn finish(&self) {
        if let Some(fixer) = &self.running {
            fixer.handle.finish();
        }
    }

    /// The next pass to merge, or `None` when the fixer has started or stopped. Waits
    /// while there is none, and can be dropped at any time.
    pub async fn next_pass(&mut self) -> Option<FixerPass> {
        let pass = async {
            match &mut self.running {
                Some(fixer) => fixer.passes.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            pass = pass => {
                if pass.is_none() {
                    self.running = None;
                }
                pass
            }
            Some(started) = self.starting.join_next() => {
                self.running = started.ok();
                if let (Some(fixer), Some(cue)) = (&self.running, self.newest_cue) {
                    fixer.handle.cue_written(cue);
                }
                None
            }
        }
    }

    /// Returns when it doesn't touch the note's folder any more.
    pub async fn cancel(&mut self) {
        while let Some(started) = self.starting.join_next().await {
            if let Ok(fixer) = started {
                fixer.handle.cancel().await;
            }
        }
        if let Some(fixer) = self.running.take() {
            fixer.handle.cancel().await;
        }
    }
}
