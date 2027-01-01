//! The page as a person uses it: keys and clicks in, Markdown out.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, ClipboardItem, Entity, EntityInputHandler as _, Focusable as _,
    Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, Window, point, px, size,
};

use super::{MarkdownPage, PageEvent};
use crate::editor::mention::LinkTarget;
use crate::editor::menus::SLASH_ITEMS;
use crate::editor::view::Editor;
use crate::layout::Layout;
use crate::markdown::losses;
use crate::model::BlockKind;
use crate::options::PageOptions;

/// As the app has it: `m:ss` or `h:mm:ss`.
fn is_time(target: &str) -> bool {
    let parts: Vec<_> = target.split(':').collect();
    let are_digits = parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    are_digits && (2..=3).contains(&parts.len()) && parts[1..].iter().all(|part| part.len() == 2)
}

fn other_note(title: &str) -> LinkTarget {
    LinkTarget { title: title.into(), place: "Work".into(), file: format!("/notes/{title}/note.md").into() }
}

/// What stands for an equation or a picture in the text around it.
const OBJECT: &str = "\u{fffc}";

struct Page {
    window: AnyWindowHandle,
    page: Entity<MarkdownPage>,
    events: Rc<RefCell<Vec<PageEvent>>>,
}

impl Page {
    fn open(markdown: &str, cx: &mut TestAppContext) -> Self {
        let options = PageOptions {
            is_known_target: is_time,
            current_moment: Some(Rc::new(|_| Some("12:34".into()))),
            link_targets: Some(Rc::new(|_| ["Budget", "Launch planning"].map(other_note).into())),
            has_variables: true,
            ..PageOptions::default()
        };
        Self::open_with(markdown, options, cx)
    }

    fn open_with(markdown: &str, options: PageOptions, cx: &mut TestAppContext) -> Self {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(std::env::temp_dir().join("simbi-editor-tests"), cx);
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut page = None;
        let window = cx.open_window(size(px(800.), px(600.)), |window, cx| {
            let view = cx.new(|cx| MarkdownPage::new(markdown, "/notes/Old".into(), options, window, cx));
            let log = events.clone();
            cx.subscribe(&view, move |_, _, event: &PageEvent, _| log.borrow_mut().push(event.clone())).detach();
            window.activate_window();
            window.focus(&view.focus_handle(cx), cx);
            page = Some(view.clone());
            gpui_base::Root::new(view, window, cx)
        });
        let page = Self { window: window.into(), page: page.expect("the window was built"), events };
        // The second frame knows how wide the page is.
        page.next_frame(cx);
        page
    }

