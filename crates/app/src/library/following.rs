//! Keeping up with what changes in the notes folder, no matter who changes it.

use std::collections::HashMap;
use std::mem;
use std::path::PathBuf;

use gpui_kit::Context;
use simbi_core::{FileName, FileTree, NoteFolder};

use super::{Failure, Library, LibraryEvent, Move};
use crate::disk;
use crate::jobs::Unfinished;

impl Library {
    /// The disk changes several times a second during a recording, so the tree is read off the
    /// main thread, and once more after a change that came in the middle.
    pub(super) fn scan_in_background(&mut self, cx: &mut Context<Self>) {
        if self.scan.is_some() {
            self.is_stale = true;
            return;
        }
        let root = self.home.root().to_owned();
        let scan = disk::read(
            &cx.entity(),
            move || FileTree::scan(&root),
            |this, tree, cx| {
                this.scan = None;
                this.adopt(tree, cx);
                if mem::take(&mut this.is_stale) {
                    this.scan_in_background(cx);
                }
            },
            cx,
        );
        self.scan = Some(scan);
    }

    /// Reads the tree at once, after Simbi itself changed it.
    pub(super) fn rescan(&mut self, cx: &mut Context<Self>) {
        self.scan = None;
        self.is_stale = false;
        self.adopt(FileTree::scan(self.home.root()), cx);
    }

    fn adopt(&mut self, tree: FileTree, cx: &mut Context<Self>) {
        if self.tree != tree {
            self.tree = tree;
            cx.notify();
        }
        // A file that is replaced on every save gets a new identity each time.
        if let Some(open) = &mut self.open
            && let Some(node) = self.tree.find(&open.path)
        {
            open.id = Some(node.id);
        }
        // Someone may also move a note that is being recorded while another one is open.
        let open = self.open.iter().map(|open| (open.path.clone(), open.id));
        let places = self.jobs.read(cx).places().map(|(path, id)| (path.to_owned(), id));
        for (path, id) in places.chain(open).collect::<HashMap<_, _>>() {
            if self.tree.find(&path).is_some() {
                continue;
            }
            if let Some(node) = id.and_then(|id| self.tree.find_by_id(id)) {
                let to = node.path.clone();
                self.moved_by_others(path, to, cx);
            } else if !path.exists() {
                // Missing from the tree alone is not enough: a scan can miss an item while files
                // around it are being replaced, and a recording must not end for that.
                self.deleted_by_others(path, cx);
            }
        }
    }

    /// Nobody asked whether anything was working in there, so it has to start over at `to`.
    fn moved_by_others(&mut self, from: PathBuf, to: PathBuf, cx: &mut Context<Self>) {
        if let Some(open) = self.open.as_mut().filter(|open| open.path == from) {
            open.path = to.clone();
        }
        let unfinished = self.jobs.read(cx).unfinished(&from, cx);
        let retired = self.jobs.update(cx, |jobs, cx| jobs.retire(&from, cx));
        cx.spawn(async move |this, cx| {
            // An open file is written to wherever it goes.
            retired.await;
            // Quitting ends the rest too.
            _ = this.update(cx, |this, cx| {
                cx.emit(LibraryEvent::Moved(Move { from, to: to.clone() }));
                if let Some(unfinished) = unfinished {
                    let jobs = this.jobs.update(cx, |jobs, cx| jobs.of(&NoteFolder::new(to), cx));
                    jobs.update(cx, |jobs, cx| jobs.resume(unfinished, cx));
                }
            });
        })
        .detach();
    }

    fn deleted_by_others(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.jobs.read(cx).unfinished(&path, cx) == Some(Unfinished::Recording) {
            let title = format!("The recording of “{}” has ended", FileName::of(&path)).into();
            let reason = "The note isn't in your notes folder any more.".into();
            cx.emit(LibraryEvent::Failed(Failure { title, reason }));
        }
        // It ends whether or not anyone waits for it.
        drop(self.jobs.update(cx, |jobs, cx| jobs.retire(&path, cx)));
        if self.open_path() == Some(&path) {
            self.close(cx);
        }
    }
}
