//! The notes folder: what is in it, which item is open, and everything that creates, renames
//! or moves items.
//!
//! The disk is the only truth. [`Library`] rereads it whenever [`Disk`] reports a change, no
//! matter who made it.

mod dragging;
mod following;
mod rows;
mod sidebar;

use std::mem;
use std::path::{Path, PathBuf};

use gpui_kit::{Context, Entity, EventEmitter, SharedString, Subscription, Task};
use simbi_core::operations::{self, OperationError};
use simbi_core::tree::{FileId, Node};
use simbi_core::{Changes, FileName, FileTree, Home, SidebarOrder};

use crate::disk::Disk;
use crate::documents::Documents;
use crate::jobs::{Jobs, Titled};

pub use sidebar::{Sidebar, init};

/// The notes folder and the item that is open.
pub struct Library {
    home: Home,
    jobs: Entity<Jobs>,
    tree: FileTree,
    open: Option<OpenItem>,
    /// The folder can't be used, because its drive is gone for example.
    is_unavailable: bool,
    scan: Option<Task<()>>,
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

    /// Ends everything that works in the notes, because the app is quitting. Once the future is
    /// ready, all sound is on disk and the open item has the name the user was typing.
    pub fn finish(&mut self, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        let retired = self.jobs.update(cx, |jobs, cx| jobs.retire(self.home.root(), cx));
        let typed = self.open.as_mut().and_then(|open| Some((open.path.clone(), open.typed_name.take()?)));
        async move {
            retired.await;
            if let Some((path, typed)) = typed
                && let Some(name) = operations::entered_name(&typed)
                && let Err(error) = rename(&path, &name)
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

/// What the user can do to items.
impl Library {
    /// Where new items go: into `folder`, or else next to the open item.
    fn folder_for_new_items(&self, folder: Option<&Path>) -> PathBuf {
        folder.or_else(|| self.open_path()?.parent()).unwrap_or(self.home.root()).to_owned()
    }

    /// Creates a note with a default name and opens it.
    pub fn create_note(&mut self, folder: Option<&Path>, cx: &mut Context<Self>) {
        let parent = self.folder_for_new_items(folder);
        let name = operations::available_note_name(&parent);
        match operations::create_note(&parent, &name) {
            Ok(note) => {
                self.rescan(cx);
                self.open(note.path(), cx);
                if let Some(open) = &mut self.open {
                    open.is_new = true;
                }
            }
            Err(error) => self.report(format!("Couldn't create “{name}”"), &error, cx),
        }
    }

    /// Creates a folder with a default name and returns its path, for the user to rename.
    pub fn create_folder(&mut self, folder: Option<&Path>, cx: &mut Context<Self>) -> Option<PathBuf> {
        let parent = self.folder_for_new_items(folder);
        let name = operations::available_name(&parent, "New Folder");
        match operations::create_folder(&parent, &name) {
            Ok(path) => {
                self.rescan(cx);
                Some(path)
            }
            Err(error) => {
                self.report(format!("Couldn't create “{name}”"), &error, cx);
                None
            }
        }
    }

    /// Renames the item at `path` to what the user entered. Nothing usable leaves it as it is.
    pub fn rename(&mut self, path: &Path, entered: &str, cx: &mut Context<Self>) {
        let old_name = FileName::of(path);
        let Some(name) = operations::entered_name(entered).filter(|name| old_name != name.as_str()) else { return };
        let title = format!("Couldn't rename “{old_name}”");
        let from = path.to_owned();
        let action = move |path: &Path| rename(path, &name);
        self.relocate(path, title, action, cx, move |this, renamed, cx| this.follow(&from, &renamed, cx));
    }

    fn apply_title(&mut self, Titled { note, title }: &Titled, cx: &mut Context<Self>) {
        // A name that the user, or anyone else, has given it meanwhile is better.
        let wants_title = note.exists() && operations::is_default_note_name(FileName::of(note).as_str());
        if let Some(parent) = note.parent().filter(|_| wants_title) {
            self.rename(note, &operations::available_name(parent, title), cx);
        }
    }

    pub fn trash(&mut self, path: &Path, cx: &mut Context<Self>) {
        let name = FileName::of(path);
        let title = format!("Couldn't move “{name}” to the Trash");
        let folder = path.parent().map(Path::to_owned);
        self.relocate(path, title, operations::trash, cx, move |_, (), _| {
            if let Some(folder) = folder {
                SidebarOrder::of(&folder).remove(&name);
            }
        });
    }

    /// Moves an item into `folder`, before the item that is `index`th there now, or to the end.
    /// Within its own folder that only changes the order.
    pub fn move_item(&mut self, source: &Path, folder: &Path, index: Option<usize>, cx: &mut Context<Self>) {
        if folder.starts_with(source) {
            return;
        }
        let siblings = if folder == self.home.root() {
            &*self.tree.nodes
        } else {
            self.tree.find(folder).map_or(&[][..], Node::children)
        };
        let mut names: Vec<FileName> = siblings.iter().map(|node| node.name.clone()).collect();
        let mut index = index.unwrap_or(names.len()).min(names.len());
        let name = FileName::of(source);
        let mut order = SidebarOrder::of(folder);

        if source.parent() == Some(folder) {
            if let Some(old) = names.iter().position(|other| *other == name) {
                names.remove(old);
                index -= usize::from(old < index);
            }
            names.insert(index, name);
            order.set(names);
            self.rescan(cx);
            return;
        }
        let new_name = operations::available_name(folder, name.as_str());
        let (from, to) = (source.to_owned(), folder.join(&new_name));
        let action = {
            let to = to.clone();
            move |source: &Path| std::fs::rename(source, to).map_err(OperationError::from)
        };
        self.relocate(source, format!("Couldn't move “{name}”"), action, cx, move |this, (), cx| {
            if let Some(old_folder) = from.parent() {
                SidebarOrder::of(old_folder).remove(&name);
            }
            names.insert(index, new_name.as_str().into());
            order.set(names);
            this.follow(&from, &to, cx);
        });
    }

    /// Renames, moves or trashes `path` with `action`, unless something is working in it, and
    /// then does the rest with `finish`.
    fn relocate<R: 'static>(
        &mut self,
        path: &Path,
        title: String,
        action: impl FnOnce(&Path) -> Result<R, OperationError> + 'static,
        cx: &mut Context<Self>,
        finish: impl FnOnce(&mut Self, R, &mut Context<Self>) + 'static,
    ) {
        if let Some(reason) = self.jobs.read(cx).reason_to_stay(path, cx) {
            cx.emit(LibraryEvent::Failed(Failure { title: title.into(), reason: reason.into() }));
            return;
        }
        Documents::save_all(cx);
        let retired = self.jobs.update(cx, |jobs, cx| jobs.retire(path, cx));
        let path = path.to_owned();
        cx.spawn(async move |this, cx| {
            // Whatever still writes into the folder would fail, or write to the wrong place.
            retired.await;
            // Quitting now leaves everything as it was.
            _ = this.update(cx, |this, cx| {
                match action(&path) {
                    Ok(result) => finish(this, result, cx),
                    Err(error) => {
                        this.report(title, &error, cx);
                        // The open note asks for new jobs.
                        this.follow(&path, &path, cx);
                    }
                }
                this.rescan(cx);
            });
        })
        .detach();
    }

    /// Keeps the open item open, and tells everyone that an item went from `from` to `to`.
    fn follow(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let moved = Move { from: from.to_owned(), to: to.to_owned() };
        if let Some(open) = &mut self.open
            && let Some(path) = moved.apply(&open.path)
        {
            open.path = path;
        }
        cx.emit(LibraryEvent::Moved(moved));
    }

    fn report(&mut self, title: String, error: &OperationError, cx: &mut Context<Self>) {
        tracing::error!("{title}: {error}");
        let reason = match error {
            OperationError::AlreadyExists(_) => "There is already an item with that name.".into(),
            _ => error.to_string().into(),
        };
        cx.emit(LibraryEvent::Failed(Failure { title: title.into(), reason }));
    }
}

/// Renames an item, which keeps its place in the sidebar.
fn rename(path: &Path, name: &str) -> Result<PathBuf, OperationError> {
    let renamed = operations::rename(path, name)?;
    if let Some(folder) = path.parent() {
        SidebarOrder::of(folder).rename(&FileName::of(path), name.into());
    }
    Ok(renamed)
}

#[cfg(test)]
mod tests;
