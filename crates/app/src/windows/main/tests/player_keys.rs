//! The space key and the arrow keys edit text. Everywhere else they are for the recording.

use gpui_kit::{KeyUpEvent, Keystroke, MouseButton};
use simbi_audio::webm::write_clip;

use super::*;
use crate::{library, menus, writing};

const TEXT: &str = "[[00:01]] Dana starts";

const TRANSCRIPT: &str = "WEBVTT\n
1\n00:00:00.500 --> 00:00:02.000\n<v Dana>Shall we start?\n
2\n00:00:05.000 --> 00:00:06.000\n<v Mia>Yes.\n";

/// An open note that begins with a timestamp, and has twenty silent seconds to listen to.
fn desk_with_recording(cx: &mut TestAppContext) -> Desk {
    let desk = Desk::with_notes(&["Standup"], cx);
    cx.update(library::init);
    cx.update(menus::init);
    cx.update(writing::init);
    let note = NoteFolder::new(desk.app.path("Standup"));
    fs::write(note.note_file(), TEXT).unwrap();
    fs::write(note.transcript_file(), TRANSCRIPT).unwrap();
    write_clip(&note.audio_file(), &[0.; 20 * 16_000]).unwrap();
    desk.open("Standup", cx);
    desk
}

impl Desk {
    fn click(&self, element: impl Into<ElementId>, cx: &mut TestAppContext) {
        self.window.update(cx, |_, window, cx| window.click(element, cx)).unwrap();
        self.app.settle(cx);
    }

    fn click_timestamp(&self, cx: &mut TestAppContext) {
        let mut window = VisualTestContext::from_window(self.window, cx);
        window.simulate_click(point(px(320.), px(163.)), Modifiers::default());
        self.app.settle(cx);
    }

    fn click_line(&self, cx: &mut TestAppContext) {
        let speaker = |window: &mut Window| window.find(("speaker-name", 0_usize)).bounds();
        let speaker = self.window.update(cx, |_, window, _| speaker(window)).unwrap();
        // The name is a button of its own.
        let beside = point(speaker.right() + px(40.), speaker.center().y);
        VisualTestContext::from_window(self.window, cx).simulate_click(beside, Modifiers::default());
        self.app.settle(cx);
    }

    fn open_menu_of_notes(&self, cx: &mut TestAppContext) {
        let mut window = VisualTestContext::from_window(self.window, cx);
        window.simulate_mouse_down(point(px(100.), px(300.)), MouseButton::Right, Modifiers::default());
        self.app.settle(cx);
        assert!(Spoken::in_window(self.window, cx).contains("New folder"));
    }

    /// Presses a key and lets go of it, which is what a button waits for.
    fn press(&self, key: &'static str, cx: &mut TestAppContext) {
        cx.simulate_keystrokes(self.window, key);
        let keystroke = Keystroke::parse(key).unwrap();
        VisualTestContext::from_window(self.window, cx).simulate_event(KeyUpEvent { keystroke });
        self.app.settle(cx);
    }

    fn is_playing(&self, cx: &mut TestAppContext) -> bool {
        let spoken = Spoken::in_window(self.window, cx);
        assert!(!spoken.contains("Check the Mac's sound output"), "this needs a Mac with a sound output");
        spoken.contains("\"Pause\"")
    }

    /// Where in the recording the scrubber is, in whole seconds.
    fn second(&self, cx: &mut TestAppContext) -> u64 {
        Spoken::in_window(self.window, cx).number("Position in the recording").round() as u64
    }

    fn typed(&self, cx: &mut TestAppContext) -> String {
        cx.update(Documents::save_all);
        self.text("Standup").trim_end_matches('\n').to_owned()
    }
}

#[gpui_kit::test]
fn a_timestamp_that_is_clicked_hands_space_to_the_recording(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    desk.click_text(cx);
    desk.click_timestamp(cx);
    assert!(desk.is_playing(cx));
    desk.press("space", cx);
    assert!(!desk.is_playing(cx));
    desk.press("space", cx);
    assert!(desk.is_playing(cx));
    assert_eq!(desk.typed(cx), TEXT);
}

