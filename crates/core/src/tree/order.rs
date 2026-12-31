use std::path::{Path, PathBuf};
use std::{fs, io};

use super::Node;
use crate::{FileName, write_atomically};

/// The order the user gave a folder's items by hand.
///
/// It is stored in the folder itself, as a JSON list of names in a hidden file, so
/// it moves along with the folder. Items it doesn't name follow in the default
/// order, and names without an item are ignored. No file means no manual order.
///
/// Losing an order is no reason to fail what the user was doing, so a file that
/// can't be written is only logged.
#[derive(Debug)]
pub struct SidebarOrder {
    path: PathBuf,
    names: Vec<FileName>,
}

impl SidebarOrder {
    pub(super) const FILE_NAME: &str = ".simbi-order.json";

    pub fn of(folder: &Path) -> Self {
        let path = folder.join(Self::FILE_NAME);
        let names = fs::read(&path).ok().and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default();
        Self { path, names }
    }

    pub fn names(&self) -> &[FileName] {
        &self.names
    }

    /// Replaces the order. An empty one removes the file.
    pub fn set(&mut self, names: Vec<FileName>) {
        self.names = names;
        self.save();
    }

    /// Puts `name` before everything else.
    pub fn pin_first(&mut self, name: FileName) {
        self.names.retain(|other| *other != name);
        self.names.insert(0, name);
        self.save();
    }

    /// Lets a renamed item keep its place, if it had one.
    pub fn rename(&mut self, from: &FileName, to: FileName) {
        if let Some(name) = self.names.iter_mut().find(|name| *name == from) {
            *name = to;
            self.save();
        }
    }

    pub fn remove(&mut self, name: &FileName) {
        if self.names.contains(name) {
            self.names.retain(|other| other != name);
            self.save();
        }
    }

    /// Sorts `nodes`, which are in the default order, by this one.
    pub(super) fn arrange(&self, nodes: &mut [Node]) {
        let place = |node: &Node| self.names.iter().position(|name| *name == node.name).unwrap_or(usize::MAX);
        nodes.sort_by_cached_key(place);
    }

    fn save(&self) {
        let saved = if self.names.is_empty() {
            match fs::remove_file(&self.path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            serde_json::to_vec(&self.names).map_err(io::Error::from).and_then(|json| write_atomically(&self.path, json))
        };
        if let Err(error) = saved {
            tracing::error!(target: "files", "saving the sidebar order {} failed: {error}", self.path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::tree::{FileId, FileTree, NodeKind};

    fn folder_with_order(names: &[&str]) -> (TempDir, SidebarOrder) {
        let folder = tempfile::tempdir().unwrap();
        let mut order = SidebarOrder::of(folder.path());
        order.set(names.iter().map(|name| FileName::new(name)).collect());
        (folder, order)
    }

    fn stored(folder: &TempDir) -> Vec<String> {
        SidebarOrder::of(folder.path()).names().iter().map(ToString::to_string).collect()
    }

    fn arranged(order: &SidebarOrder, names: &[&str]) -> Vec<String> {
        let id = FileId::of(Path::new("/")).unwrap();
        let node = |name: &&str| Node { path: name.into(), name: (*name).into(), id, kind: NodeKind::Note };
        let mut nodes: Vec<_> = names.iter().map(node).collect();
        order.arrange(&mut nodes);
        nodes.iter().map(|node| node.name.to_string()).collect()
    }

    fn scanned(folder: &TempDir) -> Vec<String> {
        FileTree::scan(folder.path()).nodes.iter().map(|node| node.name.to_string()).collect()
    }

    #[test]
    fn an_order_is_stored_as_a_list_and_an_empty_one_not_at_all() {
        let (folder, mut order) = folder_with_order(&["b", "a"]);
        assert_eq!(stored(&folder), ["b", "a"]);
        assert_eq!(fs::read_to_string(folder.path().join(".simbi-order.json")).unwrap(), r#"["b","a"]"#);

        order.set(Vec::new());
        assert!(stored(&folder).is_empty());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn named_items_come_first_and_the_others_keep_their_order() {
        let (_folder, order) = folder_with_order(&[]);
        assert_eq!(arranged(&order, &["a", "b", "c", "d"]), ["a", "b", "c", "d"]);

        let (_folder, order) = folder_with_order(&["c", "gone", "a"]);
        assert_eq!(arranged(&order, &["a", "b", "c", "d"]), ["c", "a", "b", "d"]);
    }

    #[test]
    fn a_name_is_pinned_first_once() {
        let folder = tempfile::tempdir().unwrap();
        SidebarOrder::of(folder.path()).pin_first("new".into());
        assert_eq!(stored(&folder), ["new"]);

        let (folder, mut order) = folder_with_order(&["a", "b"]);
        order.pin_first("new".into());
        assert_eq!(stored(&folder), ["new", "a", "b"]);
        order.pin_first("b".into());
        assert_eq!(stored(&folder), ["b", "new", "a"]);
    }

    #[test]
    fn a_renamed_item_keeps_its_place_and_a_removed_one_loses_it() {
        let (folder, mut order) = folder_with_order(&["c", "a", "b"]);
        order.rename(&"a".into(), "renamed".into());
        assert_eq!(stored(&folder), ["c", "renamed", "b"]);

        order.rename(&"unknown".into(), "other".into());
        assert_eq!(stored(&folder), ["c", "renamed", "b"]);

        order.remove(&"c".into());
        assert_eq!(stored(&folder), ["renamed", "b"]);
    }

    #[test]
    fn a_scan_follows_the_stored_order() {
        let (folder, mut order) = folder_with_order(&[]);
        for name in ["alpha", "beta"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        fs::write(folder.path().join("loose.txt"), "").unwrap();
        assert_eq!(scanned(&folder), ["alpha", "beta", "loose.txt"]);

        order.set(vec!["loose.txt".into(), "beta".into()]);
        assert_eq!(scanned(&folder), ["loose.txt", "beta", "alpha"], "and the order's own file never shows");
    }

    #[test]
    fn an_item_is_found_by_either_encoding_of_its_name() {
        // The Swift app stores what was typed, composed, but the disk has it decomposed.
        let (folder, _) = folder_with_order(&["회의", "alpha"]);
        for name in ["alpha", "\u{1112}\u{116c}\u{110b}\u{1174}"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        assert_eq!(scanned(&folder), ["회의", "alpha"]);
    }
}