    fn visual(&self, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.window, cx)
    }

    fn with_editor(
        &self,
        cx: &mut TestAppContext,
        act: impl FnOnce(&mut Editor, &mut Window, &mut gpui::Context<Editor>),
    ) {
        let editor = self.page.read_with(cx, |page, _| page.editor.clone());
        cx.update_window(self.window, |_, window, cx| editor.update(cx, |editor, cx| act(editor, window, cx)))
            .expect("the window is open");
        cx.run_until_parked();
    }

    fn next_frame(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, _| window.refresh()).expect("the window is open");
        cx.run_until_parked();
    }

    /// An equation's editor opens where the equation is drawn. Tests have no frames that come by
    /// themselves.
    fn wait_for_equation(&self, cx: &mut TestAppContext) {
        self.next_frame(cx);
        self.with_editor(cx, |editor, window, cx| editor.focus_equation_field(0, window, cx));
    }

    fn layout(&self, cx: &mut TestAppContext) -> Layout {
        self.page.read_with(cx, |page, cx| page.layout(cx))
    }

    fn press(&self, keys: &str, cx: &mut TestAppContext) {
        self.visual(cx).simulate_keystrokes(keys);
    }

    /// One character at a time, as a keyboard does.
    fn type_text(&self, text: &str, cx: &mut TestAppContext) {
        self.visual(cx).simulate_input(text);
    }

    fn click(&self, at: Point<Pixels>, cx: &mut TestAppContext) {
        let mut cx = self.visual(cx);
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.simulate_click(at, Modifiers::none());
    }

    /// Clicks the middle of the first place that says `text`.
    fn click_on(&self, text: &str, cx: &mut TestAppContext) {
        let at = self.drawn(text, cx).center();
        self.click(at, cx);
    }

    /// Drags the paragraph that says `text` by its handle, `down` from where it is.
    fn drag_paragraph(&self, text: &str, down: f32, cx: &mut TestAppContext) {
        let drawn = self.drawn(text, cx);
        let grip = point(drawn.left() - px(12.), drawn.center().y);
        let mut cx = self.visual(cx);
        cx.simulate_mouse_move(drawn.center(), None, Modifiers::none());
        cx.simulate_mouse_move(grip, None, Modifiers::none());
        cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::none());
        for step in 1..=10 {
            let at = point(grip.x, grip.y + px(down * step as f32 / 10.));
            cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        }
        cx.simulate_mouse_up(point(grip.x, grip.y + px(down)), MouseButton::Left, Modifiers::none());
    }

    /// Clicks what stands just left of `text`, such as its checkbox.
    fn click_before(&self, text: &str, cx: &mut TestAppContext) {
        let text = self.drawn(text, cx);
        self.click(point(text.left() - px(16.), text.center().y), cx);
    }

    fn drawn(&self, text: &str, cx: &mut TestAppContext) -> Bounds<Pixels> {
        let mut bounds = None;
        self.with_editor(cx, |editor, _, _| {
            bounds = editor.core.units().iter().find_map(|unit| {
                let at = editor.core.text_of(unit.id)?.text.find(text)?;
                let drawn = editor.cache.borrow().get(&unit.id)?.rects_for(at..at + text.len());
                drawn.first().copied()
            });
        });
        bounds.expect("the text is on screen")
    }

    fn markdown(&self, cx: &mut TestAppContext) -> String {
        self.page.update(cx, |page, cx| page.markdown(cx).to_owned())
    }
}

#[gpui::test]
fn markdown_typed_by_hand_becomes_formatting(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("# Plan", cx);
    page.press("enter", cx);
    page.type_text("- **ship** it", cx);
    page.press("enter tab", cx);
    page.type_text("today", cx);
    assert_eq!(page.markdown(cx).trim_end(), "# Plan\n\n- **ship** it\n    - today");
}

#[gpui::test]
fn enter_on_an_empty_item_leaves_the_list(cx: &mut TestAppContext) {
    let page = Page::open("- one\n", cx);
    page.press("cmd-down enter enter", cx);
    page.type_text("after", cx);
    assert_eq!(page.markdown(cx).trim_end(), "- one\n\nafter");
}

#[gpui::test]
fn typing_replaces_the_selection_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let page = Page::open("keep this word\n", cx);
    page.press("cmd-down alt-shift-left", cx);
    page.type_text("line", cx);
    assert_eq!(page.markdown(cx), "keep this line\n");
    page.press("cmd-z", cx);
    assert_eq!(page.markdown(cx), "keep this word\n");
}

#[gpui::test]
fn an_edit_leaves_the_rest_of_the_file_as_it_was_written(cx: &mut TestAppContext) {
    let untouched = "* star bullet\n* another\n\nSetext\n======\n\n<!-- a comment -->\n";
    let page = Page::open(&format!("first\n\n{untouched}"), cx);
    page.type_text("My ", cx);
    assert_eq!(page.markdown(cx), format!("My first\n\n{untouched}"));
}

#[gpui::test]
fn copied_text_pastes_with_its_formatting(cx: &mut TestAppContext) {
    let page = Page::open("a **bold** word\n", cx);
    page.press("cmd-a cmd-c cmd-down enter cmd-v", cx);
    assert_eq!(page.markdown(cx).trim_end(), "a **bold** word\n\na **bold** word");
}

#[gpui::test]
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

#[gpui::test]
fn escape_closes_the_link_form_without_a_change(cx: &mut TestAppContext) {
    let page = Page::open("see the plan\n", cx);
    page.press("cmd-down alt-shift-left cmd-k", cx);
    page.type_text("getsimbi.app", cx);
    page.press("escape", cx);
    assert_eq!(page.markdown(cx), "see the plan\n");
    page.type_text("notes", cx);
    assert_eq!(page.markdown(cx), "see the notes\n");
}

#[gpui::test]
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

