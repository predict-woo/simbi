use std::{cell::RefCell, rc::Rc, time::Instant};

use gpui_kit::{
    AnyWindowHandle, EntityInputHandler as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Point, ScrollDelta, ScrollEvent, TestAppContext, VisualContext as _, VisualTestContext, base::Root, point, px,
    size,
};

use super::*;
use crate::theme::TerminalColors;

/// Longer than any program here needs, for a machine that is busy with something else.
const PATIENCE: Duration = Duration::from_secs(20);

struct Fixture {
    view: Entity<TerminalView>,
    events: Rc<RefCell<Vec<TerminalEvent>>>,
}

impl Fixture {
    /// Runs a shell script in a terminal that fills a window, below the root view that applications have.
    fn open<'a>(script: &str, cx: &'a mut TestAppContext) -> (Self, &'a mut VisualTestContext) {
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        cx.update(init);
        let launch = Launch::program("/bin/sh", ["-c", script]);
        let theme = TerminalTheme::new(TerminalColors::dark());
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let slot = Rc::new(RefCell::new(None));
        let opened = slot.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let terminal = TerminalView::open(&launch, theme, window, cx).unwrap();
            window.focus(&terminal.focus_handle(cx), cx);
            window.activate_window();
            cx.subscribe(&terminal, move |_, _, event: &TerminalEvent, _| seen.borrow_mut().push(event.clone()))
                .detach();
            *opened.borrow_mut() = Some(terminal.clone());
            Root::new(terminal, window, cx)
        });
        let view = slot.take().expect("the window has been built");
        (Self { view, events }, cx)
    }

    /// Waits until `is_done`, letting the program and the window work in the meantime.
    fn wait_for(&self, what: &str, cx: &mut VisualTestContext, is_done: impl Fn(&mut TerminalView) -> bool) {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if self.view.update(cx, |view, _| is_done(view)) {
                return;
            }
            assert!(start.elapsed() < PATIENCE, "no {what} in {:?}", self.text(cx));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_for_text(&self, text: &str, cx: &mut VisualTestContext) {
        self.wait_for(text, cx, |view| view.screen.frame().text().contains(text));
    }

    fn text(&self, cx: &mut VisualTestContext) -> String {
        self.view.update(cx, |view, _| view.screen.frame().text())
    }

    /// The middle of a cell in the window.
    fn cell(&self, column: u16, row: u16, cx: &mut VisualTestContext) -> Point<Pixels> {
        self.view.update(cx, |view, _| {
            let metrics = view.metrics.unwrap();
            let origin = metrics.cell_origin(crate::metrics::CellPosition { column, row });
            view.area.origin + origin + point(metrics.cell.width * 0.7, metrics.cell.height / 2.)
        })
    }
}

#[gpui_kit::test]
fn a_program_shows_its_output_title_and_exit(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open(r"printf '\033]2;Title\007one\r\n\033[31mtwo\007'; exit 7", cx);
    terminal.wait_for("exit", cx, |view| view.exit_status().is_some());
    assert_eq!(terminal.text(cx), "one\ntwo");
    let events = terminal.events.borrow();
    let expected =
        [TerminalEvent::TitleChanged("Title".into()), TerminalEvent::Bell, TerminalEvent::Exited(ExitStatus::Code(7))];
    assert_eq!(*events, expected);
}

#[gpui_kit::test]
fn typed_keys_reach_the_program_and_are_echoed(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open("echo ready; exec cat", cx);
    terminal.wait_for_text("ready", cx);
    cx.simulate_input("héllo 日本");
    terminal.wait_for_text("héllo 日本", cx);
    cx.simulate_keystrokes("backspace enter");
    // The terminal driver echoes the line, and `cat` prints it once it is complete.
    terminal.wait_for_text("héllo 日\nhéllo 日", cx);
    cx.simulate_keystrokes("ctrl-d");
    terminal.wait_for("exit", cx, |view| view.exit_status().is_some_and(ExitStatus::success));
}

