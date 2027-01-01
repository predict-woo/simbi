use std::fs;
use std::time::Duration;

use gpui_kit::{Modifiers, TestAppContext, VisualTestContext};

use super::*;
use crate::menus;
use crate::testing::{Spoken, TestApp};

const ANCHOR: Anchor = Anchor { display: 1, x: 900., y: 33. };

/// A note that is being recorded, with the panel open.
fn open(app: &TestApp, cx: &mut TestAppContext) -> (Entity<RecordingPanel>, AnyWindowHandle) {
    let note = app.add_note("Standup", cx);
    cx.executor().allow_parking();
    let jobs = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
    jobs.read_with(cx, |jobs, _| jobs.recorder().clone()).update(cx, Recorder::start);
    app.wait(Duration::from_secs(1), cx);
    let panel = cx.update(|cx| open_recording_panel(&jobs, ANCHOR, cx));
    app.wait(Duration::from_millis(200), cx);
    let [window] = cx.windows()[..] else { panic!("the panel is the only window") };
    (panel, window)
}

#[test]
fn the_panel_is_under_the_item_and_stays_on_the_display() {
    let screen = px(1512.);
    let left_of = |x| {
        let (window, origin) = place(Anchor { display: 1, x, y: 33. }, screen);
        assert_eq!(window.top(), px(33.), "nothing of it covers the menu bar, where a click closes the panel");
        assert_eq!(window.left() + origin, px(x as f32), "it grows out of the item");
        f32::from(window.left() + MARGIN)
    };
    assert_eq!(left_of(900.), 900. - 170.);
    assert_eq!(left_of(1500.), 1512. - 340. - 8.);
    assert_eq!(left_of(20.), 8.);
}

#[gpui_kit::test]
fn a_click_next_to_the_panel_closes_it_and_one_on_it_does_not(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let (panel, window) = open(&app, cx);
    let click = |x, y| {
        VisualTestContext::from_window(window, cx).simulate_click(point(x, y), Modifiers::none());
        panel.read_with(cx, |panel, _| panel.is_closed)
    };
    assert!(!click(MARGIN + SIZE.width / 2., GAP + SIZE.height / 2.));
    assert!(click(MARGIN / 2., GAP + SIZE.height / 2.), "on its invisible edge");
}

#[gpui_kit::test]
fn the_panel_shows_the_transcript_as_it_grows(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let (_, window) = open(&app, cx);
    let panel = Spoken::in_window(window, cx);
    assert!(panel.contains("Recording of Standup") && panel.contains("What is said appears here"));
    assert_eq!(panel.dead_buttons(), Vec::<String>::new());

    // Someone stops talking after four seconds.
    app.wait(Duration::from_secs(12), cx);
    assert!(fs::read_to_string(app.path("Standup/transcript.vtt")).unwrap().contains("Hello"));
    app.disk_changed(cx);
    assert!(Spoken::in_window(window, cx).contains("Speaker 1, 0:00: Hello"));
}

#[gpui_kit::test]
fn the_panel_closes_with_the_recording_and_with_the_escape_key(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    cx.update(menus::init);
    let (panel, window) = open(&app, cx);
    VisualTestContext::from_window(window, cx).simulate_keystrokes("escape");
    cx.executor().advance_clock(SHRINKING);
    app.settle(cx);
    assert!(cx.windows().is_empty());
    let jobs = panel.read_with(cx, |panel, _| panel.jobs.clone());
    assert!(jobs.read_with(cx, |jobs, cx| jobs.recorder().read(cx).is_active()), "the recording goes on");

    cx.update(|cx| open_recording_panel(&jobs, ANCHOR, cx));
    app.settle(cx);
    assert_eq!(cx.windows().len(), 1);
    panel.read_with(cx, |panel, _| panel.recorder.clone()).update(cx, Recorder::stop);
    app.wait(Duration::from_secs(1), cx);
    cx.executor().advance_clock(SHRINKING);
    app.settle(cx);
    assert!(cx.windows().is_empty());
}

#[gpui_kit::test]
fn the_panel_gives_way_to_the_note_and_to_any_other_window(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let (panel, window) = open(&app, cx);
    panel.update(cx, RecordingPanel::open_note);
    app.settle(cx);
    cx.executor().advance_clock(SHRINKING);
    app.settle(cx);
    let [main] = cx.windows()[..] else { panic!("the panel made room for the main window") };
    assert!(main != window);
    app.simbi.library.read_with(cx, |library, _| assert_eq!(library.open_path(), Some(&*app.path("Standup"))));

    let jobs = panel.read_with(cx, |panel, _| panel.jobs.clone());
    let panel = cx.update(|cx| open_recording_panel(&jobs, ANCHOR, cx));
    app.settle(cx);
    // A test window doesn't take the keys by itself when it opens.
    for window in [panel.read_with(cx, |panel, _| panel.window.unwrap()), main] {
        window.update(cx, |_, window, _| window.activate_window()).unwrap();
        app.settle(cx);
    }
    assert!(panel.read_with(cx, |panel, _| panel.is_closed));
}

#[gpui_kit::test]
fn the_microphone_can_be_muted_from_the_panel(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let (panel, window) = open(&app, cx);
    let recorder = panel.read_with(cx, |panel, _| panel.recorder.clone());
    assert!(Spoken::in_window(window, cx).contains("Mute the microphone"));
    recorder.update(cx, Recorder::toggle_mute);
    app.settle(cx);
    assert!(recorder.read_with(cx, |recorder, _| recorder.is_muted()));
    assert!(Spoken::in_window(window, cx).contains("Unmute the microphone"));
}