#[gpui::test]
fn an_equation_is_typed_or_inserted_and_changed_in_its_editor(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("$x^2$ and /equ", cx);
    page.press("enter", cx);
    page.wait_for_equation(cx);
    page.type_text("y", cx);
    page.press("escape", cx);
    assert_eq!(page.markdown(cx).trim_end(), "$x^2$ and $y$");

    page.click_on(OBJECT, cx);
    page.press("cmd-a", cx);
    page.type_text("z^3", cx);
    page.press("escape", cx);
    assert_eq!(page.markdown(cx).trim_end(), "$z^3$ and $y$");
    // The keyboard is back in the text, behind the equation.
    page.type_text("!", cx);
    assert_eq!(page.markdown(cx).trim_end(), "$z^3$! and $y$");
}

#[gpui::test]
fn an_equation_on_its_own_line_stays_there_when_it_changes(cx: &mut TestAppContext) {
    let page = Page::open("$$\nx\n$$\n", cx);
    page.click_on(OBJECT, cx);
    page.press("end", cx);
    page.type_text(" + 1", cx);
    page.press("escape", cx);
    assert_eq!(page.markdown(cx), "$$\nx + 1\n$$\n");
}

#[gpui::test]
fn text_from_outside_keeps_the_caret_in_its_paragraph(cx: &mut TestAppContext) {
    let page = Page::open("one\n\ntwo\n", cx);
    page.press("cmd-down", cx);
    page.page.update(cx, |page, cx| page.set_markdown("zero\n\none\n\ntwo\n", cx));
    page.type_text("!", cx);
    assert_eq!(page.markdown(cx), "zero\n\none\n\ntwo!\n");
}

#[gpui::test]
fn a_read_only_text_does_not_change(cx: &mut TestAppContext) {
    let page = Page::open("- [ ] task\n", cx);
    page.page.update(cx, |page, cx| page.set_read_only(true, cx));
    page.type_text("x", cx);
    page.press("enter backspace cmd-b cmd-enter", cx);
    assert_eq!(page.markdown(cx), "- [ ] task\n");
    assert!(page.events.borrow().is_empty());
}

#[gpui::test]
fn a_known_target_reports_its_click(cx: &mut TestAppContext) {
    let page = Page::open("[[12:34]] and [[someone]]\n", cx);
    page.click_on("12:34", cx);
    assert_eq!(*page.events.borrow(), [PageEvent::TargetClicked("12:34".into())]);
}

#[gpui::test]
fn the_insert_menu_puts_a_timestamp_into_the_text(cx: &mut TestAppContext) {
    let page = Page::open("- Budget\n", cx);
    page.press("end", cx);
    page.type_text(" /time", cx);
    page.press("enter", cx);
    page.type_text(" approved", cx);
    assert_eq!(page.markdown(cx), "- Budget [[12:34]] approved\n");
    page.press("home", cx);
    page.type_text("/now", cx);
    page.press("enter", cx);
    assert_eq!(page.markdown(cx), "- [[12:34]]Budget [[12:34]] approved\n");
    page.press("cmd-z", cx);
    assert_eq!(page.markdown(cx), "- Budget [[12:34]] approved\n");
    page.press("cmd-shift-z", cx);
    page.events.borrow_mut().clear();
    page.click_on("12:34", cx);
    assert_eq!(*page.events.borrow(), [PageEvent::TargetClicked("12:34".into())]);
}

#[gpui::test]
fn a_timestamp_typed_by_hand_is_one_at_once(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("[[1:02]] and [[someone]]", cx);
    assert_eq!(page.markdown(cx).trim_end(), "[[1:02]] and [[someone]\\]");
    page.events.borrow_mut().clear();
    page.click_on("1:02", cx);
    assert_eq!(*page.events.borrow(), [PageEvent::TargetClicked("1:02".into())]);
}

#[gpui::test]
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

#[gpui::test]
fn a_timestamp_in_code_is_only_text(cx: &mut TestAppContext) {
    for code in ["at `[[12:34]]` on", "```\n[[12:34]]\n```"] {
        let page = Page::open(&format!("{code}\n"), cx);
        page.press("right right right right x backspace", cx);
        assert_eq!(page.markdown(cx).trim_end(), code);
    }
}

#[gpui::test]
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

