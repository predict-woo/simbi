use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

/// How long changes are collected into one call after the first.
const PAUSE: Duration = Duration::from_millis(300);

/// Reports changes anywhere below a folder, whoever makes them: Finder, git, a
/// Codex thread or Simbi itself. It watches until it is dropped.
#[derive(Debug)]
pub struct TreeWatcher {
    _events: RecommendedWatcher,
}

#[derive(Debug, thiserror::Error)]
#[error("watching a folder failed: {0}")]
pub struct WatchError(#[from] notify::Error);

impl TreeWatcher {
    /// Calls `on_change` on a thread of its own: at once for a first change, and
    /// then at most every 300 ms however many follow. The last change is never
    /// left out. One more call may still come while the watcher is being dropped.
    pub fn new(folder: &Path, on_change: impl FnMut() + Send + 'static) -> Result<Self, WatchError> {
        Self::with_pause(folder, PAUSE, on_change)
    }

    fn with_pause(
        folder: &Path,
        pause: Duration,
        on_change: impl FnMut() + Send + 'static,
    ) -> Result<Self, WatchError> {
        let (changed, changes) = mpsc::sync_channel(1);
        let mut events = notify::recommended_watcher(move |_| _ = changed.try_send(()))?;
        events.watch(folder, RecursiveMode::Recursive)?;
        // Ends when the watcher is dropped, and `changed` with it.
        thread::Builder::new()
            .name("tree-watcher".into())
            .spawn(move || report(&changes, pause, on_change))
            .map_err(notify::Error::io)?;
        Ok(Self { _events: events })
    }
}

/// Calls `on_change` for `changes` until their sender is gone. The channel holds one
/// change, which stands for any number that arrive during a call or the pause.
fn report(changes: &Receiver<()>, pause: Duration, mut on_change: impl FnMut()) {
    while changes.recv().is_ok() {
        on_change();
        thread::sleep(pause);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::RecvTimeoutError;
    use std::{fs, iter};

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(10);

    fn watch(folder: &Path) -> (TreeWatcher, Receiver<()>) {
        let (sender, calls) = mpsc::channel();
        let watcher = TreeWatcher::with_pause(folder, Duration::from_millis(1), move || _ = sender.send(())).unwrap();
        (watcher, calls)
    }

    #[test]
    fn a_new_file_further_down_is_reported() {
        let folder = tempfile::tempdir().unwrap();
        let inner = folder.path().join("Work/Standup");
        fs::create_dir_all(&inner).unwrap();
        let (_watcher, calls) = watch(folder.path());
        fs::write(inner.join("note.md"), "").unwrap();
        assert_eq!(calls.recv_timeout(PATIENCE), Ok(()));
    }

    #[test]
    fn a_dropped_watcher_lets_go_of_its_callback() {
        let folder = tempfile::tempdir().unwrap();
        let (watcher, calls) = watch(folder.path());
        drop(watcher);
        let end = iter::repeat_with(|| calls.recv_timeout(PATIENCE)).find_map(Result::err);
        assert_eq!(end, Some(RecvTimeoutError::Disconnected));
    }

    #[test]
    fn changes_during_a_call_lead_to_exactly_one_more() {
        let (changed, changes) = mpsc::sync_channel(1);
        changed.try_send(()).unwrap();
        let mut sender = Some(changed);
        let mut calls = 0;
        report(&changes, Duration::ZERO, || {
            calls += 1;
            if let Some(changed) = sender.take() {
                (0..10).for_each(|_| _ = changed.try_send(()));
            }
        });
        assert_eq!(calls, 2);
    }

    #[test]
    fn a_folder_that_is_not_there_cannot_be_watched() {
        let folder = tempfile::tempdir().unwrap();
        assert!(TreeWatcher::new(&folder.path().join("Gone"), || ()).is_err());
    }
}
