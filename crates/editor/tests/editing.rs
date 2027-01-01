//! The editor as a person uses it: keys and clicks in, Markdown out.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ClipboardItem, Entity, EntityInputHandler as _, Focusable as _,
    TestAppContext, VisualTestContext, Window, component::Root, point, px, size, test::TestWindowExt as _,
};
use simbi_editor::{Editor, EditorEvent, EditorOptions};

/// As the app has it: `m:ss` or `h:mm:ss`.
fn is_time(target: &str) -> bool {
    let parts: Vec<_> = target.split(':').collect();
    let are_digits = parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    are_digits && (2..=3).contains(&parts.len()) && parts[1..].iter().all(|part| part.len() == 2)
}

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
                folder: "/notes/Old".into(),
                is_known_target: is_time,
                current_moment: Some(Rc::new(|_| Some("12:34".into()))),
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
        for key in keys.split_whitespace() {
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
fn the_insert_menu_puts_a_timestamp_into_the_text(cx: &mut TestAppContext) {
    let page = Page::open("- Budget\n", cx);
    page.press("end", cx);
    page.type_text(" /time", cx);
    page.press("enter", cx);
    page.type_text(" approved", cx);
    assert_eq!(page.markdown(cx), "- Budget [[12:34]] approved\n");
    page.press("home", cx);
    page.type_text("/", cx);
    page.press("enter", cx);
    assert_eq!(page.markdown(cx), "- [[12:34]]Budget [[12:34]] approved\n");
    page.press("cmd-z", cx);
    assert_eq!(page.markdown(cx), "- Budget [[12:34]] approved\n");
    page.press("cmd-shift-z", cx);
    page.events.borrow_mut().clear();
    page.click(75., 30., cx);
    assert_eq!(*page.events.borrow(), [EditorEvent::TargetClicked("12:34".into())]);
}

#[gpui_kit::test]
fn a_timestamp_typed_by_hand_is_one_at_once(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("[[1:02]] and [[someone]]", cx);
    assert_eq!(page.markdown(cx).trim_end(), "[[1:02]] and [[someone]\\]");
    page.events.borrow_mut().clear();
    page.click(40., 30., cx);
    assert_eq!(*page.events.borrow(), [EditorEvent::TargetClicked("1:02".into())]);
}

#[gpui_kit::test]
fn a_timestamp_is_one_in_whatever_order_it_is_typed(cx: &mut TestAppContext) {
    // What is typed, the keys that are pressed then, and what is typed after that.
    for (first, keys, then, expected) in [
        ("at [[]]", "left left", "12:34!", "at [[12:34]]!"),
        ("at [[]] on", "left left left left left", "1:02:33", "at [[1:02:33]] on"),
        ("at 12:34]]", "left left left left left left left", "[[", "at [[12:34]]"),
        ("at [[12:345]]", "left left backspace", "!", "at [[12:34]]!"),
        ("at [[12:3]]", "left left", "4", "at [[12:34]]"),
        ("at [[12:34]]", "backspace", "5, or", "at [[12:35]], or"),
        ("at [[12:34]]", "left backspace", "4", "at [[12:44]]"),
        ("at [[1:02]]", "", ":33 or", "at [[1:02:33]] or"),
        ("at [[12:34]]", "", "5", "at [[12:34]]5"),
        ("**at** [[12:34|noon]]", "", "!", "**at** [[12:34|noon]]!"),
        ("at [[12:34|]]", "", "!", "at [[12:34|]]!"),
    ] {
        let page = Page::open("", cx);
        page.type_text(first, cx);
        page.press(keys, cx);
        page.type_text(then, cx);
        assert_eq!(page.markdown(cx).trim_end(), expected, "{first} {keys} {then}");
    }
}

#[gpui_kit::test]
fn a_timestamp_in_code_is_only_text(cx: &mut TestAppContext) {
    for code in ["at `[[12:34]]` on", "```\n[[12:34]]\n```"] {
        let page = Page::open(&format!("{code}\n"), cx);
        page.press("right right right right x backspace", cx);
        assert_eq!(page.markdown(cx).trim_end(), code);
    }
}

#[gpui_kit::test]
fn a_pasted_timestamp_is_one_and_undo_takes_it_back(cx: &mut TestAppContext) {
    let page = Page::open("at\n", cx);
    page.press("end", cx);
    page.type_text(" ", cx);
    cx.write_to_clipboard(ClipboardItem::new_string("[[12:34]\\]".into()));
    page.press("cmd-v", cx);
    assert_eq!(page.markdown(cx), "at [[12:34]]\n");
    page.press("cmd-z cmd-z", cx);
    assert!(!page.markdown(cx).contains("12:34"), "{}", page.markdown(cx));
    page.press("cmd-shift-z cmd-shift-z", cx);
    assert_eq!(page.markdown(cx), "at [[12:34]]\n");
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
fn the_page_goes_to_the_end_of_a_long_text_with_the_caret(cx: &mut TestAppContext) {
    let table: String = (1..=300).map(|row| format!("| row {row} |\n")).collect();
    let paragraphs: String = (1..=300).map(|line| format!("{}\n\n", "word ".repeat(line))).collect();
    for text in [format!("| a |\n| --- |\n{table}"), paragraphs] {
        let page = Page::open(&text, cx);
        page.press("cmd-down", cx);
        for _ in 0..4 {
            page.draw(cx);
        }
        // What is in the middle of the page now is near the end of the text.
        page.click(300., 300., cx);
        page.type_text("!", cx);
        let markdown = page.markdown(cx);
        let changed = markdown.find('!').expect("there is text in the middle");
        assert!(changed > markdown.len() * 9 / 10, "{changed} of {} was clicked", markdown.len());
    }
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
fn text_composed_next_to_an_image_leaves_the_image_alone(cx: &mut TestAppContext) {
    for block in ["![A plan](files/plan.png)", "---"] {
        let page = Page::open(&format!("{block}\n\nWords\n"), cx);
        let editor = page.editor.clone();
        page.with_window(cx, |window, cx| {
            editor.update(cx, |editor, cx| {
                for composed in ["ㅎ", "하", "한"] {
                    editor.replace_and_mark_text_in_range(None, composed, None, window, cx);
                }
                editor.replace_text_in_range(None, "한", window, cx);
            });
        });
        assert_eq!(page.markdown(cx), format!("{block}\n\n한\n\nWords\n"));
        page.press("cmd-z cmd-z", cx);
        assert_eq!(page.markdown(cx), format!("{block}\n\nWords\n"));
    }
}

#[gpui_kit::test]
fn composed_text_replaces_what_is_selected(cx: &mut TestAppContext) {
    let page = Page::open("some words\n\nand more\n", cx);
    let editor = page.editor.clone();
    page.press("cmd-a", cx);
    page.with_window(cx, |window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_and_mark_text_in_range(None, "하", None, window, cx);
            editor.replace_text_in_range(None, "한", window, cx);
        });
    });
    assert_eq!(page.markdown(cx).trim_end(), "한");
    page.press("cmd-z cmd-z", cx);
    assert_eq!(page.markdown(cx), "some words\n\nand more\n");
}

