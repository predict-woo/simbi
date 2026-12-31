//! The editor as a person uses it: keys and clicks in, Markdown out.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, EntityInputHandler as _, Focusable as _, TestAppContext, Window,
    component::Root, point, px, size, test::TestWindowExt as _,
};
use simbi_editor::{Editor, EditorEvent, EditorOptions};

struct Page {
    window: AnyWindowHandle,
    editor: Entity<Editor>,
    events: Rc<RefCell<Vec<EditorEvent>>>,
}

impl Page {
    fn open(markdown: &str, cx: &mut TestAppContext) -> Self {
        cx.update(|cx| {
            gpui_kit::init(cx);
            simbi_editor::init(cx);
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut editor = None;
        let window = cx.open_window(size(px(800.), px(600.)), |window, cx| {
            let options = EditorOptions {
                is_known_target: |target| target.contains(':'),
                has_variables: true,
                ..EditorOptions::default()
            };
            let view = cx.new(|cx| Editor::new(markdown, options, window, cx));
            let log = events.clone();
            cx.subscribe(&view, move |_, _, event: &EditorEvent, _| log.borrow_mut().push(event.clone())).detach();
            window.focus(&view.focus_handle(cx), cx);
            editor = Some(view.clone());
            Root::new(view, window, cx)
        });
        let page = Self { window: window.into(), editor: editor.expect("the window was built"), events };
        page.draw(cx);
        page
    }

    fn draw(&self, cx: &mut TestAppContext) {
        self.with_window(cx, |window, cx| window.render_frame(cx));
    }

    fn with_window(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.window, |_, window, cx| act(window, cx)).expect("the window is open");
        cx.run_until_parked();
    }

    fn press(&self, keys: &str, cx: &mut TestAppContext) {
        for key in keys.split(' ') {
            self.with_window(cx, |window, cx| window.press(key, cx));
        }
    }

    fn type_text(&self, text: &str, cx: &mut TestAppContext) {
        // One character at a time, as a keyboard does.
        for character in text.chars() {
            self.with_window(cx, |window, cx| window.input(&character.to_string(), cx));
        }
    }

    fn click(&self, x: f32, y: f32, cx: &mut TestAppContext) {
        self.with_window(cx, |window, cx| window.click_at("markdown-editor", point(px(x), px(y)), cx));
    }

    fn markdown(&self, cx: &mut TestAppContext) -> String {
        self.editor.update(cx, |editor, _| editor.markdown().to_owned())
    }
}

#[gpui_kit::test]
fn markdown_typed_by_hand_becomes_formatting(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("# Plan", cx);
    page.press("enter", cx);
    page.type_text("- **ship** it", cx);
    page.press("enter tab", cx);
    page.type_text("today", cx);
    assert_eq!(page.markdown(cx).trim_end(), "# Plan\n\n- **ship** it\n    - today");
}

#[gpui_kit::test]
fn enter_on_an_empty_item_leaves_the_list(cx: &mut TestAppContext) {
    let page = Page::open("- one\n", cx);
    page.press("cmd-down enter enter", cx);
    page.type_text("after", cx);
    assert_eq!(page.markdown(cx).trim_end(), "- one\n\nafter");
}

#[gpui_kit::test]
fn typing_replaces_the_selection_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let page = Page::open("keep this word\n", cx);
    page.press("cmd-down alt-shift-left", cx);
    page.type_text("line", cx);
    assert_eq!(page.markdown(cx), "keep this line\n");
    page.press("cmd-z", cx);
    assert_eq!(page.markdown(cx), "keep this word\n");
}

#[gpui_kit::test]
fn an_edit_leaves_the_rest_of_the_file_as_it_was_written(cx: &mut TestAppContext) {
    let untouched = "* star bullet\n* another\n\nSetext\n======\n\n<!-- a comment -->\n";
    let page = Page::open(&format!("first\n\n{untouched}"), cx);
    page.type_text("My ", cx);
    assert_eq!(page.markdown(cx), format!("My first\n\n{untouched}"));
}

#[gpui_kit::test]
fn copied_text_pastes_with_its_formatting(cx: &mut TestAppContext) {
    let page = Page::open("a **bold** word\n", cx);
    page.press("cmd-a cmd-c cmd-down enter cmd-v", cx);
    assert_eq!(page.markdown(cx).trim_end(), "a **bold** word\n\na **bold** word");
}

#[gpui_kit::test]
fn the_link_form_links_the_selected_text(cx: &mut TestAppContext) {
    let page = Page::open("see the plan\n", cx);
    page.press("cmd-down alt-shift-left cmd-k", cx);
    page.type_text("getsimbi.app", cx);
    page.press("enter", cx);
    assert_eq!(page.markdown(cx), "see the [plan](https://getsimbi.app)\n");
    // The keyboard is back in the text, at its end.
    page.type_text("!", cx);
    assert!(page.markdown(cx).trim_end().ends_with('!'));
}

#[gpui_kit::test]
fn escape_closes_the_link_form_without_a_change(cx: &mut TestAppContext) {
    let page = Page::open("see the plan\n", cx);
    page.press("cmd-down alt-shift-left cmd-k", cx);
    page.type_text("getsimbi.app", cx);
    page.press("escape", cx);
    assert_eq!(page.markdown(cx), "see the plan\n");
    page.type_text("notes", cx);
    assert_eq!(page.markdown(cx), "see the notes\n");
}

