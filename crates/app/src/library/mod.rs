//! The notes folder: what is in it, which item is open, and everything that creates, renames
//! or moves items.
//!
//! The disk is the only truth. [`Library`] rereads it whenever [`Disk`] reports a change, no
//! matter who made it.

mod actions;
mod drag_preview;
mod dragging;
mod following;
mod rows;
mod selection;
mod sidebar;

use std::mem;
use std::path::{Path, PathBuf};

use gpui_kit::{Context, Entity, EventEmitter, SharedString, Subscription, Task};
use simbi_core::operations;
use simbi_core::tree::{FileId, Node};
use simbi_core::{Changes, FileTree, Home};

use crate::disk::Disk;
use crate::jobs::{Jobs, Titled};

pub use sidebar::{KEY_CONTEXT as SIDEBAR, Sidebar, init};

/// The notes folder and the item that is open.
pub struct Library {
    home: Home,
    jobs: Entity<Jobs>,
    tree: FileTree,
    open: Option<OpenItem>,
    /// The folder can't be used, because its drive is gone for example.
    is_unavailable: bool,
    scan: Option<Task<()>>,
    /// How many times items are being renamed, moved or trashed right now.
    moves: usize,
    /// The disk changed while a scan was running.
    is_stale: bool,
    _subscriptions: [Subscription; 2],
}

struct OpenItem {
    path: PathBuf,
    /// Finds the item again when someone else moves it.
    id: Option<FileId>,
    /// It was just created, and nobody has been asked for its name yet.
    is_new: bool,
    /// The name the user is typing for it. It counts once they turn to something else.
    typed_name: Option<SharedString>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryEvent {
    /// Another item is open now, or none.
    Opened,
    /// An item is at another path now, with everything in it.
    Moved(Move),
    /// Something the user asked for could not be done.
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    from: PathBuf,
    to: PathBuf,
}

impl Move {
    /// Where the item that was at `path` is now, if it was moved.
    pub fn apply(&self, path: &Path) -> Option<PathBuf> {
        let rest = path.strip_prefix(&self.from).ok()?;
        // Joining an empty rest would leave a slash at the end.
        Some(if rest.as_os_str().is_empty() { self.to.clone() } else { self.to.join(rest) })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub title: SharedString,
    pub reason: SharedString,
}

impl EventEmitter<LibraryEvent> for Library {}

impl Library {
    pub fn new(home: Home, disk: &Entity<Disk>, jobs: Entity<Jobs>, cx: &mut Context<Self>) -> Self {
        let subscriptions = [
            cx.subscribe(disk, |this, _, _: &Changes, cx| this.scan_in_background(cx)),
            cx.subscribe(&jobs, |this, _, titled: &Titled, cx| this.apply_title(titled, cx)),
        ];
        Self {
            home,
            jobs,
            tree: FileTree::default(),
            open: None,
            is_unavailable: false,
            scan: None,
            moves: 0,
            is_stale: false,
            _subscriptions: subscriptions,
        }
    }

    /// Sets the notes folder up and reads it. Can be called again when it was unavailable.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let ready = self.home.bootstrap();
        if let Err(error) = &ready {
            tracing::error!("the notes folder can't be used: {error}");
        }
        self.is_unavailable = ready.is_err();
        self.rescan(cx);
        cx.notify();
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    pub fn tree(&self) -> &FileTree {
        &self.tree
    }

    pub fn is_unavailable(&self) -> bool {
        self.is_unavailable
    }

    /// The path of the open item.
    pub fn open_path(&self) -> Option<&Path> {
        self.open.as_ref().map(|open| open.path.as_path())
    }

    pub fn open_node(&self) -> Option<&Node> {
        self.open_path().and_then(|path| self.tree.find(path))
    }

    /// Opens a note or a loose file.
    pub fn open(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.open_path() != Some(path) {
            self.apply_typed_name(cx);
            let id = FileId::of(path);
            self.open = Some(OpenItem { path: path.to_owned(), id, is_new: false, typed_name: None });
            cx.emit(LibraryEvent::Opened);
            cx.notify();
        }
    }

    /// Whether to ask the user for the name of the open note, because it was just created. Asks
    /// for it once.
    pub fn wants_name(&mut self) -> bool {
        self.open.as_mut().is_some_and(|open| mem::take(&mut open.is_new))
    }

    /// Remembers what the user is typing as the name of the open item at `path`, until they
    /// enter it or give it up.
    pub fn set_typed_name(&mut self, path: &Path, name: Option<SharedString>) {
        if let Some(open) = self.open.as_mut().filter(|open| open.path == path) {
            open.typed_name = name;
        }
    }

    /// Renames the open item to what the user was typing, because they turned to something else
    /// instead of entering it.
    pub fn apply_typed_name(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &mut self.open
            && let Some(name) = open.typed_name.take()
        {
            let path = open.path.clone();
            self.rename(&path, &name, cx);
        }
    }

    /// Whether an item is about to get another name or place.
    pub fn is_moving(&self) -> bool {
        self.moves > 0
    }

    /// Ends everything that works in the notes, because the app is quitting. Once the future is
    /// ready, all sound is on disk and the open item has the name the user was typing.
    pub fn finish(&mut self, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        let retired = self.jobs.update(cx, |jobs, cx| jobs.retire(self.home.root(), cx));
        let typed = self.open.as_mut().and_then(|open| Some((open.path.clone(), open.typed_name.take()?)));
        async move {
            retired.await;
            if let Some((path, typed)) = typed
                && let Some(name) = operations::entered_name(&typed)
                && let Err(error) = actions::rename(&path, &name)
            {
                tracing::error!("the name typed last is lost: {error}");
            }
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.emit(LibraryEvent::Opened);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
