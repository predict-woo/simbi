//! A one-line text field: its keys, what an input method does to it, and what it leaves to the form
//! around it.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AppContext as _, Bounds, Context, Entity, EntityInputHandler as _, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, canvas, div, px,
};

use super::window_view;
use crate::input::{self, TextField, TextFieldEvent};

thread_local! {
    static SAID: RefCell<Vec<TextFieldEvent>> = const { RefCell::new(Vec::new()) };
    static PASSED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct Host {
    field: Entity<TextField>,
    /// The control after the field.
    next: FocusHandle,
    at: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let at = self.at.clone();
        let measure = canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0();
        div()
            .size_full()
            .on_key_down(|e: &KeyDownEvent, _, _| PASSED.with(|p| p.borrow_mut().push(e.keystroke.key.clone())))
            .child(div().relative().w(px(240.)).h(px(32.)).child(self.field.clone()).child(measure))
            .child(div().id("next").track_focus(&self.next).size(px(20.)))
    }
}

/// A text field in a headless window of its own, focused.
struct Typed {
    cx: VisualTestContext,
    field: Entity<TextField>,
    next: FocusHandle,
    at: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Typed {
    fn handler<R>(&mut self, f: impl FnOnce(&mut input::TextField, &mut Window, &mut Context<TextField>) -> R) -> R {
        let field = self.field.clone();
        let r = self.cx.update(|window, cx| field.update(cx, |t, cx| f(t, window, cx)));
        self.cx.run_until_parked();
        r
    }
}

impl Typed {
    /// A field holding `text`, the caret at its end.
    fn open(cx: &mut TestAppContext, text: &str) -> Self {
        cx.update(crate::input::keys::bind_keys);
        let at = Rc::new(Cell::new(None));
        let (host, mut cx) = {
            let at = at.clone();
            window_view(cx, move |_, cx| Host {
                field: cx.new(|cx| TextField::new("", cx)),
                next: cx.focus_handle().tab_stop(true),
                at,
            })
        };
        let (field, next) = cx.update(|_, cx| (host.read(cx).field.clone(), host.read(cx).next.clone()));
        cx.update(|window, cx| {
            field.update(cx, |f, cx| {
                f.set_text(text, cx);
                window.focus(&f.focus_handle(cx), cx);
            });
            cx.subscribe(&field, |_, said: &TextFieldEvent, _| SAID.with(|s| s.borrow_mut().push(*said))).detach();
        });
        cx.run_until_parked();
        Typed { cx, field, next, at }
    }
    /// What the field told its form since last asked.
    fn events(&mut self) -> Vec<TextFieldEvent> {
        SAID.take()
    }
    fn next_is_focused(&mut self) -> bool {
        let next = self.next.clone();
        self.cx.update(|window, _| next.is_focused(window))
    }
    /// The keys it let through to the window.
    fn passed(&mut self) -> Vec<String> {
        PASSED.take()
    }
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }
    fn typed(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }
    fn mark(&mut self, text: &str) {
        let n = text.encode_utf16().count();
        self.handler(|t, window, cx| t.replace_and_mark_text_in_range(None, text, Some(n..n), window, cx));
    }
    fn commit(&mut self, text: &str) {
        self.handler(|t, window, cx| t.replace_text_in_range(None, text, window, cx));
    }
    fn text(&mut self) -> String {
        self.handler(|t, _, _| t.text.clone())
    }
    fn selection(&mut self) -> Range<usize> {
        self.handler(|t, _, _| t.selection())
    }
    fn query(&mut self) -> String {
        self.handler(|t, _, _| t.query().into_owned())
    }
    fn field_bounds(&mut self) -> Bounds<Pixels> {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        self.at.get().expect("the field is drawn")
    }
    fn caret_bounds(&mut self) -> Option<Bounds<Pixels>> {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        let field = self.field_bounds();
        self.handler(move |t, window, cx| {
            let c = crate::input::compose::to16(&t.text, t.caret());
            t.bounds_for_range(c..c, field, window, cx)
        })
    }
}

/// ⌥← / ⌥→ move a word, with ⇧ they select it.
#[gpui::test]
fn option_arrows_move_by_word(cx: &mut TestAppContext) {
    let mut f = Typed::open(cx, "hello brave world");
    f.keys("alt-left");
    assert_eq!(f.selection(), 12..12, "⌥← from the end: before the last word");
    f.keys("alt-left");
    assert_eq!(f.selection(), 6..6);
    f.keys("alt-shift-right");
    assert_eq!(f.selection(), 6..11, "⌥⇧→ selects the word");
    f.keys("home alt-right");
    assert_eq!(f.selection(), 5..5, "⌥→ from the start: after the first word");
}

