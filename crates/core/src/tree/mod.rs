//! The notes folder as the sidebar shows it: the disk itself, there is no index.

mod order;
mod watcher;

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fs::{self, DirEntry, Metadata};
use std::os::macos::fs::MetadataExt as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::{io, iter};

use objc2::rc::Retained;
use objc2_foundation::{NSComparisonResult, NSString};

use crate::{FileName, Instructions, NoteFolder};

pub use order::SidebarOrder;
pub use watcher::{Changes, TreeWatcher, WatchError};

/// Everything below a folder that the sidebar lists, in its order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTree {
    pub nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub path: PathBuf,
    pub name: FileName,
    pub id: FileId,
    pub kind: NodeKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// Only there to organize, with what it holds.
    Folder(Vec<Node>),
    /// A folder with a `note.md`. What else is in it never shows in the tree.
    Note,
    /// A loose file.
    File,
}

/// Which item on disk this is. It stays the same when the item is renamed or moved
/// within its volume, so that an open note can be followed to its new path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId {
    device: u64,
    inode: u64,
}

impl FileId {
    /// `None` when there is nothing at `path`.
    pub fn of(path: &Path) -> Option<Self> {
        fs::symlink_metadata(path).ok().as_ref().map(Self::from)
    }
}

impl From<&Metadata> for FileId {
    fn from(metadata: &Metadata) -> Self {
        Self { device: metadata.dev(), inode: metadata.ino() }
    }
}

impl Node {
    /// What a folder holds. Empty for notes and files.
    pub fn children(&self) -> &[Node] {
        match &self.kind {
            NodeKind::Folder(children) => children,
            NodeKind::Note | NodeKind::File => &[],
        }
    }

    pub fn is_note(&self) -> bool {
        self.kind == NodeKind::Note
    }
}

impl FileTree {
    /// Reads the tree below `root`. Hidden items and Simbi's instruction files are
    /// left out, and a folder that can't be read is empty.
    ///
    /// Notes and folders come before loose files, each in Finder's order, unless
    /// the user arranged the folder by hand ([`SidebarOrder`]).
    pub fn scan(root: &Path) -> Self {
        Self { nodes: scan_folder(root) }
    }

    /// Every node, each folder before what it holds.
    pub fn walk(&self) -> impl Iterator<Item = &Node> {
        let mut ahead: Vec<_> = self.nodes.iter().rev().collect();
        iter::from_fn(move || {
            let node = ahead.pop()?;
            ahead.extend(node.children().iter().rev());
            Some(node)
        })
    }

    pub fn find(&self, path: &Path) -> Option<&Node> {
        self.walk().find(|node| node.path == path)
    }

    pub fn find_by_id(&self, id: FileId) -> Option<&Node> {
        self.walk().find(|node| node.id == id)
    }

    /// Whether there is any note at all. The welcome pane shows until then.
    pub fn contains_note(&self) -> bool {
        self.walk().any(Node::is_note)
    }
}

fn scan_folder(folder: &Path) -> Vec<Node> {
    let Ok(entries) = fs::read_dir(folder) else { return Vec::new() };
    // An item that vanishes while it is being read is left out.
    let nodes = entries.flatten().filter_map(|entry| scan_entry(&entry).ok().flatten());
    let (files, mut listed): (Vec<_>, Vec<_>) = nodes.partition(|node| node.kind == NodeKind::File);
    listed = in_finder_order(listed);
    listed.extend(in_finder_order(files));
    SidebarOrder::of(folder).arrange(&mut listed);
    listed
}

/// `None` for an item the sidebar doesn't list.
fn scan_entry(entry: &DirEntry) -> io::Result<Option<Node>> {
    let raw_name = entry.file_name();
    let metadata = entry.metadata()?;
    if is_hidden(&raw_name, &metadata) || Instructions::ALL.iter().any(|file| raw_name == file.file_name()) {
        return Ok(None);
    }
    let path = entry.path();
    let kind = if !metadata.is_dir() {
        NodeKind::File
    } else if NoteFolder::exists_at(&path) {
        NodeKind::Note
    } else {
        NodeKind::Folder(scan_folder(&path))
    };
    Ok(Some(Node { name: FileName::of(&path), path, id: (&metadata).into(), kind }))
}

/// Hidden by its name, or by the flag Finder uses.
fn is_hidden(name: &OsStr, metadata: &Metadata) -> bool {
    name.as_bytes().starts_with(b".") || metadata.st_flags() & libc::UF_HIDDEN != 0
}

/// Sorts by name as Finder does in the user's language: "Note 2" before "Note 10".
///
/// `localizedStandardCompare` contradicts itself for a few odd names, which the
/// standard sorts may answer with a panic. Inserting one by one can't.
fn in_finder_order(nodes: Vec<Node>) -> Vec<Node> {
    let mut sorted: Vec<(Retained<NSString>, Node)> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let name = NSString::from_str(node.name.as_str());
        let at = sorted.partition_point(|(other, _)| finder_order(other, &name).is_le());
        sorted.insert(at, (name, node));
    }
    sorted.into_iter().map(|(_, node)| node).collect()
}

fn finder_order(a: &NSString, b: &NSString) -> Ordering {
    match a.localizedStandardCompare(b) {
        NSComparisonResult::Ascending => Ordering::Less,
        NSComparisonResult::Descending => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests;
