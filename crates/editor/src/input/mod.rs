//! Single-line text field used for search, link URLs and the code language
//! picker. Rendering reuses the editor's rich text element.
//!
//! What an input method's calls do to a field's text, apart from the field so tests drive them without a
//! window. Every offset from outside is clamped first: a slice past the end panics inside the window
//! procedure, which can't unwind, and the app is gone.
pub(super) mod compose;
mod history;
pub(super) mod keys;

use crate::input::compose::{clamp_range, without_marked};
use crate::input::history::{History, Snapshot};
use crate::model::{Align, BlockId, RichText};
use crate::rich_text::layout::LayoutCache;
use crate::rich_text::runs::TextSpec;
use crate::rich_text::text::RichTextElement;
use crate::theme::Theme;
use gpui::*;
/// The ones of every text field, for one Edit menu.
use gpui_base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    field,
    [
        Backspace,
        DeleteToHome,
        Delete,
        DeleteWordBack,
        DeleteWordForward,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        FieldStart,
        FieldEnd,
        ExtendFieldStart,
        ExtendFieldEnd,
        ExtendHome,
        ExtendEnd,
        ExtendUp,
        ExtendDown,
        Submit,
        ShiftSubmit,
        SecondarySubmit,
        Cancel,
        Up,
        Down,
        Tab,
        ShiftTab
    ]
);

/// What a field tells its form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextFieldEvent {
    Changed,
    Submit,
    /// Shift+Enter (Find: previous match).
    ShiftSubmit,
    /// ⌘Enter (Ctrl+Enter): Search opens the result in a new tab.
    SecondarySubmit,
    Cancel,
    Up,
    Down,
    /// Backspace with nothing to delete (an image caption selects its block).
    BackspaceEmpty,
    /// Left with a caret at the start / Right with a caret at the end.
    LeftEdge,
    RightEdge,
    /// Tab / Shift+Tab when `tab_events` is set (moving between fields).
    Tab,
    ShiftTab,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(u64::MAX - 1_000_000);

