//! Creating, renaming and trashing notes and folders, and the names they can have.

use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::{fs, iter};

use objc2::rc::Retained;
use objc2_foundation::{NSError, NSFileManager, NSURL};

use crate::file::rename_without_replacing;
use crate::{FileName, NoteFolder, SidebarOrder};

#[derive(Debug, thiserror::Error)]
pub enum OperationError {
    /// Notes are never nested inside other notes.
    #[error("a note can't contain other notes or folders")]
    InsideNote,
    #[error("there is already an item at {}", .0.display())]
    AlreadyExists(PathBuf),
    #[error("{0}")]
    Io(#[from] io::Error),
    /// What macOS says went wrong.
    #[error("{0}")]
    System(String),
}

type Result<T, E = OperationError> = std::result::Result<T, E>;

/// Creates a note, a folder with an empty `note.md`, and puts it first in its
/// parent's sidebar order rather than at its alphabetical place.
pub fn create_note(parent: &Path, name: &str) -> Result<NoteFolder> {
    let note = NoteFolder::new(create_folder(parent, name)?);
    fs::write(note.note_file(), "")?;
    SidebarOrder::of(parent).pin_first(name.into());
    Ok(note)
}

pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf> {
    if is_inside_note(parent) {
        return Err(OperationError::InsideNote);
    }
    let folder = parent.join(name);
    if is_taken(&folder) {
        return Err(OperationError::AlreadyExists(folder));
    }
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Renames the item at `path` within its folder and returns its new path.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf> {
    let destination = path.with_file_name(new_name);
    // Changing only upper and lower case finds the item itself there.
    let renamed = if is_same_item(path, &destination) {
        fs::rename(path, &destination)
    } else {
        rename_without_replacing(path, &destination)
    };
    match renamed {
        Ok(()) => Ok(destination),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(OperationError::AlreadyExists(destination)),
        Err(error) => Err(error.into()),
    }
}

pub fn trash(path: &Path) -> Result<()> {
    Ok(NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&*url(path)?, None)?)
}

/// Copies a file into the note's `files/`. Also a folder: macOS shows many documents as
/// one file that really are folders. The original stays as it is.
pub fn attach(note: &NoteFolder, source: &Path) -> Result<()> {
    let folder = note.files_dir();
    note.create_dir(&folder)?;
    let name = FileName::of(source);
    // Hidden until the copy is complete, so that nobody sees half a file.
    let hidden = tempfile::Builder::new().prefix(".").tempdir_in(&folder)?;
    let partial = hidden.path().join(name.as_str());
    NSFileManager::defaultManager().copyItemAtURL_toURL_error(&*url(source)?, &*url(&partial)?)?;
    loop {
        let destination = folder.join(available_file_name(&folder, name.as_str()));
        match rename_without_replacing(&partial, &destination) {
            // Another file has just got the name.
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            renamed => return Ok(renamed?),
        }
    }
}

fn url(path: &Path) -> io::Result<Retained<NSURL>> {
    NSURL::from_file_path(path).ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

impl From<Retained<NSError>> for OperationError {
    fn from(error: Retained<NSError>) -> Self {
        Self::System(error.localizedDescription().to_string())
    }
}

/// Whether the folder at `path` is a note or somewhere inside one.
pub fn is_inside_note(path: &Path) -> bool {
    path.ancestors().any(NoteFolder::exists_at)
}

/// What the user typed, as a file name. A "/" would nest the item and a leading "."
/// would hide it from the sidebar. `None` when nothing is left.
pub fn entered_name(entered: &str) -> Option<String> {
    let name = entered.replace('/', "-");
    let name = name.trim_start_matches(|c: char| c == '.' || c.is_whitespace()).trim_end();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The first of "Name", "Name 2", "Name 3"... that is free in `parent`.
pub fn available_name(parent: &Path, name: &str) -> String {
    first_available(parent, name, "")
}

/// Like [`available_name`], but counts before the extension: "report 2.pdf".
pub fn available_file_name(folder: &Path, name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            first_available(folder, stem, &format!(".{extension}"))
        }
        _ => first_available(folder, name, ""),
    }
}

const DEFAULT_NOTE_NAME: &str = "New Note";

/// A name for a new note. It is generic on purpose, so that
/// [`is_default_note_name`] can tell a note nobody named from one with a title.
pub fn available_note_name(parent: &Path) -> String {
    available_name(parent, DEFAULT_NOTE_NAME)
}

/// Whether `name` is one that [`available_note_name`] gives. Only such notes get a
/// title automatically.
pub fn is_default_note_name(name: &str) -> bool {
    name.strip_prefix(DEFAULT_NOTE_NAME).is_some_and(|rest| {
        rest.is_empty()
            || rest
                .strip_prefix(' ')
                .is_some_and(|count| !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

fn first_available(folder: &Path, stem: &str, extension: &str) -> String {
    iter::once(format!("{stem}{extension}"))
        .chain((2..).map(|count: u64| format!("{stem} {count}{extension}")))
        .find(|name| !is_taken(&folder.join(name)))
        .expect("a folder doesn't hold every number")
}

/// Whether anything has this path, a dangling symbolic link included.
fn is_taken(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn is_same_item(a: &Path, b: &Path) -> bool {
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FileTree;

    fn names_in(folder: &Path) -> Vec<String> {
        fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect()
    }

    #[test]
    fn a_new_note_has_a_note_file() {
        let root = tempfile::tempdir().unwrap();
        let note = create_note(root.path(), "Standup").unwrap();
        assert!(NoteFolder::exists_at(note.path()));
    }

    #[test]
    fn a_new_note_comes_first_in_its_folder() {
        let root = tempfile::tempdir().unwrap();
        for name in ["Alpha", "Zulu", "New Note"] {
            create_note(root.path(), name).unwrap();
        }
        let tree = FileTree::scan(root.path());
        let names: Vec<_> = tree.nodes.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names, ["New Note", "Zulu", "Alpha"]);
    }

    #[test]
    fn files_and_folders_are_attached_under_free_names() {
        let root = tempfile::tempdir().unwrap();
        let note = create_note(root.path(), "Standup").unwrap();
        let (file, folder) = (root.path().join("plan.pdf"), root.path().join("slides.key"));
        fs::write(&file, "plan").unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("data"), "slides").unwrap();

        for source in [&file, &file, &folder] {
            attach(&note, source).unwrap();
        }

        let mut names = names_in(&note.files_dir());
        names.sort();
        assert_eq!(names, ["plan 2.pdf", "plan.pdf", "slides.key"]);
        assert_eq!(fs::read_to_string(note.files_dir().join("slides.key/data")).unwrap(), "slides");
        assert!(file.exists());
    }

    #[test]
    fn files_that_are_attached_at_once_all_get_a_name() {
        let root = tempfile::tempdir().unwrap();
        let note = create_note(root.path(), "Standup").unwrap();
        let file = root.path().join("plan.pdf");
        fs::write(&file, "plan").unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| (0..10).for_each(|_| attach(&note, &file).unwrap()));
            }
        });
        assert_eq!(names_in(&note.files_dir()).len(), 80);
    }