#[gpui::test]
fn a_task_is_checked_off_with_a_click_or_a_key(cx: &mut TestAppContext) {
    let page = Page::open("- [ ] task\n", cx);
    page.click_before("task", cx);
    assert_eq!(page.markdown(cx), "- [x] task\n");
    page.press("cmd-enter", cx);
    assert_eq!(page.markdown(cx), "- [ ] task\n");
}

#[gpui::test]
fn a_click_below_the_text_starts_a_paragraph_after_a_table(cx: &mut TestAppContext) {
    let page = Page::open("| a |\n| --- |\n| b |\n", cx);
    page.click(point(px(300.), px(500.)), cx);
    page.type_text("after", cx);
    assert_eq!(page.markdown(cx).trim_end(), "| a |\n| --- |\n| b |\n\nafter");
}

#[gpui::test]
fn the_page_goes_to_the_end_of_a_long_text_with_the_caret(cx: &mut TestAppContext) {
    let table: String = (1..=300).map(|row| format!("| row {row} |\n")).collect();
    let paragraphs: String = (1..=300).map(|line| format!("{}\n\n", "word ".repeat(line))).collect();
    for text in [format!("| a |\n| --- |\n{table}"), paragraphs] {
        let page = Page::open(&text, cx);
        page.press("cmd-down", cx);
        for _ in 0..4 {
            page.next_frame(cx);
        }
        // What is in the middle of the page now is near the end of the text.
        page.click(point(px(300.), px(300.)), cx);
        page.type_text("!", cx);
        let markdown = page.markdown(cx);
        let changed = markdown.find('!').expect("there is text in the middle");
        assert!(changed > markdown.len() * 9 / 10, "{changed} of {} was clicked", markdown.len());
    }
}

#[gpui::test]
fn an_input_method_composes_in_place(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.with_editor(cx, |editor, window, cx| {
        for composed in ["ㅎ", "하", "한"] {
            editor.replace_and_mark_text_in_range(None, composed, None, window, cx);
        }
        editor.replace_text_in_range(None, "한", window, cx);
        editor.replace_text_in_range(None, "글", window, cx);
    });
    assert_eq!(page.markdown(cx).trim_end(), "한글");
}

#[gpui::test]
fn text_composed_next_to_an_image_leaves_the_image_alone(cx: &mut TestAppContext) {
    for block in ["![A plan](files/plan.png)", "---"] {
        let page = Page::open(&format!("{block}\n\nWords\n"), cx);
        page.with_editor(cx, |editor, window, cx| {
            for composed in ["ㅎ", "하", "한"] {
                editor.replace_and_mark_text_in_range(None, composed, None, window, cx);
            }
            editor.replace_text_in_range(None, "한", window, cx);
        });
        assert_eq!(page.markdown(cx), format!("{block}\n\n한\n\nWords\n"));
        page.press("cmd-z cmd-z", cx);
        assert_eq!(page.markdown(cx), format!("{block}\n\nWords\n"));
    }
}

#[gpui::test]
fn what_is_typed_takes_the_place_of_everything_selected(cx: &mut TestAppContext) {
    let page = Page::open("some words\n\nand more\n", cx);
    page.press("cmd-a cmd-a", cx);
    page.type_text("new", cx);
    assert_eq!(page.markdown(cx).trim_end(), "new");
}

#[gpui::test]
fn composed_text_replaces_what_is_selected(cx: &mut TestAppContext) {
    let page = Page::open("some words\n\nand more\n", cx);
    // The first time selects the paragraph.
    page.press("cmd-a cmd-a", cx);
    page.with_editor(cx, |editor, window, cx| {
        editor.replace_and_mark_text_in_range(None, "하", None, window, cx);
        editor.replace_text_in_range(None, "한", window, cx);
    });
    assert_eq!(page.markdown(cx).trim_end(), "한");
    page.press("cmd-z cmd-z", cx);
    assert_eq!(page.markdown(cx), "some words\n\nand more\n");
}

#[gpui::test]
fn deleting_forward_at_the_end_of_a_block_pulls_the_next_one_up(cx: &mut TestAppContext) {
    for key in ["delete", "alt-delete", "ctrl-k"] {
        let page = Page::open("hello\n\nworld\n", cx);
        page.press("end", cx);
        page.press(key, cx);
        assert_eq!(page.markdown(cx), "helloworld\n", "{key}");
    }
}

