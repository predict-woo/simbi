use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::FileName;

/// How long changes are collected into one report after the first.
const PAUSE: Duration = Duration::from_millis(300);

/// More changed paths than this are reported as [`Changes::Everything`]. A `git
/// checkout` can touch thousands of files, and by then looking at everything is cheaper.
const MOST_PATHS: usize = 1000;

/// Reports changes anywhere below a folder, whoever makes them: Finder, git, a
/// Codex thread or Simbi itself. It watches until it is dropped.
#[derive(Debug)]
pub struct TreeWatcher {
    _events: RecommendedWatcher,
}

#[derive(Debug, thiserror::Error)]
#[error("watching a folder failed: {0}")]
pub struct WatchError(#[from] notify::Error);

/// What changed below a watched folder since the last report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changes {
    /// Items that were created, written, renamed or removed.
    Paths(Vec<PathBuf>),
    /// Too much to list, or the system lost track.
    Everything,
}

impl TreeWatcher {
    /// Calls `on_change` on a thread of its own: at once for a first change, and
    /// then at most every 300 ms however many follow. The last change is never
    /// left out. One more call may still come while the watcher is being dropped.
    pub fn new(folder: &Path, on_change: impl FnMut(Changes) + Send + 'static) -> Result<Self, WatchError> {
        Self::with_pause(folder, PAUSE, on_change)
    }

    fn with_pause(
        folder: &Path,
        pause: Duration,
        on_change: impl FnMut(Changes) + Send + 'static,
    ) -> Result<Self, WatchError> {
        let (changed, changes) = mpsc::channel();
        // Sending fails only while the watcher is being dropped.
        let mut events = notify::recommended_watcher(move |event| _ = changed.send(event))?;
        events.watch(folder, RecursiveMode::Recursive)?;
        // Ends when the watcher is dropped, and `changed` with it.
        thread::Builder::new()
            .name("tree-watcher".into())
            .spawn(move || report(&changes, pause, on_change))
            .map_err(notify::Error::io)?;
        Ok(Self { _events: events })
    }
}

impl Changes {
    /// Whether `path`, or anything in it, may be different now. A change to a folder
    /// around it counts as well: the folder may have been moved or replaced.
    pub fn affect(&self, path: &Path) -> bool {
        match self {
            Self::Everything => true,
            Self::Paths(changed) => changed.iter().any(|changed| overlap(changed, path)),
        }
    }

    fn add(&mut self, event: notify::Result<Event>) {
        match (&mut *self, event) {
            (Self::Paths(paths), Ok(event)) if !event.need_rescan() && paths.len() < MOST_PATHS => {
                for path in event.paths {
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
            }
            _ => *self = Self::Everything,
        }
    }
}

/// Whether one path is the other, or leads to it. Names compare as the disk does:
/// see [`FileName`].
fn overlap(a: &Path, b: &Path) -> bool {
    a.components()
        .zip(b.components())
        .all(|(a, b)| a == b || FileName::new(&a.as_os_str().to_string_lossy()) == *b.as_os_str().to_string_lossy())
}

/// Calls `on_change` for `events` until their sender is gone. What arrives during a call
/// or the pause goes into the next one.
fn report(events: &Receiver<notify::Result<Event>>, pause: Duration, mut on_change: impl FnMut(Changes)) {
    while let Ok(first) = events.recv() {
        let mut changes = Changes::Paths(Vec::new());
        changes.add(first);
        events.try_iter().for_each(|event| changes.add(event));
        on_change(changes);
        thread::sleep(pause);
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::sync::mpsc::RecvTimeoutError;
    use std::{fs, iter};

    use notify::EventKind;
    use notify::event::Flag;

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(10);

    fn watch(folder: &Path) -> (TreeWatcher, Receiver<Changes>) {
        let (sender, calls) = mpsc::channel();
        let watcher =
            TreeWatcher::with_pause(folder, Duration::from_millis(1), move |changes| _ = sender.send(changes)).unwrap();
        (watcher, calls)
    }

    fn change(path: &str) -> notify::Result<Event> {
        Ok(Event::new(EventKind::Any).add_path(path.into()))
    }

    /// Waits until a report mentions `path` itself.
    fn wait_for(path: &Path, calls: &Receiver<Changes>) {
        while !matches!(calls.recv_timeout(PATIENCE).unwrap(), Changes::Paths(paths) if paths.iter().any(|p| p == path))
        {
        }
    }

    #[test]
    fn a_new_file_further_down_is_reported_with_its_path() {
        let folder = tempfile::tempdir().unwrap();
        let inner = folder.path().join("Work/Standup");
        fs::create_dir_all(&inner).unwrap();
        let (_watcher, calls) = watch(folder.path());
        fs::write(inner.join("note.md"), "").unwrap();
        wait_for(&inner.join("note.md"), &calls);
    }

    #[test]
    fn a_folder_behind_a_link_is_reported_the_way_it_was_given() {
        let folder = tempfile::tempdir().unwrap();
        let (real, link) = (folder.path().join("Real"), folder.path().join("Link"));
        fs::create_dir(&real).unwrap();
        symlink(&real, &link).unwrap();
        let (_watcher, calls) = watch(&link);
        fs::write(real.join("note.md"), "").unwrap();
        wait_for(&link.join("note.md"), &calls);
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
    fn changes_during_a_call_come_together_in_the_next() {
        let (sender, events) = mpsc::channel();
        sender.send(change("/Notes/a")).unwrap();
        let mut sender = Some(sender);
        let mut reports = Vec::new();
        report(&events, Duration::ZERO, |changes| {
            reports.push(changes);
            if let Some(sender) = sender.take() {
                for path in ["/Notes/b", "/Notes/c", "/Notes/b"] {
                    sender.send(change(path)).unwrap();
                }
            }
        });
        let paths = |paths: &[&str]| Changes::Paths(paths.iter().map(PathBuf::from).collect());
        assert_eq!(reports, [paths(&["/Notes/a"]), paths(&["/Notes/b", "/Notes/c"])]);
    }

    #[test]
    fn everything_may_have_changed_when_the_system_lost_track_or_too_much_did() {
        let mut lost = Changes::Paths(Vec::new());
        lost.add(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
        assert_eq!(lost, Changes::Everything);

        let mut many = Changes::Paths(Vec::new());
        (0..=MOST_PATHS).for_each(|index| many.add(change(&format!("/Notes/{index}"))));
        assert_eq!(many, Changes::Everything);
    }

    #[test]
    fn a_change_affects_what_is_in_it_and_what_it_is_in() {
        let changes = Changes::Paths(vec!["/Notes/회의/note.md".into()]);
        let decomposed = "/Notes/\u{1112}\u{116c}\u{110b}\u{1174}";
        for affected in ["/Notes", "/Notes/회의", decomposed, "/Notes/회의/note.md", "/Notes/회의/note.md/x"] {
            assert!(changes.affect(Path::new(affected)), "{affected}");
        }
        for other in ["/Notes/Standup", "/Notes/회의/summary.md", "/Notes/회의 2"] {
            assert!(!changes.affect(Path::new(other)), "{other}");
        }
    }

    #[test]
    fn a_folder_that_is_not_there_cannot_be_watched() {
        let folder = tempfile::tempdir().unwrap();
        assert!(TreeWatcher::new(&folder.path().join("Gone"), |_| ()).is_err());
    }
}
