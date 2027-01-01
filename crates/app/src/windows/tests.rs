use std::path::PathBuf;

use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, point, px};

use super::*;
use crate::testing::{Spoken, TestApp};

#[gpui_kit::test]
fn a_window_that_is_open_comes_to_the_front_instead_of_opening_twice(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    cx.update(show_main);
    app.settle(cx);
    assert_eq!(cx.windows().len(), 1);

    // A command of the menu bar runs inside the window it was given in.
    let main = cx.windows()[0];
    main.update(cx, |_, _, cx| show_main(cx)).unwrap();
    app.settle(cx);
    assert_eq!(cx.windows().len(), 1);
}

#[gpui_kit::test]
fn a_window_that_was_closed_opens_again(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    cx.update(show_main);
    app.settle(cx);
    cx.windows()[0].update(cx, |_, window, _| window.remove_window()).unwrap();
    app.settle(cx);
    assert!(cx.windows().is_empty());

    cx.update(show_main);
    app.settle(cx);
    assert_eq!(cx.windows().len(), 1);
}

#[gpui_kit::test]
fn a_file_keeps_its_window_when_the_note_is_renamed(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    cx.update(|cx| follow_moves(&app.simbi.library, cx));
    let show = |path: PathBuf, cx: &mut TestAppContext| {
        cx.update(|cx| show_text(ShownText { path, title: "A file".into(), hint: None }, cx));
        app.settle(cx);
    };
    show(note.note_file(), cx);
    app.simbi.library.update(cx, |library, cx| library.rename(note.path(), "Weekly", cx));
    app.settle(cx);
    show(app.path("Weekly/note.md"), cx);
    assert_eq!(cx.windows().len(), 1);
}

#[gpui_kit::test]
fn a_screen_reader_can_press_every_button_of_the_settings(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    cx.update(show_settings);
    app.settle(cx);
    let window = cx.windows()[0];
    let general = Spoken::in_window(window, cx);
    for text in ["More", "Notes folder", "Every note is a folder with plain files in it."] {
        assert!(general.contains(text), "{text}");
    }
    // These are disabled: a test has nothing to update.
    assert_eq!(general.dead_buttons(), ["Check now", "New versions: Only notify me", "Channel: Stable"]);
    for (y, setting) in [(156., "Check spelling"), (316., "Microphone: System default"), (348., "Write AI notes")] {
        VisualTestContext::from_window(window, cx).simulate_click(point(px(60.), px(y)), Modifiers::default());
        app.settle(cx);
        let page = Spoken::in_window(window, cx);
        assert!(page.contains(setting), "{setting} is missing");
        assert_eq!(page.dead_buttons(), Vec::<String>::new());
    }
}