#[gpui_kit::test]
fn whoever_uses_the_recording_has_left_the_text(cx: &mut TestAppContext) {
    type Click = fn(&Desk, &mut TestAppContext);
    let desk = desk_with_recording(cx);
    let controls: [(_, Click); 3] = [
        ("the button", |desk, cx| desk.click("play", cx)),
        ("the scrubber", |desk, cx| desk.click("slider-bar-container", cx)),
        ("a line of the transcript", Desk::click_line),
    ];
    for (name, click) in controls {
        desk.click_text(cx);
        click(&desk, cx);
        let was_playing = desk.is_playing(cx);
        desk.press("space", cx);
        assert_ne!(desk.is_playing(cx), was_playing, "after a click on {name}");
    }
    assert_eq!(desk.typed(cx), TEXT);
}

#[gpui_kit::test]
fn space_types_in_text_while_the_recording_plays(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    desk.click_timestamp(cx);
    desk.click_text(cx);
    desk.press("space", cx);
    desk.press("x", cx);
    assert!(desk.is_playing(cx));
    assert_eq!(desk.typed(cx), format!("{TEXT} x"));
}

#[gpui_kit::test]
fn the_arrow_keys_skip_through_the_recording(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    desk.click_text(cx);
    desk.click_timestamp(cx);
    desk.press("space", cx);
    let start = desk.second(cx);
    desk.press("right", cx);
    desk.press("right", cx);
    assert_eq!(desk.second(cx), start + 10);
    desk.press("left", cx);
    assert_eq!(desk.second(cx), start + 5);
    assert!(!desk.is_playing(cx), "it goes on being paused");

    desk.click("slider-bar-container", cx);
    desk.press("right", cx);
    assert_eq!(desk.second(cx), 15, "the scrubber was in the middle");
}

#[gpui_kit::test]
fn the_line_at_the_playhead_is_marked_in_a_pause_too(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    let marked = |cx: &mut TestAppContext| {
        let spoken = Spoken::in_window(desk.window, cx);
        ["Dana, 0:00: Shall we start?", "Mia, 0:05: Yes."].map(|line| spoken.is_selected(line))
    };
    assert_eq!(marked(cx), [true, false], "where it would start");
    desk.click_timestamp(cx);
    desk.press("space", cx);
    assert_eq!(marked(cx), [true, false]);
    desk.press("right", cx);
    assert_eq!(marked(cx), [false, true]);
}

#[gpui_kit::test]
fn the_arrow_keys_move_the_cursor_in_text(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    desk.click_text(cx);
    desk.press("left", cx);
    desk.press("x", cx);
    assert_eq!((desk.second(cx), desk.typed(cx)), (0, "[[00:01]] Dana startxs".to_owned()));
}

#[gpui_kit::test]
fn the_list_of_notes_gives_the_arrow_keys_to_what_it_plays(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    desk.press("right", cx);
    assert_eq!(desk.second(cx), 0, "they fold and unfold folders");
    desk.press("space", cx);
    desk.press("space", cx);
    desk.press("right", cx);
    assert_eq!(desk.second(cx), 5);
}

#[gpui_kit::test]
fn space_plays_from_the_list_of_notes_and_after_turning_to_another_page(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    desk.press("space", cx);
    assert!(desk.is_playing(cx), "the list of notes has the focus at first");

    fs::write(NoteFolder::new(desk.app.path("Standup")).summary_file(), "Summary").unwrap();
    desk.app.disk_changed(cx);
    let spoken = Spoken::in_window(desk.window, cx);
    assert!(spoken.contains("AI notes"));
    desk.window.update(cx, |_, window, cx| window.within("pages").click(1_usize, cx)).unwrap();
    desk.press("space", cx);
    assert!(!desk.is_playing(cx));
}

#[gpui_kit::test]
fn a_button_that_was_reached_with_the_keyboard_keeps_space(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    desk.click_timestamp(cx);
    desk.press("tab", cx);
    desk.press("space", cx);
    assert!(desk.is_playing(cx));
    assert!(!Spoken::in_window(desk.window, cx).contains("TreeItem"), "the first button hides the sidebar");
}

#[gpui_kit::test]
fn a_menu_of_the_list_of_notes_keeps_space(cx: &mut TestAppContext) {
    let desk = desk_with_recording(cx);
    desk.open_menu_of_notes(cx);
    desk.press("space", cx);
    assert!(!desk.is_playing(cx));
}
