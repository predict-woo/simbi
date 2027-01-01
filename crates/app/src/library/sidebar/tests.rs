use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle, point, px,
    size,
};

use super::*;
use crate::testing::TestApp;

/// The list of notes in a window of its own.
struct List {
    app: TestApp,
    window: WindowHandle<Sidebar>,
}

impl List {
    /// Shows `notes`, with "Work" unfolded.
    fn with_notes(notes: &[&str], cx: &mut TestAppContext) -> Self {
        let app = TestApp::start(cx);
        app.add_notes(notes, cx);
        cx.update(crate::library::init);
        let library = app.simbi.library.clone();
        let window = cx.open_window(size(px(240.), px(500.)), |window, cx| {
            let mut sidebar = Sidebar::new(library, cx);
            sidebar.reveal(&sidebar.library.read(cx).home().root().join("Work/X"), cx);
            window.focus(&sidebar.focus, cx);
            sidebar
        });
        window.update(cx, |_, window, _| window.activate_window()).unwrap();
        let list = Self { app, window };
        list.draw(cx);
        list
    }

    fn draw(&self, cx: &mut TestAppContext) {
        self.app.settle(cx);
        cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx)).unwrap();
    }

    /// The middle of a row, as a place in the window.
    fn place(&self, name: &str, cx: &mut TestAppContext) -> Point<Pixels> {
        let place = |list: &Sidebar| {
            let row = list.rows.iter().position(|row| row.name == name).unwrap();
            let scroll = list.scroll.0.borrow();
            let height = scroll.last_item_size.unwrap().contents.height / list.rows.len() as f32;
            scroll.base_handle.bounds().origin + point(px(80.), height * (row as f32 + 0.5))
        };
        self.window.read_with(cx, |list, _| place(list)).unwrap()
    }

    fn click(&self, name: &str, modifiers: Modifiers, cx: &mut TestAppContext) {
        let place = self.place(name, cx);
        self.click_at(place, modifiers, cx);
    }

    fn click_at(&self, place: Point<Pixels>, modifiers: Modifiers, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window.into(), cx).simulate_click(place, modifiers);
        self.draw(cx);
    }

    fn press(&self, keys: &str, cx: &mut TestAppContext) {
        cx.simulate_keystrokes(self.window.into(), keys);
        self.draw(cx);
    }

    fn selected(&self, cx: &mut TestAppContext) -> String {
        let names =
            |list: &Sidebar| list.selection.rows(&list.rows).map(|row| &*row.name).collect::<Vec<_>>().join(" ");
        self.window.read_with(cx, |list, _| names(list)).unwrap()
    }

    fn open(&self, cx: &mut TestAppContext) -> Option<String> {
        let library = &self.app.simbi.library;
        library.read_with(cx, |library, _| library.open_node().map(|node| node.name.to_string()))
    }
}

const NOTES: [&str; 6] = ["A", "B", "C", "D", "Work/X", "Work/Y"];

#[gpui_kit::test]
fn clicks_select_as_in_the_finder(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    list.click("A", Modifiers::default(), cx);
    assert_eq!((list.selected(cx), list.open(cx)), ("A".into(), Some("A".into())));
    list.click("C", Modifiers::command(), cx);
    list.click("X", Modifiers::shift(), cx);
    assert_eq!(list.selected(cx), "A C D Work X");
    assert_eq!(list.open(cx), Some("A".into()), "only a plain click opens a note");
    list.click("D", Modifiers::command(), cx);
    assert_eq!(list.selected(cx), "A C Work X");
    list.click("C", Modifiers::default(), cx);
    assert_eq!((list.selected(cx), list.open(cx)), ("C".into(), Some("C".into())));
}

#[gpui_kit::test]
fn a_click_below_the_last_item_lets_go_of_everything(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    list.click("A", Modifiers::default(), cx);
    list.click_at(point(px(100.), px(450.)), Modifiers::default(), cx);
    assert_eq!((list.selected(cx), list.open(cx)), (String::new(), Some("A".into())));
}

#[gpui_kit::test]
fn keys_select_as_in_the_finder(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    list.press("down down", cx);
    assert_eq!((list.selected(cx), list.open(cx)), ("B".into(), Some("B".into())));
    list.press("shift-down shift-down", cx);
    assert_eq!((list.selected(cx), list.open(cx)), ("B C D".into(), Some("B".into())));
    list.press("shift-up shift-up shift-up", cx);
    assert_eq!(list.selected(cx), "A B");
    list.press("cmd-a", cx);
    assert_eq!(list.selected(cx), "A B C D Work X Y");
    list.press("left", cx);
    assert_eq!(list.selected(cx), "A B C D Work", "what is folded away isn't selected");
    list.press("down", cx);
    assert_eq!(list.selected(cx), "Work");
}