pub(crate) struct TextField {
    focus: FocusHandle,
    pub(crate) text: String,
    sel: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    placeholder: SharedString,
    cache: LayoutCache,
    id: BlockId,
    pub(crate) size: f32,
    pub(crate) line_height: f32,
    pub(crate) placeholder_color: Hsla,
    pub(crate) color: Hsla,
    pub(crate) align: Align,
    /// Wrap long text onto more lines instead of scrolling it.
    pub(crate) wrap: bool,
    /// Enter and pasted newlines insert line breaks; Up/Down move by line.
    pub(crate) multiline: bool,
    row_end: bool,
    preferred_x: Option<Pixels>,
    pub(crate) mono: bool,
    /// A family of its own instead of the UI's (a table's cell: the text where the cell draws it).
    pub(crate) font: Option<&'static str>,
    /// Longest text in chars (longer input is cut off).
    pub(crate) max_len: Option<usize>,
    /// Tab / Shift+Tab emit events instead of reaching the parent.
    pub(crate) tab_events: bool,
    /// Draw no caret even when focused (a field that takes keys before it
    /// looks focused, like the emoji search).
    pub(crate) hide_caret: bool,
    /// Smooth caret: the caret on its way, as the page's (caret_glide.rs).
    glide: crate::rich_text::caret_glide::CaretGlide,
    selecting: bool,
    /// Typing hides the mouse pointer until it moves (see the editor's).
    pointer_hidden: bool,
    /// Horizontal scroll of a single-line field, shared with its text element.
    scroll: Rc<Cell<Pixels>>,
    /// What ⌘Z / ⌘⇧Z go back and forth through.
    history: History,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub(crate) fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        TextField {
            focus: cx.focus_handle().tab_stop(true),
            text: String::new(),
            sel: 0..0,
            reversed: false,
            marked: None,
            placeholder: placeholder.into(),
            cache: Default::default(),
            id: BlockId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            // macOS's control text: 13pt.
            size: 13.,
            line_height: 20.,
            placeholder_color: Theme::text_placeholder(),
            color: Theme::text(),
            align: Align::Left,
            wrap: false,
            multiline: false,
            row_end: false,
            preferred_x: None,
            mono: false,
            font: None,
            max_len: None,
            tab_events: false,
            hide_caret: false,
            glide: Default::default(),
            selecting: false,
            pointer_hidden: false,
            scroll: Rc::new(Cell::new(px(0.))),
            history: History::default(),
        }
    }

    /// New text from outside (a cell opened, a field reset): what was typed before is no longer undone.
    pub(crate) fn set_text(&mut self, s: &str, cx: &mut Context<Self>) {
        self.reset_row();
        self.text = s.to_string();
        self.sel = self.text.len()..self.text.len();
        self.marked = None;
        self.forget_history();
        cx.notify();
    }

    fn forget_history(&mut self) {
        self.history = History::default();
    }

    #[cfg(test)]
    pub(crate) fn selection(&self) -> Range<usize> {
        self.sel.clone()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), sel: self.sel.clone(), reversed: self.reversed }
    }

    fn remember(&mut self, at: usize, insert: bool) {
        let now = self.snapshot();
        self.history.remember(now, at, insert);
    }

    /// ⌘Z (`back`) or ⌘⇧Z: false with nothing to go to.
    fn step(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        let now = self.snapshot();
        let Some(to) = self.history.step(back, now) else { return false };
        self.reset_row();
        (self.text, self.sel, self.reversed) = (to.text, to.sel, to.reversed);
        self.marked = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
        true
    }

    pub(crate) fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.reset_row();
        self.sel = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    /// Put the caret after the last character (a rendered caption opening its
    /// source has no click position to map).
    pub(crate) fn caret_to_end(&mut self, cx: &mut Context<Self>) {
        self.reset_row();
        self.sel = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
        cx.notify();
    }

    /// Selects `r` (byte offsets, clamped; a caret when empty).
    pub(crate) fn select_range(&mut self, r: Range<usize>, cx: &mut Context<Self>) {
        self.reset_row();
        let (a, b) = (r.start.min(self.text.len()), r.end.min(self.text.len()));
        self.sel = a.min(b)..a.max(b);
        self.reversed = false;
        cx.notify();
    }

    /// The caret (the selection's moving end).
    pub(crate) fn caret(&self) -> usize {
        self.cursor()
    }

    /// What is typed, without what an input method is still composing (the letters of Pinyin
    /// before a word is chosen): what a list filters by, so it holds still while a word is
    /// picked.
    pub(crate) fn query(&self) -> std::borrow::Cow<'_, str> {
        without_marked(&self.text, self.marked8())
    }

    pub(crate) fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.sel.start } else { self.sel.end }
    }

    fn move_to(&mut self, o: usize, cx: &mut Context<Self>) {
        self.reset_row();
        self.history.typing_at = None;
        self.sel = o..o;
        self.reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, o: usize, cx: &mut Context<Self>) {
        self.reset_row();
        self.history.typing_at = None;
        if self.reversed {
            self.sel.start = o;
        } else {
            self.sel.end = o;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        cx.notify();
    }

    fn prev(&self, o: usize) -> usize {
        self.text.grapheme_indices(true).rev().find_map(|(i, _)| (i < o).then_some(i)).unwrap_or(0)
    }

    fn next(&self, o: usize) -> usize {
        self.text.grapheme_indices(true).find_map(|(i, _)| (i > o).then_some(i)).unwrap_or(self.text.len())
    }

    fn replace(&mut self, range: Range<usize>, s: &str, cx: &mut Context<Self>) {
        self.replace_as(range, s, true, cx)
    }

    /// `replace`, a step of its own or joined to the typing before it; not `record`ed: a composition's
    /// end (its start was).
    fn replace_as(&mut self, range: Range<usize>, s: &str, record: bool, cx: &mut Context<Self>) {
        self.reset_row();
        let range = clamp_range(&self.text, range);
        let typed = range.is_empty() && !s.is_empty() && !s.contains(['\n', '\r']);
        if record {
            self.remember(range.start, typed);
        }
        let mut s =
            if self.multiline { s.replace("\r\n", "\n").replace('\r', "\n") } else { s.replace(['\n', '\r'], " ") };
        // one byte a character, so a dot (3 bytes) stands at 3× its offset (`shown`)
        if let Some(max) = self.max_len {
            let room = max.saturating_sub(self.text.chars().count() - self.text[range.clone()].chars().count());
            if let Some((cut, _)) = s.char_indices().nth(room) {
                s.truncate(cut);
            }
        }
        // a key's edit (Backspace, ⌘X, ⌘V…) ends a composition: its old range would outlive the text
        if record {
            self.marked = None;
        }
        self.text.replace_range(range.clone(), &s);
        let o = range.start + s.len();
        self.sel = o..o;
        self.reversed = false;
        self.history.typing_at = (typed || !record).then_some(o);
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        self.glide.frame();
        // the `design::Field` it sits in rings while it has the focus
        crate::design::field::note_input(&self.focus);
        let mut spec = TextSpec::body();
        spec.doc_font = false;
        spec.size = self.size;
        spec.line_height = self.line_height;
        spec.color = self.color;
        spec.wrap = self.wrap;
        spec.mono = self.mono;
        spec.font = self.font;
        let el = RichTextElement {
            id: self.id,
            text: RichText::plain(self.text.clone()),
            spec,
            align: self.align,
            placeholder: Some(self.placeholder.clone()),
            placeholder_color: Some(self.placeholder_color),
            placeholder_dx: 0.,
            selection: (focused && !self.sel.is_empty()).then(|| self.sel.clone()),
            caret: Some(self.cursor()),
            caret_row_end: self.row_end,
            fit_content: false,
            inert: false,
            glide: (focused && !self.hide_caret && crate::prefs::smooth_caret()).then(|| self.glide.clone()),
            marked: self.marked8(),
            cache: self.cache.clone(),
            secondary: Vec::new(),
            secondary_ends: Vec::new(),
            show_caret: focused && !self.hide_caret && self.sel.is_empty(),
            block_caret: false,
            line_select: false,
            highlight: None,
            found: vec![],
            spelling: vec![],
            eq_counter: 0,
            scroll: Some(self.scroll.clone()),
        };
        let entity = cx.entity();
        let focus = self.focus.clone();
        let pointer_hidden = self.pointer_hidden;
        div()
            .id(("text-field", self.id.0))
            .track_focus(&self.focus)
            .key_context("TextField")
            .cursor(CursorStyle::IBeam)
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete_to_home))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_back))
            .on_action(cx.listener(Self::delete_word_forward))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(|f, _: &FieldStart, _, cx| f.move_to(0, cx)))
            .on_action(cx.listener(|f, _: &FieldEnd, _, cx| f.move_to(f.text.len(), cx)))
            .on_action(cx.listener(|f, _: &ExtendFieldStart, _, cx| f.select_to(0, cx)))
            .on_action(cx.listener(|f, _: &ExtendFieldEnd, _, cx| f.select_to(f.text.len(), cx)))
            .on_action(cx.listener(|f, _: &ExtendHome, _, cx| f.line_edge(false, true, cx)))
            .on_action(cx.listener(|f, _: &ExtendEnd, _, cx| f.line_edge(true, true, cx)))
            .on_action(cx.listener(|f, _: &ExtendUp, _, cx| f.comment_step(false, true, cx)))
            .on_action(cx.listener(|f, _: &ExtendDown, _, cx| f.comment_step(true, true, cx)))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::shift_submit))
            .on_action(cx.listener(Self::secondary_submit))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::shift_tab))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
            .on_mouse_move(cx.listener(Self::on_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_up))
            .text_color(self.color)
            .child(el)
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(b, entity.clone()), cx);
                        if pointer_hidden {
                            cx.hide_cursor_until_mouse_moves();
                            let e = entity.clone();
                            window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    e.update(cx, |f, cx| {
                                        f.pointer_hidden = false;
                                        cx.notify();
                                    });
                                }
                            });
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}
