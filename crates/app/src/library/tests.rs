use std::cell::RefCell;
use std::fs;
use std::rc::Rc;

use gpui_kit::{AppContext as _, TestAppContext};
use simbi_core::NoteFolder;

use super::*;
use crate::testing::TestApp;

impl TestApp {
    fn library<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Library, &mut Context<Library>) -> R) -> R {
        let result = self.simbi.library.update(cx, act);
        self.settle(cx);
        result
    }

    /// Everything that could not be done from here on.
    fn failures(&self, cx: &mut TestAppContext) -> Rc<RefCell<Vec<Failure>>> {
        let failures = Rc::<RefCell<Vec<_>>>::default();
        let log = failures.clone();
        cx.update(|cx| {
            cx.subscribe(&self.simbi.library, move |_, event, _| {
                if let LibraryEvent::Failed(failure) = event {
                    log.borrow_mut().push(failure.clone());
                }
            })
            .detach();
        });
        failures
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
        library.move_item(note.path(), &root, None, cx);
        library.trash(&library.home().root().join("Work"), cx);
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
    app.library(cx, |library, cx| library.move_item(&root.join("C"), &root, Some(0), cx));
    assert_eq!(app.names(cx), ["C", "A", "B", "Work"]);

    app.library(cx, |library, cx| library.move_item(&root.join("Work/D"), &root, Some(1), cx));
    assert_eq!(app.names(cx), ["C", "D", "A", "B", "Work"]);
    app.library(cx, |library, cx| library.move_item(&root.join("C"), &root, None, cx));
    assert_eq!(app.names(cx), ["D", "A", "B", "Work", "C"]);
}

#[gpui_kit::test]
fn a_moved_item_gets_a_free_name_and_never_ends_up_in_itself(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.add_notes(&["Standup", "Work/Standup"], cx);
    let work = app.path("Work");
    app.library(cx, |library, cx| {
        library.move_item(&library.home().root().join("Standup"), &work, None, cx);
        library.move_item(&work, &work, None, cx);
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