#[gpui_kit::test]
fn deleting_forward_at_the_end_of_a_block_pulls_the_next_one_up(cx: &mut TestAppContext) {
    for key in ["delete", "alt-delete", "ctrl-k"] {
        let page = Page::open("hello\n\nworld\n", cx);
        page.press("end", cx);
        page.press(key, cx);
        assert_eq!(page.markdown(cx), "helloworld\n", "{key}");
    }
}

#[gpui_kit::test]
fn the_insert_menu_closes_when_the_caret_leaves_it(cx: &mut TestAppContext) {
    for (keys, after) in [("cmd-a", ""), ("cmd-down", "some words /\n\nx\n")] {
        let page = Page::open("some words\n\nx\n", cx);
        page.press("end", cx);
        page.type_text(" /", cx);
        page.press(keys, cx);
        page.press("enter", cx);
        assert_eq!(page.markdown(cx), after, "{keys}");
    }
}

#[gpui_kit::test]
fn a_moved_note_keeps_its_images_even_when_changes_are_undone(cx: &mut TestAppContext) {
    let note = "![A plan](files/plan.png)\n\nWords and [a file](files/plan.pdf)\n";
    let page = Page::open(note, cx);
    page.press("cmd-down", cx);
    page.type_text(" and more", cx);
    page.editor.update(cx, |editor, cx| editor.set_folder("/notes/New".into(), cx));
    assert_eq!(page.markdown(cx), note.replace(".pdf)", ".pdf) and more"));
    page.press("cmd-z", cx);
    assert_eq!(page.markdown(cx), note);
}

#[gpui_kit::test]
fn a_form_stays_with_its_equation_when_the_file_changes(cx: &mut TestAppContext) {
    for (outside, after) in [("First\n\n$x$ is it\n", "First\n\n$z$ is it\n"), ("Words only\n", "Words only\n")] {
        let page = Page::open("$x$ is it\n", cx);
        page.click(44., 32., cx);
        page.press("cmd-a", cx);
        page.type_text("z", cx);
        page.editor.update(cx, |editor, cx| editor.set_markdown(outside, cx));
        page.press("enter", cx);
        assert_eq!(page.markdown(cx), after);
    }
}

#[gpui_kit::test]
fn an_image_is_cut_like_text(cx: &mut TestAppContext) {
    let page = Page::open("![A plan](files/plan.png)\n\nWords\n", cx);
    page.press("cmd-x", cx);
    assert_eq!(page.markdown(cx), "Words\n");
    page.press("cmd-down enter cmd-v", cx);
    assert_eq!(page.markdown(cx), "Words\n\n![A plan](files/plan.png)\n");
}

#[gpui_kit::test]
fn a_space_at_the_end_of_a_line_is_not_written_into_the_file(cx: &mut TestAppContext) {
    for block in ["one", "- one", "# one", "| a | b |\n| --- | --- |\n| 1 | 2 |"] {
        let page = Page::open(&format!("{block}\n"), cx);
        page.press("cmd-down", cx);
        page.type_text(" ", cx);
        assert_eq!(page.markdown(cx), format!("{block}\n"));
    }
    let page = Page::open("one\n", cx);
    page.press("cmd-down", cx);
    page.type_text(" two", cx);
    assert_eq!(page.markdown(cx), "one two\n");
}

#[gpui_kit::test]
fn a_screen_reader_gets_the_whole_text(cx: &mut TestAppContext) {
    let page = Page::open("# Plan\n\n- [ ] Call Sam\n\n![A map](map.png)\n", cx);
    VisualTestContext::from_window(page.window, cx).simulate_accessibility_activation();
    page.type_text("My ", cx);
    page.draw(cx);
    let mut tree = String::new();
    page.with_window(cx, |window, _| tree = window.debug_a11y_tree_json().expect("there is a tree"));
    for text in ["My Plan\\n", "Call Sam\\n", "A map"] {
        assert!(tree.contains(text), "{text} is missing in {tree}");
    }
}
