//! Links from a note to other notes, to files and to other apps.

use std::path::Path;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, SharedString, Window};
use simbi_core::NoteFolder;
use simbi_core::tree::{FileId, FileTree, Node, NodeKind};
use simbi_editor::LinkTarget;

use crate::app::Simbi;
use crate::ui::reveal_in_finder;

/// Every note below `home` but the one at `this`, for the user to link to.
pub fn other_notes(tree: &FileTree, home: &Path, this: &Path) -> Vec<LinkTarget> {
    let notes = tree.walk().filter(|node| node.is_note() && node.path != this);
    notes
        .map(|node| {
            let folder = node.path.parent().and_then(|folder| folder.strip_prefix(home).ok()).unwrap_or(Path::new(""));
            LinkTarget {
                title: node.name.as_str().to_owned(),
                place: folder.to_string_lossy().into_owned(),
                file: NoteFolder::new(&node.path).note_file(),
            }
        })
        .collect()
}

/// What the library can open for a link to `path`: a note, by its folder or its text, or a loose file.
fn linked_node<'a>(tree: &'a FileTree, path: &Path) -> Option<&'a Node> {
    let find = |path: &Path| FileId::of(path).and_then(|id| tree.find_by_id(id));
    let is_openable = |node: &&Node| !matches!(node.kind, NodeKind::Folder(_));
    let of_text = || path.parent().filter(|folder| NoteFolder::new(folder).note_file() == path).and_then(find);
    find(path).or_else(of_text).filter(is_openable)
}

/// Opens the note of that name, as `[[other apps]]` link to notes.
pub fn open_named(name: &str, window: &mut Window, cx: &mut App) {
    let library = Simbi::global(cx).library.clone();
    let found = library.read(cx).tree().walk().find(|node| node.is_note() && node.name.as_str() == name);
    match found.map(|node| node.path.clone()) {
        Some(path) => library.update(cx, |library, cx| library.open(&path, cx)),
        None => {
            explain(format!("There is no note called “{name}”"), "It may have been renamed or deleted.", window, cx)
        }
    }
}

/// Opens a note right here. Any other file is only shown in the Finder: the link may come from
/// anyone, and opening a file can run it.
pub fn open_file(path: &Path, window: &mut Window, cx: &mut App) {
    let library = Simbi::global(cx).library.clone();
    let node = linked_node(library.read(cx).tree(), path).map(|node| node.path.clone());
    if let Some(node) = node {
        library.update(cx, |library, cx| library.open(&node, cx));
    } else if path.exists() {
        reveal_in_finder(&[path.to_owned()]);
    } else {
        explain("The linked file can’t be found", path.display().to_string(), window, cx);
    }
}

pub fn ask_to_open(link: String, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let to_open = link.clone();
        alert.title("Open this link in another app?").description(link.clone()).confirm().on_ok(move |_, _, cx| {
            cx.open_url(&to_open);
            true
        })
    });
}

fn explain(title: impl Into<SharedString>, reason: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let (title, reason) = (title.into(), reason.into());
    window.open_alert_dialog(cx, move |alert, _, _| alert.title(title.clone()).description(reason.clone()));
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn every_other_note_can_be_linked_to() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        for note in ["Today", "Work/Budget"] {
            fs::create_dir_all(home.join(note)).unwrap();
            fs::write(home.join(note).join("note.md"), "").unwrap();
        }
        let tree = FileTree::scan(home);
        let notes = other_notes(&tree, home, &home.join("Today"));
        let budget =
            LinkTarget { title: "Budget".into(), place: "Work".into(), file: home.join("Work/Budget/note.md") };
        assert_eq!(notes, [budget]);
    }

    #[test]
    fn a_link_to_a_note_finds_it_by_its_folder_or_its_text() {
        let home = tempfile::tempdir().unwrap();
        let note = home.path().join("Work/Budget");
        fs::create_dir_all(&note).unwrap();
        fs::write(note.join("note.md"), "").unwrap();
        fs::write(note.join("plan.pdf"), "").unwrap();
        let tree = FileTree::scan(home.path());
        let found = |path: &str| linked_node(&tree, &note.join(path)).map(|node| node.path.clone());
        assert_eq!(found("note.md").as_deref(), Some(&*note));
        assert_eq!(linked_node(&tree, &note).map(|node| &node.path), Some(&note));
        for elsewhere in ["plan.pdf", "gone.md", "..", "../gone/note.md"] {
            assert_eq!(found(elsewhere), None, "{elsewhere}");
        }
    }
}