#[gpui_kit::test]
fn the_insert_menu_puts_a_block_where_the_slash_was(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("/tab", cx);
    page.press("enter", cx);
    page.type_text("Owner", cx);
    page.press("tab", cx);
    page.type_text("Task", cx);
    let markdown = page.markdown(cx);
    assert!(markdown.starts_with("| Owner | Task |"), "{markdown}");
    // A cell has no room for blocks, so a slash is only a slash there.
    page.type_text(" /h", cx);
    page.press("escape", cx);
    assert!(page.markdown(cx).contains("Task /h"));
}

#[gpui_kit::test]
fn an_equation_is_typed_or_inserted_and_changed_in_a_form(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("$x^2$ and /equ", cx);
    page.press("enter", cx);
    page.type_text("y", cx);
    page.press("enter", cx);
    assert_eq!(page.markdown(cx).trim_end(), "$x^2$ and $y$");

    page.click(44., 32., cx);
    page.press("cmd-a", cx);
    page.type_text("z^3", cx);
    page.press("enter", cx);
    assert_eq!(page.markdown(cx).trim_end(), "$z^3$ and $y$");

    page.click(44., 32., cx);
    page.press("cmd-a backspace enter", cx);
    assert_eq!(page.markdown(cx).trim(), "and $y$");
}

#[gpui_kit::test]
fn an_equation_on_its_own_line_stays_there_when_it_changes(cx: &mut TestAppContext) {
    let page = Page::open("$$\nx\n$$\n", cx);
    page.click(400., 40., cx);
    page.type_text(" + 1", cx);
    page.press("enter", cx);
    assert_eq!(page.markdown(cx), "$$\nx + 1\n$$\n");

    page.press("cmd-down enter", cx);
    page.type_text("$$", cx);
    page.press("enter", cx);
    page.type_text("y", cx);
    page.press("enter", cx);
    assert_eq!(page.markdown(cx).trim_end(), "$$\nx + 1\n$$\n\n$$\ny\n$$");
}

#[gpui_kit::test]
fn text_from_outside_keeps_the_caret_in_its_paragraph(cx: &mut TestAppContext) {
    let page = Page::open("one\n\ntwo\n", cx);
    page.press("cmd-down", cx);
    page.editor.update(cx, |editor, cx| editor.set_markdown("zero\n\none\n\ntwo\n", cx));
    page.draw(cx);
    page.type_text("!", cx);
    assert_eq!(page.markdown(cx), "zero\n\none\n\ntwo!\n");
}

#[gpui_kit::test]
fn a_read_only_text_does_not_change(cx: &mut TestAppContext) {
    let page = Page::open("- [ ] task\n", cx);
    page.editor.update(cx, |editor, cx| editor.set_read_only(true, cx));
    page.draw(cx);
    page.type_text("x", cx);
    page.press("enter backspace cmd-b cmd-enter", cx);
    assert_eq!(page.markdown(cx), "- [ ] task\n");
    assert!(page.events.borrow().is_empty());
}

#[gpui_kit::test]
fn a_known_target_reports_its_click(cx: &mut TestAppContext) {
    let page = Page::open("[[12:34]] and [[someone]]\n", cx);
    page.click(45., 30., cx);
    assert_eq!(*page.events.borrow(), [EditorEvent::TargetClicked("12:34".into())]);
}

#[gpui_kit::test]
fn a_task_is_checked_off_with_a_click_or_a_key(cx: &mut TestAppContext) {
    let page = Page::open("- [ ] task\n", cx);
    page.click(48., 32., cx);
    assert_eq!(page.markdown(cx), "- [x] task\n");
    page.press("cmd-enter", cx);
    assert_eq!(page.markdown(cx), "- [ ] task\n");
}

#[gpui_kit::test]
fn a_click_below_the_text_starts_a_paragraph_after_a_table(cx: &mut TestAppContext) {
    let page = Page::open("| a |\n| --- |\n| b |\n", cx);
    page.click(300., 500., cx);
    page.type_text("after", cx);
    assert_eq!(page.markdown(cx).trim_end(), "| a |\n| --- |\n| b |\n\nafter");
}

#[gpui_kit::test]
fn an_input_method_composes_in_place(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    let editor = page.editor.clone();
    page.with_window(cx, |window, cx| {
        editor.update(cx, |editor, cx| {
            for composed in ["ㅎ", "하", "한"] {
                editor.replace_and_mark_text_in_range(None, composed, None, window, cx);
            }
            editor.replace_text_in_range(None, "한", window, cx);
            editor.replace_text_in_range(None, "글", window, cx);
        });
    });
    assert_eq!(page.markdown(cx).trim_end(), "한글");
}

#[gpui_kit::test]
fn a_moved_note_keeps_its_relative_images_and_unsaved_words(cx: &mut TestAppContext) {
    let page = Page::open("![A plan](files/plan.png)\n\nWords\n", cx);
    page.press("cmd-down", cx);
    page.type_text(" and more", cx);
    page.editor.update(cx, |editor, cx| editor.set_folder("/elsewhere".into(), cx));
    assert_eq!(page.markdown(cx), "![A plan](files/plan.png)\n\nWords and more\n");
}
