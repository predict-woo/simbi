use std::path::PathBuf;

use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, point, px};
use simbi_core::{ColorTheme, Settings};

use super::closing::Presence;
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

fn close(subject: &Subject, app: &TestApp, cx: &mut TestAppContext) {
    let window = cx.update(|cx| match cx.global::<Windows>().0.get(subject) {
        Some(Slot::Open(window)) => *window,
        _ => panic!("{subject:?} isn't open"),
    });
    window.update(cx, |_, window, _| window.remove_window()).unwrap();
    app.settle(cx);
}

fn presence(cx: &mut TestAppContext) -> Presence {
    cx.update(|cx| closing::presence(cx))
}

fn leave_the_menu_bar(app: &TestApp, cx: &mut TestAppContext) {
    Settings::update(&app.simbi.home, |settings| settings.stays_in_menu_bar = false).unwrap();
    app.disk_changed(cx);
}

#[gpui_kit::test]
fn the_main_window_takes_the_others_along_and_simbi_goes_on_in_the_menu_bar(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    cx.update(show_main);
    cx.update(show_settings);
    app.settle(cx);
    close(&Subject::Settings, &app, cx);
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(presence(cx), Presence::Dock);

    cx.update(show_settings);
    app.settle(cx);
    close(&Subject::Main, &app, cx);
    assert!(cx.windows().is_empty());
    assert_eq!(presence(cx), Presence::MenuBar);

    leave_the_menu_bar(&app, cx);
    assert_eq!(presence(cx), Presence::Over);
}

#[gpui_kit::test]
fn outside_the_menu_bar_simbi_ends_when_its_work_is_done(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    leave_the_menu_bar(&app, cx);
    let note = app.add_note("Standup", cx);
    cx.update(show_main);
    app.settle(cx);
    let jobs = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
    jobs.update(cx, |jobs, cx| jobs.write_summary(false, cx));
    close(&Subject::Main, &app, cx);
    assert_eq!(presence(cx), Presence::Dock);

    app.server.end_turn();
    app.settle(cx);
    assert_eq!(presence(cx), Presence::Over);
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
    assert!(general.contains("More"));
    // These are disabled: a test has nothing to update.
    assert_eq!(general.dead_buttons(), ["Check now", "New versions: Only notify me", "Channel: Stable"]);
    // From the last page to the first, as a page that opens its groups moves the ones below it.
    for (y, setting) in
        [(189., "Write AI notes"), (157., "Microphone: System default"), (125., "Check spelling"), (92., "Ocean")]
    {
        VisualTestContext::from_window(window, cx).simulate_click(point(px(60.), px(y)), Modifiers::default());
        app.settle(cx);
        let page = Spoken::in_window(window, cx);
        assert!(page.contains(setting), "{setting} is missing");
        assert_eq!(page.dead_buttons(), Vec::<String>::new());
    }
}

#[gpui_kit::test]
fn the_theme_picked_in_the_settings_colors_the_app_and_stays(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    cx.update(show_settings);
    app.settle(cx);
    let window = cx.windows()[0];
    let accent = |cx: &mut TestAppContext| cx.update(|cx| cx.theme().primary);
    let moss = accent(cx);

    VisualTestContext::from_window(window, cx).simulate_click(point(px(60.), px(92.)), Modifiers::default());
    app.settle(cx);
    assert!(Spoken::in_window(window, cx).is_selected("Moss"));
    // To the chosen card, and one further.
    window.update(cx, |_, window, cx| window.focus_next(cx)).unwrap();
    VisualTestContext::from_window(window, cx).simulate_keystrokes("right");
    app.settle(cx);

    assert!(Spoken::in_window(window, cx).is_selected("Pine"));
    assert_ne!(accent(cx), moss);
    assert_eq!(Settings::current(&app.simbi.home).color_theme, ColorTheme::Pine);

    // By hand, or from another Mac.
    Settings::update(&app.simbi.home, |settings| settings.color_theme = ColorTheme::Moss).unwrap();
    app.disk_changed(cx);
    assert_eq!(accent(cx), moss);
}