#[gpui_kit::test]
fn a_right_click_or_a_drag_takes_the_selection_or_only_what_it_is_on(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    list.click("A", Modifiers::default(), cx);
    list.click("B", Modifiers::command(), cx);
    let pick_up = |name: &str, cx: &mut TestAppContext| {
        list.window.update(cx, |list, _, cx| {
            let item = list.rows.iter().find(|row| row.name == name).unwrap().id;
            list.select_for(item, cx);
        })
    };
    pick_up("B", cx).unwrap();
    assert_eq!(list.selected(cx), "A B");
    pick_up("D", cx).unwrap();
    assert_eq!(list.selected(cx), "D");
}

#[gpui_kit::test]
fn dragged_items_go_by_the_name_of_the_one_that_was_grabbed(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    list.click("A", Modifiers::default(), cx);
    list.click("B", Modifiers::command(), cx);
    let pick_up = |name: &str, cx: &mut TestAppContext| {
        let pick_up = |list: &mut Sidebar, cx: &mut Context<Sidebar>| {
            let item = list.rows.iter().find(|row| row.name == name).unwrap().id;
            list.pick_up(item, cx)
        };
        list.window.update(cx, |list, _, cx| pick_up(list, cx)).unwrap()
    };
    assert_eq!(pick_up("B", cx), ("B".into(), 2));
    assert_eq!(pick_up("D", cx), ("D".into(), 1));

    // A note in a selected folder is only a part of that folder.
    list.click("Work", Modifiers::default(), cx);
    list.click("Work", Modifiers::default(), cx);
    list.click("X", Modifiers::command(), cx);
    list.click("A", Modifiers::command(), cx);
    assert_eq!(pick_up("X", cx), ("Work".into(), 2));
}

#[gpui_kit::test]
fn items_stay_selected_wherever_they_are_dragged(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    list.click("A", Modifiers::default(), cx);
    list.click("C", Modifiers::command(), cx);
    let (from, to) = (list.place("C", cx), list.place("Work", cx));
    cx.update_window(list.window.into(), |_, window, cx| window.drag(from, to, cx)).unwrap();
    list.draw(cx);
    assert!(list.app.path("Work/A").exists() && list.app.path("Work/C").exists());
    assert_eq!((list.selected(cx), list.open(cx)), ("A C".into(), Some("A".into())));
}

#[gpui_kit::test]
fn escape_leaves_dragged_items_where_they_were(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    let (from, to) = (list.place("C", cx), list.place("Work", cx));
    let held = Some(MouseButton::Left);
    let mut mouse = VisualTestContext::from_window(list.window.into(), cx);
    mouse.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    mouse.simulate_mouse_move(from + point(px(0.), px(10.)), held, Modifiers::default());
    mouse.simulate_mouse_move(to, held, Modifiers::default());
    assert!(mouse.update(|_, cx| cx.has_active_drag()));
    list.press("escape", cx);
    // The pointer only counts again once it moves after a key.
    mouse.simulate_mouse_move(to + point(px(1.), px(0.)), held, Modifiers::default());
    mouse.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    list.draw(cx);
    assert!(list.app.path("C").exists() && !list.app.path("Work/C").exists());
}

#[gpui_kit::test]
fn keys_belong_to_the_name_while_it_is_edited(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    list.click("B", Modifiers::default(), cx);
    list.press("enter", cx);
    cx.simulate_input(list.window.into(), "Kilo");
    list.press("up down shift-down left cmd-a cmd-backspace", cx);
    assert_eq!((list.selected(cx), list.app.path("B").exists()), ("B".into(), true));
    cx.simulate_input(list.window.into(), "Lima");
    list.press("enter", cx);
    assert!(list.app.path("Lima").exists() && !list.app.path("B").exists());

    // And then to the list again, where it has another place now.
    list.press("down", cx);
    assert_eq!(list.selected(cx), "Work");
}

#[gpui_kit::test]
fn a_new_folder_around_items_asks_for_its_name(cx: &mut TestAppContext) {
    let list = List::with_notes(&NOTES, cx);
    let items = ["B", "D"].map(|item| list.app.path(item));
    list.window.update(cx, |sidebar, window, cx| sidebar.gather(&items, window, cx)).unwrap();
    list.draw(cx);
    cx.simulate_input(list.window.into(), "Greek");
    list.press("enter", cx);
    assert!(list.app.path("Greek/B").exists() && list.app.path("Greek/D").exists());
}
