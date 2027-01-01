mod player_keys;

use std::fs;
use std::ops::Range;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, ClipboardItem, ElementId, Modifiers, Pixels, TestAppContext, VisualTestContext, point,
};

use super::*;
use crate::menus::CloseWindow;
use crate::testing::{Spoken, TestApp};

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
        let desk = Self { app, window: cx.windows()[0] };
        desk.bring_to_front(cx);
        desk
    }

    fn bring_to_front(&self, cx: &mut TestAppContext) {
        self.window.update(cx, |_, window, _| window.activate_window()).unwrap();
        cx.run_until_parked();
    }

    /// Another app comes to the front.
    fn leave(&self, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window, cx).deactivate_window();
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

    fn resize(&self, width: Pixels, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window, cx).simulate_resize(size(width, px(600.)));
        self.app.settle(cx);
    }

    /// Where the lines on both sides of the paper are, after checking that what is on the paper and
    /// in the transcript is all there.
    fn paper(&self, cx: &mut TestAppContext) -> Range<Pixels> {
        let look = |window: &mut Window, cx: &mut App| {
            window.render_frame(cx);
            let divider = |index: usize| window.find(("resizable-handle", index)).bounds().center().x;
            let paper = divider(0)..divider(1);
            for button in ["attach", "write-summary"] {
                let place = window.find(button).bounds();
                assert!(paper.start < place.left() && place.right() < paper.end, "{button} is not on the paper");
            }
            let (transcript, width) = (window.find("sources").bounds(), window.viewport_size().width);
            assert!(transcript.right() < width, "the transcript goes on to {}", transcript.right());
            paper
        };
        self.window.update(cx, |_, window, cx| look(window, cx)).unwrap()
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

#[gpui_kit::test]
fn a_title_that_is_being_typed_counts_however_the_note_is_left(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Ideas"], cx);
    let create_note = |cx: &mut TestAppContext| {
        desk.app.simbi.library.update(cx, |library, cx| library.create_note(None, cx));
        desk.app.settle(cx);
    };
    create_note(cx);
    cx.simulate_input(desk.window, "Standup");
    create_note(cx);
    assert!(desk.app.path("Standup").exists());

    cx.simulate_input(desk.window, "Retro");
    cx.dispatch_action(desk.window, CloseWindow);
    desk.app.settle(cx);
    assert!(desk.app.path("Retro").exists());
}

#[gpui_kit::test]
fn a_title_can_be_finished_after_a_look_at_another_app(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&[], cx);
    desk.app.simbi.library.update(cx, |library, cx| library.create_note(None, cx));
    desk.app.settle(cx);
    desk.leave(cx);
    desk.bring_to_front(cx);
    cx.simulate_input(desk.window, "Stand");
    desk.leave(cx);
    desk.bring_to_front(cx);
    cx.simulate_input(desk.window, "up");
    cx.simulate_keystrokes(desk.window, "enter");
    desk.app.settle(cx);
    assert!(desk.app.path("Standup").exists());
}

#[gpui_kit::test]
fn a_title_takes_effect_when_the_user_clicks_into_the_text(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&[], cx);
    desk.app.simbi.library.update(cx, |library, cx| library.create_note(None, cx));
    desk.app.settle(cx);
    cx.simulate_input(desk.window, "Standup");
    desk.click_text(cx);
    desk.app.settle(cx);
    assert!(desk.app.path("Standup").exists());
}

#[gpui_kit::test]
fn the_side_columns_make_room_for_the_paper_in_a_small_window(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup"], cx);
    fs::write(NoteFolder::new(desk.app.path("Standup")).summary_file(), "Summary").unwrap();
    desk.resize(px(1180.), cx);
    desk.open("Standup", cx);
    let usual = desk.paper(cx);
    desk.resize(px(720.), cx);
    desk.paper(cx);
    desk.resize(px(1180.), cx);
    assert_eq!(desk.paper(cx), usual);
}

#[gpui_kit::test]
fn the_paper_cannot_be_squeezed_by_dragging_its_neighbors(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup"], cx);
    fs::write(NoteFolder::new(desk.app.path("Standup")).summary_file(), "Summary").unwrap();
    desk.resize(px(900.), cx);
    desk.open("Standup", cx);
    let paper = desk.paper(cx);
    for (from, to) in [(paper.end, paper.start), (paper.start, paper.end)] {
        let at = |x| point(x, px(300.));
        desk.window.update(cx, |_, window, cx| window.drag(at(from), at(to), cx)).unwrap();
        desk.app.settle(cx);
        desk.paper(cx);
    }
}

