use std::fs;

use gpui_kit::{AnyWindowHandle, ClipboardItem, Modifiers, TestAppContext, VisualTestContext, point};

use super::*;
use crate::testing::TestApp;

/// The app with its main window, used the way a user does.
struct Desk {
    app: TestApp,
    window: AnyWindowHandle,
}

impl Desk {
    fn with_notes(notes: &[&str], cx: &mut TestAppContext) -> Self {
        let app = TestApp::start(cx);
        app.add_notes(notes, cx);
        cx.update(show_main);
        app.settle(cx);
        let window = cx.windows()[0];
        Self { app, window }
    }

    fn select(&self, note: &str, cx: &mut TestAppContext) {
        self.app.simbi.library.update(cx, |library, cx| library.open(&self.app.path(note), cx));
    }

    fn open(&self, note: &str, cx: &mut TestAppContext) {
        self.select(note, cx);
        self.app.settle(cx);
    }

    /// Clicks into the text of the open note.
    fn click_text(&self, cx: &mut TestAppContext) {
        let mut window = VisualTestContext::from_window(self.window, cx);
        window.simulate_click(point(px(520.), px(400.)), Modifiers::default());
    }

    fn text(&self, note: &str) -> String {
        fs::read_to_string(NoteFolder::new(self.app.path(note)).note_file()).unwrap()
    }
}

#[gpui_kit::test]
fn what_is_typed_right_before_another_note_opens_stays_in_its_note(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup", "Weekly"], cx);
    desk.open("Standup", cx);
    desk.click_text(cx);
    cx.simulate_input(desk.window, "one");
    desk.select("Weekly", cx);
    // The first note is still on screen until the other one has been read.
    cx.simulate_input(desk.window, "!");
    desk.app.settle(cx);
    assert_eq!((desk.text("Standup").trim_end(), desk.text("Weekly").trim_end()), ("one!", ""));

    desk.click_text(cx);
    cx.simulate_input(desk.window, "three");
    desk.open("Standup", cx);
    assert_eq!((desk.text("Standup").trim_end(), desk.text("Weekly").trim_end()), ("one!", "three"));
}

#[gpui_kit::test]
fn what_is_typed_right_before_a_rename_moves_along(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup"], cx);
    desk.open("Standup", cx);
    desk.click_text(cx);
    cx.simulate_input(desk.window, "one");
    let (library, path) = (&desk.app.simbi.library, desk.app.path("Standup"));
    library.update(cx, |library, cx| library.rename(&path, "Weekly", cx));
    desk.app.settle(cx);
    assert_eq!(desk.text("Weekly").trim_end(), "one");
    assert!(!path.exists());

    // The cursor is still where it was.
    cx.simulate_input(desk.window, " two");
    cx.update(Documents::save_all);
    assert_eq!(desk.text("Weekly").trim_end(), "one two");
}

#[gpui_kit::test]
fn a_new_note_asks_for_its_title_and_then_for_its_text(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&[], cx);
    desk.app.simbi.library.update(cx, |library, cx| library.create_note(None, cx));
    desk.app.settle(cx);
    cx.simulate_input(desk.window, "Standup");
    cx.simulate_keystrokes(desk.window, "enter");
    desk.app.settle(cx);
    cx.simulate_input(desk.window, "one");
    cx.update(Documents::save_all);
    assert_eq!(desk.text("Standup").trim_end(), "one");
}

#[gpui_kit::test]
fn line_breaks_pasted_into_a_title_become_spaces(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&[], cx);
    desk.app.simbi.library.update(cx, |library, cx| library.create_note(None, cx));
    desk.app.settle(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("Weekly\nreview\n".into()));
    cx.simulate_keystrokes(desk.window, "cmd-v enter");
    desk.app.settle(cx);
    assert_eq!(desk.text("Weekly review"), "");
}
