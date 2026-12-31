//! What changes on disk, told to whoever shows it.

use std::path::Path;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Task};
use simbi_core::{Changes, TreeWatcher};
use tokio::sync::mpsc;

/// Watches the whole notes folder and emits [`Changes`] for it.
///
/// There is one for the app. Each view asks whether a change [affects](Changes::affect) its
/// files, so ten open files cost no more watching than one.
#[derive(Default)]
pub struct Disk {
    watching: Option<Watching>,
}

struct Watching {
    _watcher: TreeWatcher,
    _reports: Task<()>,
}

impl EventEmitter<Changes> for Disk {}

impl Disk {
    /// Watches `folder` from now on, instead of anything before.
    pub fn watch(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let (sender, mut changes) = mpsc::unbounded_channel();
        let watcher = match TreeWatcher::new(folder, move |change| _ = sender.send(change)) {
            Ok(watcher) => watcher,
            Err(error) => {
                tracing::error!("changes made outside Simbi will not show: {error}");
                self.watching = None;
                return;
            }
        };
        let reports = cx.spawn(async move |disk, cx| {
            while let Some(change) = changes.recv().await {
                if disk.update(cx, |_, cx| cx.emit(change)).is_err() {
                    return;
                }
            }
        });
        self.watching = Some(Watching { _watcher: watcher, _reports: reports });
        // Whatever was read before may be old by now.
        cx.emit(Changes::Everything);
    }
}

/// Runs `read` in the background and hands the result to `apply`. Dropping the task drops
/// the result.
pub fn read<T: 'static, R: Send + 'static>(
    entity: &Entity<T>,
    read: impl FnOnce() -> R + Send + 'static,
    apply: impl FnOnce(&mut T, R, &mut Context<T>) + 'static,
    cx: &mut App,
) -> Task<()> {
    let entity = entity.downgrade();
    let reading = cx.background_spawn(async move { read() });
    cx.spawn(async move |cx| {
        let result = reading.await;
        // The entity may be gone by now, and nobody misses the result then.
        _ = entity.update(cx, |entity, cx| apply(entity, result, cx));
    })
}