#[gpui::test]
fn the_insert_menu_closes_when_the_caret_leaves_it(cx: &mut TestAppContext) {
    for (keys, after) in [("cmd-a cmd-a backspace", ""), ("cmd-down", "some words /\n\nx\n")] {
        let page = Page::open("some words\n\nx\n", cx);
        page.press("end", cx);
        page.type_text(" /", cx);
        page.press(keys, cx);
        page.press("enter", cx);
        assert_eq!(page.markdown(cx), after, "{keys}");
    }
}

#[gpui::test]
fn a_moved_note_keeps_its_images_even_when_changes_are_undone(cx: &mut TestAppContext) {
    let note = "![A plan](files/plan.png)\n\nWords and [a file](files/plan.pdf)\n";
    let page = Page::open(note, cx);
    page.press("cmd-down", cx);
    page.type_text(" and more", cx);
    page.page.update(cx, |page, cx| page.set_folder("/notes/New".into(), cx));
    assert_eq!(page.markdown(cx), note.replace(".pdf)", ".pdf) and more"));
    page.press("cmd-z", cx);
    assert_eq!(page.markdown(cx), note);
}

#[gpui::test]
fn a_file_that_changes_closes_what_is_open_over_the_page(cx: &mut TestAppContext) {
    let page = Page::open("$x$ is it\n", cx);
    page.click_on(OBJECT, cx);
    page.page.update(cx, |page, cx| page.set_markdown("Words only\n", cx));
    page.next_frame(cx);
    // The keyboard is back in the text.
    page.press("cmd-down", cx);
    page.type_text("!", cx);
    assert_eq!(page.markdown(cx), "Words only!\n");
}

#[gpui::test]
fn an_image_is_cut_like_text(cx: &mut TestAppContext) {
    let page = Page::open("![A plan](files/plan.png)\n\nWords\n", cx);
    page.press("cmd-x", cx);
    assert_eq!(page.markdown(cx), "Words\n");
    page.press("cmd-down enter cmd-v", cx);
    assert_eq!(page.markdown(cx), "Words\n\n![A plan](files/plan.png)\n");
}

#[gpui::test]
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

#[gpui::test]
fn a_screen_reader_gets_the_whole_text(cx: &mut TestAppContext) {
    let page = Page::open("# Plan\n\n- [ ] Call Sam\n\n![A map](map.png)\n", cx);
    VisualTestContext::from_window(page.window, cx).simulate_accessibility_activation();
    page.type_text("My ", cx);
    let mut tree = String::new();
    page.with_editor(cx, |_, window, _| tree = window.debug_a11y_tree_json().expect("there is a tree"));
    for text in ["My Plan\\n", "Call Sam\\n", "A map"] {
        assert!(tree.contains(text), "{text} is missing in {tree}");
    }
}

#[gpui::test]
fn a_variable_keeps_its_name_in_the_file(cx: &mut TestAppContext) {
    let page = Page::open("Read {{ note_path }}.\n", cx);
    page.type_text("Please {{ my_notes }} ", cx);
    assert_eq!(page.markdown(cx), "Please {{ my_notes }} Read {{ note_path }}.\n");
}

#[gpui::test]
fn a_link_to_a_file_reports_its_click(cx: &mut TestAppContext) {
    let page = Page::open("see [the plan](files/The%20plan.pdf)\n", cx);
    page.click_on("the plan", cx);
    assert_eq!(*page.events.borrow(), [PageEvent::FileClicked("/notes/Old/files/The plan.pdf".into())]);
}

#[gpui::test]
fn a_change_is_told_and_the_same_text_from_outside_is_none(cx: &mut TestAppContext) {
    let page = Page::open("one\n", cx);
    page.type_text("x", cx);
    assert_eq!(*page.events.borrow(), [PageEvent::Changed]);
    let text = page.markdown(cx);
    page.page.update(cx, |page, cx| page.set_markdown(&text, cx));
    page.press("cmd-z", cx);
    assert_eq!(page.markdown(cx), "one\n");
}

