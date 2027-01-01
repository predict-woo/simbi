use std::{fs, slice};

use gpui_kit::{AppContext as _, TestAppContext};
use simbi_core::{FileName, NoteFolder};

use super::*;
use crate::testing::TestApp;

impl TestApp {
    fn library<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Library, &mut Context<Library>) -> R) -> R {
        let result = self.simbi.library.update(cx, act);
        self.settle(cx);
        result
    }

    fn open_path(&self, cx: &mut TestAppContext) -> Option<PathBuf> {
        self.library(cx, |library, _| library.open_path().map(Path::to_owned))
    }

    fn names(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.library(cx, |library, _| library.tree().nodes.iter().map(|node| node.name.as_str().into()).collect())
    }

    /// Has Codex write the AI notes of `note` until [`simbi_codex::testing::FakeServer::end_turn`].
    fn start_summary(&self, note: &NoteFolder, cx: &mut TestAppContext) {
        let jobs = self.simbi.jobs.update(cx, |jobs, cx| jobs.of(note, cx));
        jobs.update(cx, |jobs, cx| jobs.write_summary(false, cx));
        self.settle(cx);
    }
}

#[gpui_kit::test]
fn a_new_note_has_a_free_name_and_is_open(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.library(cx, |library, cx| library.create_note(None, cx));
    app.library(cx, |library, cx| library.create_note(None, cx));
    assert_eq!(app.names(cx).len(), 2);
    let open = app.open_path(cx).unwrap();
    assert!(open.join("note.md").exists());
    assert!(operations::is_default_note_name(FileName::of(&open).as_str()));
}

#[gpui_kit::test]
fn a_new_note_is_created_next_to_the_open_one(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_note("Work/Standup", cx);
    app.library(cx, |library, cx| {
        library.open(&library.home().root().join("Work/Standup"), cx);
        library.create_note(None, cx);
    });
    assert_eq!(app.open_path(cx).unwrap().parent(), Some(&*app.path("Work")));
}

#[gpui_kit::test]
fn an_item_that_someone_else_moves_stays_open(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Work/Standup", cx);
    app.library(cx, |library, cx| library.open(note.path(), cx));
    fs::rename(app.path("Work"), app.path("Office")).unwrap();
    app.disk_changed(cx);
    assert_eq!(app.open_path(cx), Some(app.path("Office/Standup")));
}

#[gpui_kit::test]
fn a_deleted_item_is_closed(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    app.library(cx, |library, cx| library.open(note.path(), cx));
    fs::remove_dir_all(note.path()).unwrap();
    app.disk_changed(cx);
    assert_eq!(app.open_path(cx), None);
}

#[gpui_kit::test]
fn renaming_a_folder_keeps_the_note_inside_it_open(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Work/Standup", cx);
    app.library(cx, |library, cx| {
        library.open(note.path(), cx);
        library.rename(&library.home().root().join("Work"), "Office", cx);
    });
    assert_eq!(app.open_path(cx), Some(app.path("Office/Standup")));
}

#[gpui_kit::test]
fn a_name_that_is_taken_is_refused_and_explained(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    app.add_note("Ideas", cx);
    let failures = app.failures(cx);
    let jobs = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));

    app.library(cx, |library, cx| library.rename(note.path(), "Ideas", cx));
    assert_eq!(failures.borrow()[0].reason, "There is already an item with that name.");
    assert!(note.path().exists());
    let new_jobs = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
    assert!(new_jobs != jobs, "whatever let go of the note is replaced");
}

#[gpui_kit::test]
fn an_unchanged_or_empty_name_changes_nothing(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    let failures = app.failures(cx);
    app.library(cx, |library, cx| {
        library.rename(note.path(), "Standup", cx);
        library.rename(note.path(), "  ", cx);
    });
    assert!(note.path().exists() && failures.borrow().is_empty());
}