#[gpui_kit::test]
fn tab_goes_to_the_program_and_does_not_move_the_focus(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open("stty raw -echo; printf ready; exec cat -vt", cx);
    terminal.wait_for_text("ready", cx);
    cx.simulate_keystrokes("tab shift-tab");
    terminal.wait_for_text("ready^I^[[Z", cx);
}

#[gpui_kit::test]
fn the_program_learns_the_size_and_every_change_of_it(cx: &mut TestAppContext) {
    let script = "trap 'stty size' WINCH; stty size; while :; do sleep 0.02; done";
    let (terminal, cx) = Fixture::open(script, cx);
    let grid = |view: &mut TerminalView| format!("{} {}", view.screen.size().rows, view.screen.size().columns);
    terminal.wait_for("size", cx, |view| view.screen.frame().text().contains(&grid(view)));
    let before = terminal.view.update(cx, |view, _| view.screen.size());
    cx.simulate_resize(size(px(400.), px(300.)));
    terminal.wait_for("new size", cx, |view| {
        view.screen.size() != before && view.screen.frame().text().contains(&grid(view))
    });
}

#[gpui_kit::test]
fn composed_text_is_shown_at_the_cursor_and_sent_when_it_is_finished(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open("echo ready; exec cat", cx);
    terminal.wait_for_text("ready", cx);
    let compose = |text: &str, cx: &mut VisualTestContext| {
        terminal.view.update_in(cx, |view, window, cx| {
            view.replace_and_mark_text_in_range(None, text, None, window, cx);
        });
    };
    compose("に", cx);
    compose("にほ", cx);
    cx.run_until_parked();
    let (marked, start, end) = terminal.view.update_in(cx, |view, window, cx| {
        let bounds = |view: &mut TerminalView, range, window: &mut Window, cx: &mut Context<TerminalView>| {
            view.bounds_for_range(range, Bounds::default(), window, cx).unwrap()
        };
        let marked = view.marked_text_range(window, cx);
        (marked, bounds(view, 0..0, window, cx), bounds(view, 2..2, window, cx))
    });
    assert_eq!(marked, Some(0..2));
    let cursor = terminal.cell(0, 1, cx);
    assert!(start.top() < cursor.y && cursor.y < start.bottom() && start.left() < end.left());
    assert_eq!(terminal.text(cx), "ready", "the program has not been told yet");

    terminal.view.update_in(cx, |view, window, cx| view.replace_text_in_range(None, "日本", window, cx));
    terminal.wait_for_text("日本", cx);
    assert!(terminal.view.update_in(cx, |view, window, cx| view.marked_text_range(window, cx)).is_none());
}

#[gpui_kit::test]
fn a_selection_is_copied_and_the_clipboard_pasted(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open(r"printf '\033[?2004hhello world\r\n'; exec cat -v", cx);
    terminal.wait_for_text("hello world", cx);
    let (from, to) = (terminal.cell(6, 0, cx) - point(px(4.), px(0.)), terminal.cell(10, 0, cx));
    drag(from, to, 1, cx);
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some("world"));

    let word = terminal.cell(1, 0, cx);
    drag(word, word, 2, cx);
    cx.simulate_keystrokes("cmd-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some("hello"));

    cx.simulate_keystrokes("cmd-v enter");
    terminal.wait_for_text("^[[200~hello^[[201~", cx);
}

fn drag(from: Point<Pixels>, to: Point<Pixels>, click_count: usize, cx: &mut VisualTestContext) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    for click_count in 1..=click_count {
        cx.simulate_event(MouseDownEvent { button, position: from, modifiers, click_count, first_mouse: false });
        if from != to {
            cx.simulate_event(MouseMoveEvent { position: to, pressed_button: Some(button), modifiers });
        }
        cx.simulate_event(MouseUpEvent { button, position: to, modifiers, click_count });
    }
}