/// ⌥⌫ / ⌥⌦ delete a word back / forward; with a selection, the selection.
#[gpui::test]
fn option_delete_takes_a_word(cx: &mut TestAppContext) {
    let mut f = Typed::open(cx, "hello brave world");
    f.keys("alt-backspace");
    assert_eq!(f.text(), "hello brave ");
    f.keys("home alt-delete");
    assert_eq!(f.text(), " brave ");
    f.keys("right shift-right shift-right alt-backspace");
    assert_eq!(f.text(), " ave ", "with a selection, ⌥⌫ deletes only the selection");
}

/// ⌘⌫ deletes from the caret to the start of the line; with a selection, the selection.
#[gpui::test]
fn command_delete_takes_the_text_before_the_caret(cx: &mut TestAppContext) {
    let mut f = Typed::open(cx, "hello brave world");
    f.keys("home alt-right alt-right cmd-backspace");
    assert_eq!(f.text(), " world");
    assert_eq!(f.selection(), 0..0);
    f.keys("end shift-left shift-left cmd-backspace");
    assert_eq!(f.text(), " wor", "with a selection, ⌘⌫ deletes only the selection");
}

/// A composition deleted by a key leaves nothing behind for the next one to replace.
#[gpui::test]
fn a_composition_deleted_by_a_key_leaves_nothing_behind(cx: &mut TestAppContext) {
    let mut f = Typed::open(cx, "");
    f.mark("nihao");
    f.keys("cmd-a backspace");
    assert_eq!(f.text(), "");
    f.mark("ni");
    assert_eq!(f.text(), "ni", "the next composition stands alone");
    f.commit("你");
    assert_eq!(f.text(), "你");
    f.mark("h");
    f.keys("backspace");
    f.mark("hao");
    f.commit("好");
    assert_eq!(f.text(), "你好");
}

/// What a list filters by leaves out the composition still being typed.
#[gpui::test]
fn a_list_filters_without_the_composition(cx: &mut TestAppContext) {
    let mut f = Typed::open(cx, "ab");
    f.mark("pin");
    assert_eq!(f.text(), "abpin");
    assert_eq!(f.query(), "ab");
    f.commit("拼");
    assert_eq!(f.query(), "ab拼");
}

/// A run of typing is one undo step, and so is a composition.
#[gpui::test]
fn a_run_of_typing_is_one_undo_step(cx: &mut TestAppContext) {
    let mut f = Typed::open(cx, "");
    f.typed("hello");
    f.keys("cmd-z");
    assert_eq!(f.text(), "", "the run of typing goes in one step");
    f.keys("cmd-shift-z");
    assert_eq!(f.text(), "hello");
    f.mark("n");
    f.mark("ni");
    f.commit("你");
    assert_eq!(f.text(), "hello你");
    f.keys("cmd-z");
    assert_eq!(f.text(), "hello", "a composition is one step");
}

/// A single-line text longer than the field scrolls with the caret, at either end.
#[gpui::test]
fn a_long_text_scrolls_with_the_caret(cx: &mut TestAppContext) {
    let mut f = Typed::open(cx, "");
    f.typed(&"https://example.com/a/very/long/path".repeat(8));
    let (field, caret) = (f.field_bounds(), f.caret_bounds().expect("the caret is placed"));
    assert!(
        caret.left() >= field.left() && caret.left() <= field.right(),
        "the caret at the end is in view: {caret:?} in {field:?}"
    );
    f.keys("home");
    let caret = f.caret_bounds().expect("the caret is placed");
    assert!(
        caret.left() >= field.left() && caret.left() <= field.right(),
        "back at the start, in view again: {caret:?} in {field:?}"
    );
}

/// ↩ submits and Esc cancels the form, once, and the key goes no further (a dialog's own ↩ doesn't
/// run its action as well); ⇧↩ and ⌘↩ are submits of their own; ↑ ↓ are the form's (a list under a search field); Tab goes on, to the window's next control.
#[gpui::test]
fn the_forms_keys_reach_the_form(cx: &mut TestAppContext) {
    use crate::input::TextFieldEvent::*;
    let mut f = Typed::open(cx, "name");
    f.events();
    f.passed();
    f.keys("enter");
    assert_eq!(f.events(), [Submit]);
    f.keys("shift-enter cmd-enter");
    assert_eq!(f.events(), [ShiftSubmit, SecondarySubmit]);
    f.keys("escape");
    assert_eq!(f.events(), [Cancel]);
    f.keys("up down");
    assert_eq!(f.events(), [Up, Down]);
    assert_eq!(f.passed(), Vec::<String>::new(), "the form's keys stop at the field");
    f.keys("tab");
    assert!(f.next_is_focused(), "Tab goes on to the next control");
    assert_eq!(f.events(), []);
    assert_eq!(f.text(), "name");
}
