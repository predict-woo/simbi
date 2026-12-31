//! The notes tree as the lines of a list.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::SharedString;
use simbi_core::FileTree;
use simbi_core::tree::{FileId, Node, NodeKind};

/// One visible item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub id: FileId,
    pub name: SharedString,
    pub kind: RowKind,
    pub depth: usize,
    /// The folder it is in, and its place among everything there.
    pub parent: Rc<Path>,
    pub index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Folder { is_unfolded: bool },
    Note,
    File,
}

/// Lists what is visible of `tree`, which was read from `root`, with only the folders in
/// `unfolded` showing what they hold.
pub fn rows(tree: &FileTree, root: &Path, unfolded: &HashSet<FileId>) -> Vec<Row> {
    let mut rows = Vec::new();
    push_rows(&tree.nodes, &Rc::from(root), 0, unfolded, &mut rows);
    rows
}

fn push_rows(nodes: &[Node], parent: &Rc<Path>, depth: usize, unfolded: &HashSet<FileId>, rows: &mut Vec<Row>) {
    for (index, node) in nodes.iter().enumerate() {
        let is_unfolded = unfolded.contains(&node.id);
        rows.push(Row {
            path: node.path.clone(),
            id: node.id,
            name: node.name.as_str().to_owned().into(),
            kind: match node.kind {
                NodeKind::Folder(_) => RowKind::Folder { is_unfolded },
                NodeKind::Note => RowKind::Note,
                NodeKind::File => RowKind::File,
            },
            depth,
            parent: parent.clone(),
            index,
        });
        if is_unfolded {
            push_rows(node.children(), &Rc::from(node.path.as_path()), depth + 1, unfolded, rows);
        }
    }
}

/// The folders around the item at `path`, which have to be unfolded for it to show.
pub fn folders_around(tree: &FileTree, path: &Path) -> Vec<FileId> {
    tree.walk().filter(|node| node.path != path && path.starts_with(&node.path)).map(|node| node.id).collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use simbi_core::operations::{create_folder, create_note};
    use tempfile::TempDir;

    use super::*;

    fn library() -> (TempDir, FileTree) {
        let home = tempfile::tempdir().unwrap();
        let work = create_folder(home.path(), "Work").unwrap();
        create_note(&work, "Standup").unwrap();
        create_note(home.path(), "Ideas").unwrap();
        fs::write(home.path().join("plan.pdf"), "").unwrap();
        let tree = FileTree::scan(home.path());
        (home, tree)
    }

    fn names(rows: &[Row]) -> Vec<(&str, usize, usize)> {
        rows.iter().map(|row| (row.name.as_ref(), row.depth, row.index)).collect()
    }

    #[test]
    fn a_folded_folder_hides_what_it_holds() {
        let (home, tree) = library();
        let folded = rows(&tree, home.path(), &HashSet::new());
        assert_eq!(names(&folded), [("Ideas", 0, 0), ("Work", 0, 1), ("plan.pdf", 0, 2)]);

        let unfolded = HashSet::from([folded[1].id]);
        let rows = rows(&tree, home.path(), &unfolded);
        assert_eq!(names(&rows), [("Ideas", 0, 0), ("Work", 0, 1), ("Standup", 1, 0), ("plan.pdf", 0, 2)]);
        assert_eq!(&*rows[2].parent, home.path().join("Work"));
    }

    #[test]
    fn an_item_shows_once_the_folders_around_it_are_unfolded() {
        let (home, tree) = library();
        let standup = home.path().join("Work/Standup");
        let unfolded = folders_around(&tree, &standup).into_iter().collect();
        assert!(rows(&tree, home.path(), &unfolded).iter().any(|row| row.path == standup));
        assert!(folders_around(&tree, &home.path().join("Ideas")).is_empty());
    }
}
