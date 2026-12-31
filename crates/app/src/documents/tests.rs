use std::fs;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use tempfile::TempDir;

use super::*;

struct Page {
    folder: TempDir,
    disk: Entity<Disk>,
    document: Entity<Document>,
}

impl Page {
    /// A document whose file holds `text`, or doesn't exist.
    fn open<'a>(text: Option<&str>, cx: &'a mut TestAppContext) -> (Self, &'a mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("note.md");
        if let Some(text) = text {
            fs::write(&path, text).unwrap();
        }
        let disk = cx.new(|_| Disk::default());
        let cx = cx.add_empty_window();
        let document = cx.update(|window, cx| {
            let text = read_file(&path).unwrap();
            cx.new(|cx| Document::new(path, text, EditorOptions::default(), &disk, window, cx))
        });
        (Self { folder, disk, document }, cx)
    }

    fn file(&self) -> Option<String> {
        fs::read_to_string(self.folder.path().join("note.md")).ok()
    }

    /// Changes the file the way another app does.
    fn write(&self, text: &str, cx: &mut VisualTestContext) {
        let path = self.folder.path().join("note.md");
        fs::write(&path, text).unwrap();
        self.disk.update(cx, |_, cx| cx.emit(Changes::Paths(vec![path])));
        cx.run_until_parked();
    }

    /// Changes the text the way the user does.
    fn edit(&self, text: &str, cx: &mut VisualTestContext) {
        self.document.update(cx, |document, cx| {
            document.editor.update(cx, |editor, cx| {
                editor.set_markdown(text, cx);
                cx.emit(EditorEvent::Changed);
            });
        });
        cx.run_until_parked();
    }

    fn text(&self, cx: &mut VisualTestContext) -> String {
        self.document.update(cx, |document, cx| document.text(cx))
    }

    fn trouble(&self, cx: &mut VisualTestContext) -> Option<Trouble> {
        self.document.read_with(cx, |document, _| document.trouble())
    }
}

#[gpui_kit::test]
fn an_edit_is_saved_once_the_user_pauses(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(Some("old"), cx);
    page.edit("new", cx);
    assert_eq!(page.file().unwrap(), "old");
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    assert_eq!(page.file().unwrap().trim_end(), "new");
}

#[gpui_kit::test]
fn a_change_from_outside_shows_at_once(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(Some("old"), cx);
    page.write("from outside", cx);
    assert_eq!(page.text(cx).trim_end(), "from outside");
    assert_eq!(page.trouble(cx), None);
}

#[gpui_kit::test]
fn a_change_from_outside_under_an_edit_waits_for_the_user(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(Some("old"), cx);
    page.edit("mine", cx);
    page.write("theirs", cx);
    assert_eq!(page.trouble(cx), Some(Trouble::Conflict));
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    assert_eq!(page.file().unwrap(), "theirs", "an open question saves nothing");

    page.document.update(cx, Document::keep_edits);
    assert_eq!(page.file().unwrap().trim_end(), "mine");
    assert_eq!(page.trouble(cx), None);
}

#[gpui_kit::test]
fn everything_is_saved_before_notes_move(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(None, cx);
    page.edit("words", cx);
    cx.update(|_, cx| Documents::save_all(cx));
    assert_eq!(page.file().unwrap().trim_end(), "words");
}

#[gpui_kit::test]
fn a_file_that_cannot_be_written_is_reported_and_tried_again(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(Some("old"), cx);
    let path = page.folder.path().join("gone/note.md");
    page.document.update(cx, |document, cx| document.moved(path.clone(), cx));
    page.edit("new", cx);
    page.document.update(cx, Document::save);
    assert_eq!(page.trouble(cx), Some(Trouble::Conflict), "the file is not where it was");

    page.document.update(cx, Document::keep_edits);
    assert_eq!(page.trouble(cx), Some(Trouble::SaveFailed));
    fs::create_dir(path.parent().unwrap()).unwrap();
    page.document.update(cx, Document::save);
    assert_eq!(page.trouble(cx), None);
    assert_eq!(fs::read_to_string(path).unwrap().trim_end(), "new");
}

#[gpui_kit::test]
fn a_file_that_is_not_text_is_left_alone(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(None, cx);
    let path = page.folder.path().join("note.md");
    fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    page.disk.update(cx, |_, cx| cx.emit(Changes::Everything));
    cx.run_until_parked();
    assert_eq!(page.trouble(cx), Some(Trouble::Unreadable));
    page.edit("words", cx);
    page.document.update(cx, Document::save);
    assert_eq!(fs::read(&path).unwrap(), [0xff, 0xfe, 0x00]);
}

#[gpui_kit::test]
fn an_edit_is_saved_when_the_document_is_closed_right_after_it(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(Some("one"), cx);
    page.edit("two", cx);
    let Page { folder, disk: _disk, document } = page;
    cx.update(|_, _| drop(document));
    cx.run_until_parked();
    assert_eq!(fs::read_to_string(folder.path().join("note.md")).unwrap(), "two");
}