#[gpui_kit::test]
fn a_screen_reader_finds_the_notes_and_what_is_open(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup", "Weekly"], cx);
    desk.open("Weekly", cx);
    let spoken = Spoken::in_window(desk.window, cx);
    for expected in ["Standup", "TreeItem", "My notes", "MultilineTextInput", "Nothing recorded yet"] {
        assert!(spoken.contains(expected), "{expected} is missing");
    }
}

#[gpui_kit::test]
fn a_screen_reader_can_press_every_button(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup"], cx);
    fs::write(NoteFolder::new(desk.app.path("Standup")).transcript_file(), TRANSCRIPT).unwrap();
    desk.open("Standup", cx);
    let spoken = Spoken::in_window(desk.window, cx);
    assert!(spoken.contains("Rename Dana"));
    assert_eq!(spoken.dead_buttons(), Vec::<String>::new());
}

#[gpui_kit::test]
fn a_note_that_is_created_without_a_window_asks_for_its_title(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    cx.update(show_main);
    app.simbi.library.update(cx, |library, cx| library.create_note(None, cx));
    app.settle(cx);
    let window = cx.windows()[0];
    cx.simulate_input(window, "Standup");
    cx.simulate_keystrokes(window, "enter");
    app.settle(cx);
    assert!(app.path("Standup").exists());
}

const TRANSCRIPT: &str = "WEBVTT\n\n1\n00:00:00.000 --> 00:00:02.000\n<v Dana>Shall we start?\n";

#[gpui_kit::test]
fn ai_notes_do_not_interrupt_whoever_is_writing(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup"], cx);
    let note = NoteFolder::new(desk.app.path("Standup"));
    fs::write(note.transcript_file(), TRANSCRIPT).unwrap();
    desk.open("Standup", cx);
    desk.click_text(cx);
    cx.simulate_input(desk.window, "one");
    let jobs = desk.app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
    jobs.update(cx, |jobs, cx| jobs.write_summary(false, cx));
    desk.app.settle(cx);
    cx.simulate_input(desk.window, " two");
    cx.update(Documents::save_all);
    assert_eq!(desk.text("Standup").trim_end(), "one two");
}

#[gpui_kit::test]
fn commands_arrive_after_the_text_is_replaced_by_the_ai_notes(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup"], cx);
    let note = NoteFolder::new(desk.app.path("Standup"));
    fs::write(note.transcript_file(), TRANSCRIPT).unwrap();
    desk.open("Standup", cx);
    desk.click_text(cx);
    let jobs = desk.app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
    jobs.update(cx, |jobs, cx| jobs.write_summary(false, cx));
    desk.app.settle(cx);
    let is_available = |cx: &mut TestAppContext| {
        desk.window.update(cx, |_, window, cx| window.is_action_available(&ToggleSidebar, cx)).unwrap()
    };
    assert!(is_available(cx));
    // The text is written into what was only a spinner before.
    fs::write(note.summary_file(), "# Summary").unwrap();
    desk.app.server.end_turn();
    desk.app.settle(cx);
    assert!(is_available(cx));
    cx.simulate_input(desk.window, "!");
    cx.update(Documents::save_all);
    assert!(fs::read_to_string(note.summary_file()).unwrap().contains('!'));
}

#[gpui_kit::test]
fn ai_notes_that_are_being_written_cannot_be_edited_in_a_note_that_opens(cx: &mut TestAppContext) {
    let desk = Desk::with_notes(&["Standup"], cx);
    let note = NoteFolder::new(desk.app.path("Standup"));
    fs::write(note.transcript_file(), TRANSCRIPT).unwrap();
    fs::write(note.summary_file(), "old").unwrap();
    let jobs = desk.app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
    jobs.update(cx, |jobs, cx| jobs.write_summary(false, cx));
    desk.open("Standup", cx);
    desk.click_text(cx);
    cx.simulate_input(desk.window, "mine");
    cx.update(Documents::save_all);
    assert_eq!(fs::read_to_string(note.summary_file()).unwrap(), "old");
}