#[gpui_kit::test]
fn the_wheel_scrolls_back_and_typing_returns_to_the_end(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open("i=0; while [ $i -lt 200 ]; do echo line $i; i=$((i+1)); done; exec cat", cx);
    terminal.wait_for_text("line 199", cx);
    let position = terminal.cell(3, 3, cx);
    let delta = ScrollDelta::Lines(point(0., 10.));
    cx.simulate_event(ScrollEvent { position, delta, ..ScrollEvent::default() });
    assert!(!terminal.text(cx).contains("line 199"));
    cx.simulate_input("x");
    terminal.wait_for_text("line 199\nx", cx);
}

#[gpui_kit::test]
fn a_program_that_uses_the_mouse_is_told_about_it(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open(r"stty raw -echo; printf '\033[?1002h\033[?1006hready'; exec cat -v", cx);
    terminal.wait_for_text("ready", cx);
    let (from, to) = (terminal.cell(2, 1, cx), terminal.cell(4, 1, cx));
    drag(from, to, 1, cx);
    terminal.wait_for_text("^[[<0;3;2M^[[<32;5;2M^[[<0;5;2m", cx);
}

#[gpui_kit::test]
fn a_link_is_followed_with_the_command_key(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open("echo see https://example.com; exec cat", cx);
    terminal.wait_for_text("example.com", cx);
    let position = terminal.cell(8, 0, cx);
    cx.simulate_click(position, Modifiers::default());
    cx.simulate_click(position, Modifiers::command());
    let events = terminal.events.borrow();
    assert_eq!(*events, [TerminalEvent::LinkClicked("https://example.com".into())]);
}

#[gpui_kit::test]
fn a_program_hears_about_focus_and_appearance_when_it_asks(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open(r"stty raw -echo; printf '\033[?1004h\033[?2031hready'; exec cat -v", cx);
    terminal.wait_for_text("ready", cx);
    cx.deactivate_window();
    terminal.wait_for_text("^[[O", cx);
    cx.update(|window, _| window.activate_window());
    terminal.wait_for_text("^[[O^[[I", cx);
    let light = TerminalTheme::new(TerminalColors::light());
    terminal.view.update(cx, |view, cx| view.set_theme(light, cx));
    terminal.wait_for_text("^[[?997;2n", cx);
}

#[gpui_kit::test]
fn an_update_is_shown_when_it_is_finished_or_takes_too_long(cx: &mut TestAppContext) {
    let script = r"printf 'old'; read _; printf '\033[?2026h\rnew'; printf '\033]2;begun\007'; exec cat";
    let (terminal, cx) = Fixture::open(script, cx);
    terminal.wait_for_text("old", cx);
    cx.simulate_keystrokes("enter");
    terminal.wait_for("title", cx, |view| view.title().is_some());
    assert_eq!(terminal.text(cx), "old");
    cx.executor().advance_clock(output::LONGEST_UPDATE);
    terminal.wait_for_text("new", cx);
}

#[gpui_kit::test]
fn an_idle_terminal_does_not_draw(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open("echo ready; exec cat", cx);
    terminal.wait_for_text("ready", cx);
    cx.run_until_parked();
    let draws = Rc::new(RefCell::new(0));
    let counted = draws.clone();
    let _observation = cx.update(|_, cx| cx.observe(&terminal.view, move |_, _| *counted.borrow_mut() += 1));
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(*draws.borrow(), 0);
}

#[gpui_kit::test]
fn closing_the_window_ends_the_program(cx: &mut TestAppContext) {
    let (terminal, cx) = Fixture::open("echo pid $$; exec sleep 100", cx);
    terminal.wait_for("process id", cx, |view| view.screen.frame().text().contains("pid "));
    let pid: i32 = terminal.text(cx).trim_start_matches("pid ").trim().parse().unwrap();
    let pid = rustix::process::Pid::from_raw(pid).unwrap();
    assert!(rustix::process::test_kill_process(pid).is_ok());
    let window: AnyWindowHandle = cx.window_handle();
    drop(terminal);
    // The test platform keeps the active window, and with it the view, until another one is.
    cx.deactivate_window();
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    let start = Instant::now();
    while rustix::process::test_kill_process(pid).is_ok() {
        assert!(start.elapsed() < PATIENCE, "the program is still running");
        std::thread::sleep(Duration::from_millis(2));
    }
}