#[gpui_kit::test]
fn a_note_that_codex_writes_into_stays_where_it_is(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Work/Standup", cx);
    let failures = app.failures(cx);
    app.start_summary(&note, cx);

    app.library(cx, |library, cx| {
        library.rename(note.path(), "Daily", cx);
        let root = library.home().root().to_owned();
        library.move_items(&[note.path().to_owned()], &root, None, cx);
        library.trash(&[library.home().root().join("Work")], cx);
    });
    assert_eq!(failures.borrow().len(), 3);
    assert!(note.path().exists());

    app.server.end_turn();
    app.settle(cx);
    app.library(cx, |library, cx| library.rename(note.path(), "Daily", cx));
    assert!(app.path("Work/Daily").exists());
}

#[gpui_kit::test]
fn moving_a_note_ends_the_jobs_at_its_old_place(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    let jobs = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx)).downgrade();
    app.library(cx, |library, cx| library.rename(note.path(), "Daily", cx));
    assert!(jobs.upgrade().is_none());
}

#[gpui_kit::test]
fn items_keep_the_order_they_are_dragged_into(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_notes(&["A", "B", "C", "Work/D"], cx);
    let root = app.path("");
    app.library(cx, |library, cx| library.move_items(&[root.join("C")], &root, Some(0), cx));
    assert_eq!(app.names(cx), ["C", "A", "B", "Work"]);

    app.library(cx, |library, cx| library.move_items(&[root.join("Work/D")], &root, Some(1), cx));
    assert_eq!(app.names(cx), ["C", "D", "A", "B", "Work"]);
    app.library(cx, |library, cx| library.move_items(&[root.join("C")], &root, None, cx));
    assert_eq!(app.names(cx), ["D", "A", "B", "Work", "C"]);
}

#[gpui_kit::test]
fn a_moved_item_gets_a_free_name_and_never_ends_up_in_itself(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_notes(&["Standup", "Work/Standup"], cx);
    let work = app.path("Work");
    app.library(cx, |library, cx| {
        library.move_items(&[library.home().root().join("Standup")], &work, None, cx);
        library.move_items(slice::from_ref(&work), &work, None, cx);
    });
    assert_eq!(fs::read_dir(&work).unwrap().flatten().filter(|item| item.path().is_dir()).count(), 2);
}

#[gpui_kit::test]
fn a_title_replaces_only_a_default_name(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_notes(&["New Note", "Standup", "Launch"], cx);
    let failures = app.failures(cx);
    let title = |note: &str| Titled { note: app.path(note), title: "Launch".into() };
    app.simbi.jobs.update(cx, |_, cx| {
        cx.emit(title("Standup"));
        cx.emit(title("Gone"));
        cx.emit(title("New Note"));
    });
    app.settle(cx);
    let names = app.names(cx);
    assert!(names.contains(&"Standup".into()) && !names.contains(&"New Note".into()), "{names:?}");
    assert_eq!(names.iter().filter(|name| name.starts_with("Launch")).count(), 2);
    assert!(failures.borrow().is_empty());
}

#[gpui_kit::test]
fn an_unavailable_notes_folder_can_be_tried_again(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let folder = tempfile::tempdir().unwrap();
    // A file is in the way of the folder.
    let root = folder.path().join("Simbi");
    fs::write(&root, "").unwrap();
    let library =
        cx.update(|cx| cx.new(|cx| Library::new(Home::new(&root), &app.simbi.disk, app.simbi.jobs.clone(), cx)));
    library.update(cx, Library::load);
    assert!(library.read_with(cx, |library, _| library.is_unavailable()));

    fs::remove_file(&root).unwrap();
    library.update(cx, Library::load);
    assert!(!library.read_with(cx, |library, _| library.is_unavailable()));
}

#[gpui_kit::test]
fn a_name_that_was_typed_but_not_entered_counts_when_another_note_opens(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_notes(&["Standup", "Ideas"], cx);
    app.library(cx, |library, cx| {
        let root = library.home().root().to_owned();
        library.open(&root.join("Standup"), cx);
        library.set_typed_name(&root.join("Standup"), Some("Daily".into()));
        library.open(&root.join("Ideas"), cx);
    });
    assert!(app.path("Daily").exists());
    assert_eq!(app.open_path(cx), Some(app.path("Ideas")));
}