#[gpui::test]
fn the_at_sign_offers_the_other_notes(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("see @laun", cx);
    page.press("enter", cx);
    assert_eq!(page.markdown(cx).trim_end(), "see [Launch planning](../Launch%20planning/note.md)");
}

#[gpui::test]
fn a_callout_from_the_insert_menu_is_one_in_the_file(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    page.type_text("/callout", cx);
    page.press("enter", cx);
    page.type_text("Remember", cx);
    let markdown = page.markdown(cx);
    // `> 💡 Remember`, whichever emoji it got.
    assert!(markdown.starts_with("> ") && markdown.trim_end().ends_with(" Remember"), "{markdown}");
    let again = Page::open(&markdown, cx);
    again.with_editor(cx, |editor, _, _| {
        assert!(matches!(editor.core.doc.blocks[0].kind, BlockKind::Callout { .. }), "{markdown}");
    });
    assert_eq!(again.markdown(cx), markdown);
}

#[gpui::test]
fn a_diagram_is_drawn_from_its_code(cx: &mut TestAppContext) {
    let diagram = "```mermaid\ngraph TD\n  A --> B\n```\n";
    let page = Page::open(diagram, cx);
    page.press("cmd-down", cx);
    assert_eq!(page.markdown(cx), diagram);
}

/// What a menu offers has to survive in the file, or it is gone when the note is opened again.
#[gpui::test]
fn markdown_can_hold_whatever_the_insert_menu_makes(cx: &mut TestAppContext) {
    for item in SLASH_ITEMS {
        let page = Page::open("one\n\n", cx);
        page.with_editor(cx, |editor, window, cx| {
            editor.core.enter();
            editor.run_slash(item.kind, window, cx);
            assert_eq!(losses(&editor.core.doc), [], "{}", item.label);
        });
    }
}

#[gpui::test]
fn a_number_typed_into_a_heading_stays_as_typed(cx: &mut TestAppContext) {
    let page = Page::open("# \n", cx);
    page.type_text("1. Goals", cx);
    assert_eq!(page.markdown(cx).trim_end(), "# 1. Goals");
}

fn paste_html(page: &Page, html: &str, cx: &mut TestAppContext) {
    page.with_editor(cx, |editor, _, _| {
        let blocks = crate::paste::html_to_blocks(html);
        editor.core.paste_blocks(crate::editor::copy::kept_by_markdown(blocks));
    });
}

#[gpui::test]
fn a_pasted_table_looks_the_way_its_file_will(cx: &mut TestAppContext) {
    let page = Page::open("", cx);
    paste_html(&page, "<table><tr><td colspan=2>wide</td></tr><tr><td>1</td><td>2</td></tr></table>", cx);
    page.with_editor(cx, |editor, _, _| assert_eq!(losses(&editor.core.doc), []));
    assert_eq!(page.markdown(cx).trim_end(), "| wide |  |\n| --- | --- |\n| 1 | 2 |");
}

#[gpui::test]
fn a_callout_is_still_one_after_being_cut_and_pasted(cx: &mut TestAppContext) {
    let callout = "> [!tip] Remember\n> Backups run at midnight.\n";
    let page = Page::open(callout, cx);
    let callouts = |page: &Page, cx: &mut TestAppContext| {
        let mut count = 0;
        page.with_editor(cx, |editor, _, _| {
            count = editor.core.doc.blocks.iter().filter(|b| matches!(b.kind, BlockKind::Callout { .. })).count();
        });
        count
    };
    page.press("cmd-a cmd-a cmd-x", cx);
    assert_eq!(callouts(&page, cx), 0);
    page.press("cmd-v", cx);
    assert_eq!(callouts(&page, cx), 1);
}

