use std::process::Command;

use super::*;

fn folder(path: PathBuf) -> PathBuf {
    fs::create_dir_all(&path).unwrap();
    path
}

fn note(path: PathBuf) -> NoteFolder {
    let note = NoteFolder::new(folder(path));
    fs::write(note.note_file(), "").unwrap();
    note
}

fn names(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(|node| node.name.as_str()).collect()
}

/// A node that isn't on disk.
fn node(name: &str, kind: NodeKind) -> Node {
    Node { path: name.into(), name: name.into(), id: FileId { device: 0, inode: 0 }, kind }
}

#[test]
fn notes_are_leaves_whatever_they_hold() {
    let root = tempfile::tempdir().unwrap();
    let note = note(root.path().join("Standup"));
    for dir in [note.files_dir(), note.context_dir(), note.state_dir()] {
        folder(dir);
    }
    let tree = FileTree::scan(root.path());
    assert_eq!(names(&tree.nodes), ["Standup"]);
    assert_eq!(tree.nodes[0].kind, NodeKind::Note);
}

#[test]
fn folders_show_what_they_hold_and_hidden_items_never_show() {
    let root = tempfile::tempdir().unwrap();
    note(root.path().join("Work/ProjectX Kickoff"));
    folder(root.path().join(".simbi"));
    fs::write(root.path().join(".hidden-file"), "").unwrap();
    let flagged = folder(root.path().join("Flagged"));
    assert!(Command::new("/usr/bin/chflags").arg("hidden").arg(flagged).status().unwrap().success());

    let tree = FileTree::scan(root.path());
    assert_eq!(names(&tree.nodes), ["Work"]);
    let [kickoff] = tree.nodes[0].children() else { panic!("one note in the folder") };
    assert!(kickoff.is_note());
}

#[test]
fn instruction_files_never_show() {
    let root = tempfile::tempdir().unwrap();
    for file in Instructions::ALL {
        fs::write(root.path().join(file.file_name()), "").unwrap();
    }
    fs::write(root.path().join("notes.md"), "").unwrap();
    assert_eq!(names(&FileTree::scan(root.path()).nodes), ["notes.md"]);
}

#[test]
fn a_summary_never_shows() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("SUMMARY.md"), "instructions").unwrap();
    let note = note(root.path().join("Standup"));
    fs::write(note.summary_file(), "AI notes").unwrap();

    let tree = FileTree::scan(root.path());
    assert_eq!(names(&tree.nodes), ["Standup"]);
    assert_eq!(tree.walk().count(), 1);
}

#[test]
fn folders_come_before_files_each_in_alphabetical_order() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a-loose-file.md"), "").unwrap();
    note(root.path().join("Zebra"));
    folder(root.path().join("Alpha"));
    assert_eq!(names(&FileTree::scan(root.path()).nodes), ["Alpha", "Zebra", "a-loose-file.md"]);
}

#[test]
fn numbers_in_names_sort_by_value() {
    let root = tempfile::tempdir().unwrap();
    for name in ["note 10", "Note 9", "Note 1"] {
        note(root.path().join(name));
    }
    assert_eq!(names(&FileTree::scan(root.path()).nodes), ["Note 1", "Note 9", "note 10"]);
}

#[test]
fn names_finder_cannot_order_do_not_stop_a_scan() {
    // "A" < "Ａ" < "a\u{feff}" < "A", says `localizedStandardCompare`.
    let odd = ["A", "Ａ", "a\u{feff}"];
    let nodes = (0..90).map(|count| node(&format!("{}{}", odd[count % 3], count / 3), NodeKind::File)).collect();
    assert_eq!(in_finder_order(nodes).len(), 90);
}

#[test]
fn nested_items_are_found_by_path() {
    let root = tempfile::tempdir().unwrap();
    let note = note(root.path().join("Work/Note"));
    let tree = FileTree::scan(root.path());
    assert!(tree.find(note.path()).unwrap().is_note());
    assert_eq!(tree.find(&root.path().join("nope")), None);
}

#[test]
fn a_moved_item_is_found_by_its_id() {
    let root = tempfile::tempdir().unwrap();
    let note = note(root.path().join("Note"));
    let id = FileId::of(note.path()).unwrap();
    let moved = folder(root.path().join("Work")).join("Renamed");
    fs::rename(note.path(), &moved).unwrap();

    assert_eq!(FileTree::scan(root.path()).find_by_id(id).unwrap().path, moved);
    assert_eq!(FileId::of(note.path()), None);
}

#[test]
fn an_empty_tree_has_no_note() {
    assert!(!FileTree::default().contains_note());
}

#[test]
fn folders_and_loose_files_are_not_notes() {
    let nodes = vec![
        node("Folder", NodeKind::Folder(vec![node("deep.txt", NodeKind::File)])),
        node("loose.txt", NodeKind::File),
    ];
    assert!(!FileTree { nodes }.contains_note());
}

#[test]
fn a_note_at_the_top_is_noticed() {
    assert!(FileTree { nodes: vec![node("My Note", NodeKind::Note)] }.contains_note());
}

#[test]
fn a_note_deep_in_folders_is_noticed() {
    let inner = node("Inner", NodeKind::Folder(vec![node("Deep Note", NodeKind::Note)]));
    assert!(FileTree { nodes: vec![node("Outer", NodeKind::Folder(vec![inner]))] }.contains_note());
}