    #[test]
    fn a_failed_copy_leaves_nothing_behind() {
        let root = tempfile::tempdir().unwrap();
        let note = create_note(root.path(), "Standup").unwrap();
        attach(&note, &root.path().join("missing.pdf")).unwrap_err();
        assert_eq!(names_in(&note.files_dir()), [] as [&str; 0]);
    }

    #[test]
    fn a_free_name_counts_up_and_dots_are_part_of_it() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(available_name(root.path(), "Meeting 7.18"), "Meeting 7.18");
        create_note(root.path(), "Meeting 7.18").unwrap();
        assert_eq!(available_name(root.path(), "Meeting 7.18"), "Meeting 7.18 2");
    }

    #[test]
    fn notes_cannot_nest_directly_or_further_down() {
        let root = tempfile::tempdir().unwrap();
        let note = create_note(root.path(), "Standup").unwrap();
        assert!(matches!(create_note(note.path(), "Inner"), Err(OperationError::InsideNote)));

        fs::create_dir(note.files_dir()).unwrap();
        assert!(matches!(create_folder(&note.files_dir(), "Nope"), Err(OperationError::InsideNote)));
    }

    #[test]
    fn creating_over_an_existing_item_fails() {
        let root = tempfile::tempdir().unwrap();
        create_note(root.path(), "Standup").unwrap();
        assert!(matches!(create_note(root.path(), "Standup"), Err(OperationError::AlreadyExists(_))));
    }

    #[test]
    fn a_rename_moves_the_folder_and_returns_where_it_is() {
        let root = tempfile::tempdir().unwrap();
        let note = create_note(root.path(), "Old").unwrap();
        let renamed = rename(note.path(), "New").unwrap();
        assert_eq!(renamed, root.path().join("New"));
        assert!(!note.path().exists());
        assert!(NoteFolder::exists_at(&renamed));
    }

    #[test]
    fn a_rename_may_change_only_the_case_but_not_take_another_items_name() {
        let root = tempfile::tempdir().unwrap();
        let note = create_note(root.path(), "standup").unwrap();
        create_note(root.path(), "Taken").unwrap();

        let renamed = rename(note.path(), "Standup").unwrap();
        assert!(names_in(root.path()).contains(&"Standup".to_owned()));
        assert!(matches!(rename(&renamed, "taken"), Err(OperationError::AlreadyExists(_))));
    }

    #[test]
    fn an_entered_name_can_neither_nest_nor_hide_the_item() {
        for (entered, name) in [
            ("  Standup \n", Some("Standup")),
            ("Q3/Q4", Some("Q3-Q4")),
            (".hidden", Some("hidden")),
            (" .. notes", Some("notes")),
            ("Meeting 7.18", Some("Meeting 7.18")),
            (" . ", None),
            ("", None),
        ] {
            assert_eq!(entered_name(entered).as_deref(), name, "{entered:?}");
        }
    }

    #[test]
    fn a_free_file_name_counts_before_the_extension() {
        let root = tempfile::tempdir().unwrap();
        for (name, expected) in [
            ("report.pdf", "report.pdf"),
            ("report.pdf", "report 2.pdf"),
            ("report.pdf", "report 3.pdf"),
            ("README", "README"),
            ("README", "README 2"),
            (".env", ".env"),
            (".env", ".env 2"),
        ] {
            let free = available_file_name(root.path(), name);
            assert_eq!(free, expected);
            fs::write(root.path().join(free), "").unwrap();
        }
    }

    #[test]
    fn new_notes_are_called_new_note_and_a_number() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(available_note_name(root.path()), "New Note");
        create_note(root.path(), "New Note").unwrap();
        assert_eq!(available_note_name(root.path()), "New Note 2");
    }

    #[test]
    fn only_the_names_new_notes_get_count_as_default() {
        for name in ["New Note", "New Note 2", "New Note 41"] {
            assert!(is_default_note_name(name), "{name}");
        }
        for name in ["New Note ", "new note", "New Notes", "Design sync", "New Note 2b", "2026-08-15 Note"] {
            assert!(!is_default_note_name(name), "{name}");
        }
    }

    #[test]
    fn a_dangling_link_takes_its_name() {
        let root = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("nowhere", root.path().join("Link")).unwrap();
        assert_eq!(available_name(root.path(), "Link"), "Link 2");
        let note = create_note(root.path(), "Note").unwrap();
        assert!(matches!(rename(note.path(), "Link"), Err(OperationError::AlreadyExists(_))));
    }

    #[test]
    fn trashing_what_is_not_there_says_so() {
        let root = tempfile::tempdir().unwrap();
        assert!(matches!(trash(&root.path().join("Gone")), Err(OperationError::System(_))));
    }
}