#[gpui::test]
fn what_markdown_cannot_say_about_the_look_is_kept_beside_it(cx: &mut TestAppContext) {
    let text = "# Goals\n\ntext\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n";
    let page = Page::open(text, cx);
    assert_eq!(page.layout(cx), Layout::default());
    page.with_editor(cx, |editor, window, cx| {
        for block in &mut editor.core.doc.blocks {
            match &mut block.kind {
                BlockKind::Heading { .. } => block.folded = true,
                BlockKind::Table(table) => table.col_widths = vec![120., 300.],
                _ => {}
            }
        }
        editor.changed(window, cx);
    });
    assert_eq!(page.markdown(cx), text);

    let layout = page.layout(cx);
    let again = Page::open_with(text, PageOptions { layout: layout.clone(), ..PageOptions::default() }, cx);
    assert_eq!(again.layout(cx), layout);
    let is_as_left = |page: &Page, cx: &mut TestAppContext| {
        page.with_editor(cx, |editor, _, _| {
            let blocks = &editor.core.doc.blocks;
            assert!(blocks.iter().any(|block| block.folded));
            assert!(blocks.iter().any(|b| matches!(&b.kind, BlockKind::Table(t) if t.col_widths == [120., 300.])));
        });
    };
    is_as_left(&again, cx);
    let edited = text.replace("text", "other text");
    again.page.update(cx, |page, cx| page.set_markdown(&edited, cx));
    is_as_left(&again, cx);
}

#[gpui::test]
fn a_new_table_still_fills_the_page_the_next_time(cx: &mut TestAppContext) {
    let widths = |page: &Page, cx: &mut TestAppContext| {
        let mut widths = Vec::new();
        page.with_editor(cx, |editor, _, _| {
            let tables = editor.core.doc.blocks.iter().filter_map(|block| match &block.kind {
                BlockKind::Table(table) => Some(table.widths_in(600.)),
                _ => None,
            });
            widths = tables.collect();
        });
        widths
    };
    let page = Page::open("", cx);
    page.type_text("/table", cx);
    page.press("enter", cx);
    assert_eq!(widths(&page, cx), [[200.; 3]]);
    let options = PageOptions { layout: page.layout(cx), ..PageOptions::default() };
    let again = Page::open_with(&page.markdown(cx), options, cx);
    assert_eq!(widths(&again, cx), [[200.; 3]]);
}

#[gpui::test]
fn a_file_that_is_no_picture_is_left_to_the_app(cx: &mut TestAppContext) {
    let page = Page::open("one\n", cx);
    let files = vec![PathBuf::from("/tmp/The plan.pdf")];
    page.with_editor(cx, |editor, window, cx| {
        editor.drop_files(&gpui::ExternalPaths(files.clone().into()), window, cx)
    });
    assert_eq!(*page.events.borrow(), [PageEvent::FilesAdded(files)]);
    assert_eq!(page.markdown(cx), "one\n");
}

/// A page with a hundred paragraphs, the caret in the first one, scrolled to the middle.
fn page_scrolled_away_from_its_caret(cx: &mut TestAppContext) -> Page {
    let text: String = (100..200).map(|n| format!("Paragraph {n}\n\n")).collect();
    let page = Page::open(&text, cx);
    page.click_on("Paragraph 100", cx);
    page.with_editor(cx, |editor, _, cx| {
        editor.list.scroll_to(gpui::ListOffset { item_ix: 50, offset_in_item: px(0.) });
        cx.notify();
    });
    page
}

#[gpui::test]
fn dropping_a_block_does_not_scroll_to_the_caret(cx: &mut TestAppContext) {
    let page = page_scrolled_away_from_its_caret(cx);
    let before = page.drawn("Paragraph 152", cx);
    let order = |page: &Page, cx: &mut TestAppContext| {
        let text = page.markdown(cx);
        ["153", "154", "155", "156"].map(|n| text.find(n).unwrap())
    };
    let as_written = order(&page, cx);
    page.drag_paragraph("Paragraph 154", 70., cx);
    assert_ne!(order(&page, cx), as_written, "the block moved");
    assert_eq!(page.drawn("Paragraph 152", cx), before);

    page.press("cmd-z", cx);
    assert_eq!(order(&page, cx), as_written);
    assert_eq!(page.drawn("Paragraph 152", cx), before);
}

#[gpui::test]
fn undoing_what_was_typed_leads_back_to_it(cx: &mut TestAppContext) {
    let page = page_scrolled_away_from_its_caret(cx);
    page.type_text("x", cx);
    page.with_editor(cx, |editor, _, cx| {
        editor.list.scroll_to(gpui::ListOffset { item_ix: 50, offset_in_item: px(0.) });
        cx.notify();
    });
    page.press("cmd-z", cx);
    page.drawn("Paragraph 100", cx);
}