#[gpui_kit::test]
fn a_rename_says_when_it_is_over(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Ideas", cx);
    let is_moving = app.library(cx, |library, cx| {
        library.rename(note.path(), "Plans", cx);
        library.is_moving()
    });
    assert!(is_moving);
    assert!(!app.library(cx, |library, _| library.is_moving()));
    assert!(app.path("Plans").exists());
}

#[gpui_kit::test]
fn several_items_move_together_and_keep_their_order(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_notes(&["A", "B", "C", "D", "Work/B", "Work/E"], cx);
    let root = app.path("");
    let items = ["D", "Work/B", "A"].map(|item| root.join(item));
    app.library(cx, |library, cx| library.open(&root.join("Work/B"), cx));
    // Two of them are in the folder already, and one brings a name that is taken.
    app.library(cx, |library, cx| library.move_items(&items, &root, Some(2), cx));
    assert_eq!(app.names(cx), ["B", "D", "B 2", "A", "C", "Work"]);
    assert_eq!(app.open_path(cx), Some(app.path("B 2")));

    let work = app.path("Work");
    let items = ["C", "A"].map(|item| root.join(item));
    app.library(cx, |library, cx| library.move_items(&items, &work, Some(0), cx));
    let in_work = app.library(cx, |library, _| {
        let names = library.tree().find(&work).unwrap().children().iter().map(|node| node.name.to_string());
        names.collect::<Vec<_>>()
    });
    assert_eq!(in_work, ["C", "A", "E"]);
}

#[gpui_kit::test]
fn what_cannot_move_stays_and_is_explained_while_the_rest_moves(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_notes(&["A", "B", "C", "Home/E", "Work/D"], cx);
    let busy = NoteFolder::new(app.path("B"));
    let failures = app.failures(cx);
    app.start_summary(&busy, cx);

    let (work, items) = (app.path("Work"), ["A", "B", "C"].map(|item| app.path(item)));
    app.library(cx, |library, cx| library.move_items(&items, &work, None, cx));
    assert_eq!(app.names(cx), ["B", "Home", "Work"]);
    assert_eq!(failures.borrow().len(), 1);
    assert_eq!(failures.borrow()[0].title, "Couldn't move “B”");

    fs::remove_dir_all(app.path("Work/A")).unwrap();
    let (home, items) = (app.path("Home"), ["Work/A", "B", "Work/C"].map(|item| app.path(item)));
    app.library(cx, |library, cx| library.move_items(&items, &home, None, cx));
    assert!(app.path("Home/C").exists());
    let failure = failures.borrow()[1].clone();
    assert_eq!(failure.title, "Couldn't move 2 items");
    assert_eq!(failure.reason.lines().count(), 2, "{}", failure.reason);
}

#[gpui_kit::test]
fn items_are_gathered_in_a_new_folder_where_the_first_one_was(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_notes(&["A", "B", "C", "Work/D"], cx);
    let items = ["B", "C", "Work/D"].map(|item| app.path(item));
    let folder = app.library(cx, |library, cx| library.gather(&items, cx)).unwrap();
    assert_eq!(app.names(cx), ["A", "New Folder", "Work"]);
    for note in ["B", "C", "D"] {
        assert!(NoteFolder::exists_at(&folder.join(note)), "{note}");
    }
}

#[gpui_kit::test]
fn nothing_is_gathered_if_nothing_can_move(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("A", cx);
    let failures = app.failures(cx);
    app.start_summary(&note, cx);
    assert_eq!(app.library(cx, |library, cx| library.gather(&[note.path().to_owned()], cx)), None);
    assert_eq!(app.names(cx), ["A"]);
    assert_eq!(failures.borrow().len(), 1);
}
