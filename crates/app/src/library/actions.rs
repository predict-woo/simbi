//! What the user can do to items: create, rename, move and trash them, one or many at once.

use std::path::{Path, PathBuf};
use std::slice;

use gpui_kit::{Context, SharedString};
use simbi_core::operations::{self, OperationError};
use simbi_core::tree::Node;
use simbi_core::{FileName, NoteFolder, SidebarOrder};

use super::{Failure, Library, LibraryEvent, Move};
use crate::documents::Documents;
use crate::jobs::Titled;

/// An item that stays as it is, and why.
struct Refusal {
    name: FileName,
    reason: SharedString,
}

impl Library {
    /// Where new items go: into `folder`, or else next to the open item.
    fn folder_for_new_items(&self, folder: Option<&Path>) -> PathBuf {
        folder.or_else(|| self.open_path()?.parent()).unwrap_or(self.home.root()).to_owned()
    }

    /// Creates a note with a default name and opens it. The user is told if that fails.
    pub fn create_note(&mut self, folder: Option<&Path>, cx: &mut Context<Self>) -> Option<NoteFolder> {
        let parent = self.folder_for_new_items(folder);
        let name = operations::available_note_name(&parent);
        match operations::create_note(&parent, &name) {
            Ok(note) => {
                self.rescan(cx);
                self.open(note.path(), cx);
                if let Some(open) = &mut self.open {
                    open.is_new = true;
                }
                Some(note)
            }
            Err(error) => {
                explain(|item| format!("Couldn't create {item}"), &[refused(name.as_str().into(), &error)], cx);
                None
            }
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
                explain(|item| format!("Couldn't create {item}"), &[refused(name.as_str().into(), &error)], cx);
                None
            }
        }
    }

    /// Creates a folder in the place of the first of `items` and moves them all into it. Returns
    /// its path, for the user to rename.
    pub fn gather(&mut self, items: &[PathBuf], cx: &mut Context<Self>) -> Option<PathBuf> {
        let parent = items.first()?.parent()?.to_owned();
        let (free, refusals) = self.sort_out(items, cx);
        if free.is_empty() {
            explain(describe_move, &refusals, cx);
            return None;
        }
        let folder = self.create_folder(Some(&parent), cx)?;
        let place = self.items_in(&parent).iter().position(|node| node.path == items[0]);
        self.move_items(slice::from_ref(&folder), &parent, place, cx);
        self.move_items(items, &folder, None, cx);
        Some(folder)
    }

    /// Renames the item at `path` to what the user entered. Nothing usable leaves it as it is.
    pub fn rename(&mut self, path: &Path, entered: &str, cx: &mut Context<Self>) {
        let old_name = FileName::of(path);
        let Some(name) = operations::entered_name(entered).filter(|name| old_name != name.as_str()) else { return };
        let action = move |path: &Path| rename(path, &name);
        let describe = |item: &str| format!("Couldn't rename {item}");
        self.relocate(&[path.to_owned()], describe, action, cx, |this, renamed, cx| {
            for (from, to) in renamed {
                this.follow(&from, &to, cx);
            }
        });
    }

    pub(super) fn apply_title(&mut self, Titled { note, title }: &Titled, cx: &mut Context<Self>) {
        // A name that the user, or anyone else, has given it meanwhile is better.
        let wants_title = note.exists() && operations::is_default_note_name(FileName::of(note).as_str());
        if let Some(parent) = note.parent().filter(|_| wants_title) {
            self.rename(note, &operations::available_name(parent, title), cx);
        }
    }

    pub fn trash(&mut self, items: &[PathBuf], cx: &mut Context<Self>) {
        let describe = |item: &str| format!("Couldn't move {item} to the Trash");
        self.relocate(items, describe, operations::trash, cx, |_, trashed, _| {
            for (path, ()) in trashed {
                forget_place(&path);
            }
        });
    }

    /// Moves `items` into `folder`, before the item that is `index`th there now, or to the end.
    /// Those that are in it already only change their place.
    pub fn move_items(&mut self, items: &[PathBuf], folder: &Path, index: Option<usize>, cx: &mut Context<Self>) {
        // A folder can't go into itself.
        let items: Vec<_> = items.iter().filter(|item| !folder.starts_with(item)).cloned().collect();
        let names: Vec<_> = self.items_in(folder).iter().map(|node| node.name.clone()).collect();
        let index = index.unwrap_or(names.len());
        let from_elsewhere: Vec<_> = items.iter().filter(|item| item.parent() != Some(folder)).cloned().collect();
        if from_elsewhere.is_empty() {
            let placed = items.iter().map(|item| FileName::of(item)).collect();
            SidebarOrder::of(folder).set(place_at(index, names, placed));
            self.rescan(cx);
            return;
        }
        let action = {
            let folder = folder.to_owned();
            move |item: &Path| {
                let to = folder.join(operations::available_name(&folder, FileName::of(item).as_str()));
                std::fs::rename(item, &to)?;
                Ok(to)
            }
        };
        let folder = folder.to_owned();
        self.relocate(&from_elsewhere, describe_move, action, cx, move |this, moved, cx| {
            let new_path = |item: &PathBuf| match moved.iter().find(|(from, _)| from == item) {
                Some((_, to)) => Some(to.clone()),
                None => (item.parent() == Some(&folder)).then(|| item.clone()),
            };
            let placed = items.iter().filter_map(new_path).map(|path| FileName::of(&path)).collect();
            SidebarOrder::of(&folder).set(place_at(index, names, placed));
            for (from, to) in moved {
                forget_place(&from);
                this.follow(&from, &to, cx);
            }
        });
    }

    fn items_in(&self, folder: &Path) -> &[Node] {
        if folder == self.home.root() {
            return &self.tree.nodes;
        }
        self.tree.find(folder).map_or(&[], Node::children)
    }

    /// Tells the items that can be moved right now from those something is working in.
    fn sort_out(&self, items: &[PathBuf], cx: &Context<Self>) -> (Vec<PathBuf>, Vec<Refusal>) {
        let jobs = self.jobs.read(cx);
        let (mut free, mut refusals) = (Vec::new(), Vec::new());
        for item in items {
            match jobs.reason_to_stay(item, cx) {
                Some(reason) => refusals.push(Refusal { name: FileName::of(item), reason: reason.into() }),
                None => free.push(item.clone()),
            }
        }
        (free, refusals)
    }

    /// Renames, moves or trashes `items` with `action`, and then does the rest with `finish`,
    /// which gets those it worked for. What stays as it is gets explained, all in one go: the
    /// title is what `describe` makes of its name.
    fn relocate<R: 'static>(
        &mut self,
        items: &[PathBuf],
        describe: fn(&str) -> String,
        action: impl Fn(&Path) -> Result<R, OperationError> + 'static,
        cx: &mut Context<Self>,
        finish: impl FnOnce(&mut Self, Vec<(PathBuf, R)>, &mut Context<Self>) + 'static,
    ) {
        let (free, mut refusals) = self.sort_out(items, cx);
        if free.is_empty() {
            explain(describe, &refusals, cx);
            return;
        }
        Documents::save_all(cx);
        let retired: Vec<_> = self.jobs.update(cx, |jobs, cx| free.iter().map(|path| jobs.retire(path, cx)).collect());
        self.moves += 1;
        cx.spawn(async move |this, cx| {
            // Whatever still writes into the folders would fail, or write to the wrong place.
            for retired in retired {
                retired.await;
            }
            // Quitting now leaves everything as it was.
            _ = this.update(cx, |this, cx| {
                let mut done = Vec::new();
                for path in free {
                    match action(&path) {
                        Ok(result) => done.push((path, result)),
                        Err(error) => {
                            refusals.push(refused(FileName::of(&path), &error));
                            // The open note asks for new jobs.
                            this.follow(&path, &path, cx);
                        }
                    }
                }
                finish(this, done, cx);
                this.rescan(cx);
                explain(describe, &refusals, cx);
                this.moves -= 1;
                cx.notify();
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
}

/// Renames an item, which keeps its place in the sidebar.
pub(super) fn rename(path: &Path, name: &str) -> Result<PathBuf, OperationError> {
    let renamed = operations::rename(path, name)?;
    if let Some(folder) = path.parent() {
        SidebarOrder::of(folder).rename(&FileName::of(path), name.into());
    }
    Ok(renamed)
}

/// An item isn't at `path` any more.
fn forget_place(path: &Path) {
    if let Some(folder) = path.parent() {
        SidebarOrder::of(folder).remove(&FileName::of(path));
    }
}

/// Puts `placed` before the `index`th of `names`, wherever they were before.
fn place_at(index: usize, names: Vec<FileName>, placed: Vec<FileName>) -> Vec<FileName> {
    let (before, after) = names.split_at(index.min(names.len()));
    let rest = |names: &[FileName]| names.iter().filter(|name| !placed.contains(name)).cloned().collect::<Vec<_>>();
    let (before, after) = (rest(before), rest(after));
    [before, placed, after].concat()
}

fn describe_move(item: &str) -> String {
    format!("Couldn't move {item}")
}

fn refused(name: FileName, error: &OperationError) -> Refusal {
    tracing::error!("“{name}” stays as it is: {error}");
    let reason = match error {
        OperationError::AlreadyExists(_) => "There is already an item with that name.".into(),
        _ => error.to_string().into(),
    };
    Refusal { name, reason }
}

/// Tells the user about everything that couldn't be done.
fn explain(describe: impl Fn(&str) -> String, refusals: &[Refusal], cx: &mut Context<Library>) {
    /// More would not fit into a dialog.
    const NAMED: usize = 5;
    let failure = match refusals {
        [] => return,
        [Refusal { name, reason }] => {
            Failure { title: describe(&format!("“{name}”")).into(), reason: reason.clone() }
        }
        several => {
            let mut lines: Vec<_> =
                several.iter().take(NAMED).map(|Refusal { name, reason }| format!("“{name}”: {reason}")).collect();
            if several.len() > NAMED {
                lines.push(format!("And {} more.", several.len() - NAMED));
            }
            Failure { title: describe(&format!("{} items", several.len())).into(), reason: lines.join("\n").into() }
        }
    };
    cx.emit(LibraryEvent::Failed(failure));
}
