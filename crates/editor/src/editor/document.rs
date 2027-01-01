//! The document the editor shows, as the app around it sees it: text from outside, a page that may
//! not be changed, and where the reader was.

use super::core::{Core, Pos, Selection, TITLE};
use super::view::Editor;
use crate::design::ToastTone;
use crate::model::{BlockKind, Document};
use gpui::{Context, KeyDownEvent, Window, px};
use std::path::PathBuf;

impl Editor {
    /// Takes a revision written outside as one undo step, the caret where its text went and the page
    /// where it was scrolled.
    pub(crate) fn receive(&mut self, next: Document, cx: &mut Context<Self>) {
        let mut core = self.core.clone();
        core.take_revision(next);
        let sel = core.sel;
        self.restore_top = self.scroll_top();
        self.adopt(core, cx);
        self.core.sel = sel;
        self.core.fix_selection();
        self.keep_out_of_title();
    }

    /// Puts `core` in place of the page's, closing whatever was open over the old one.
    fn adopt(&mut self, core: Core, cx: &mut Context<Self>) {
        let (sel, generation) = (self.core.sel, self.core.generation);
        self.core = core;
        self.core.extra.clear();
        self.core.sel = sel;
        self.core.block_sel = None;
        self.core.cell_sel = None;
        self.core.pending_marks = None;
        self.core.generation = generation.wrapping_add(1);
        self.core.fix_selection();
        // a caret kept inside code folded meanwhile would open it again
        let at = self.core.sel.head.block;
        if self.core.block(at).is_some_and(|b| b.folded && matches!(b.kind, BlockKind::Code { .. })) {
            self.core.select_block(at);
        }
        self.core.break_coalescing();
        self.multi_ime = None;
        self.marked = None;
        self.menu_closed = self.menu.take().is_some();
        self.slash = None;
        self.cat_generation = None;
        self.cat_width.0 = None;
        self.unchanged = self.read_only.then(|| self.core.doc.clone());
        self.vim.reset_for_document();
        (self.which_key.0, self.which_key.1) = (false, None);
        self.refresh_find(false, cx);
        cx.notify();
    }

    /// A panel that closed because the document changed may leave its field with the keyboard.
    pub(super) fn take_back_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = [
            &self.link_field,
            &self.link_text_field,
            &self.eq_field,
            &self.number_field,
            &self.lang_field,
            &self.emoji_field,
        ];
        if std::mem::take(&mut self.menu_closed) && fields.iter().any(|field| field.read(cx).is_focused(window)) {
            window.focus(&self.focus, cx);
        }
    }

    /// The document has the full paths of its pictures. The old ones are wrong even in the past that
    /// undo goes back to.
    pub(crate) fn set_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.folder, folder);
        self.core.follow_assets(&[(old, self.folder.clone())]);
        cx.notify();
    }

    pub(crate) fn set_name(&mut self, name: gpui::SharedString, cx: &mut Context<Self>) {
        self.name = name;
        self.cat_generation = None;
        cx.notify();
    }

    /// The first row on screen and how far into it the page is scrolled; `None` at the very top. One
    /// not drawn yet is still where it is to be put.
    pub(crate) fn scroll_top(&self) -> Option<(usize, f32)> {
        if self.restore_top.is_some() {
            return self.restore_top;
        }
        let top = self.list.logical_scroll_top();
        (top.item_ix > 0 || top.offset_in_item > px(0.)).then(|| (top.item_ix, f32::from(top.offset_in_item)))
    }

    /// The title is the app's to show, so the caret never rests in it (↑ or ⌫ from the first line
    /// would put it there).
    pub(super) fn keep_out_of_title(&mut self) {
        if self.core.sel.head.block != TITLE && self.core.sel.anchor.block != TITLE {
            return;
        }
        let Some(first) = self.core.units().get(1).map(|u| u.id) else { return };
        let out = |p: Pos| if p.block == TITLE { Pos::new(first, 0) } else { p };
        self.core.sel = Selection { anchor: out(self.core.sel.anchor), head: out(self.core.sel.head) };
    }

    // ---- a page that can be read but not changed
    //
    // No handles, toolbars or caret, and nothing typed reaches the document, while selecting and
    // copying still work: the key context ("EditorRO") binds only moving, selecting, copying and Esc,
    // and the input handler is left out. What a click still manages to change is taken back.

    pub(crate) fn set_read_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.read_only == on {
            return;
        }
        self.read_only = on;
        // Vim's Insert ends here (its undo step closes)
        if self.vim.mode == fdl_core::editor::vim::VimMode::Insert {
            self.vim.enter_normal(&mut self.core);
        }
        self.unchanged = on.then(|| self.core.doc.clone());
        self.core.break_coalescing();
        self.menu = None;
        self.slash = None;
        self.marked = None;
        self.hover = None;
        self.img.hover = None;
        self.tables.insert = None;
        self.hide_link_card(cx);
        if on {
            self.core.clear_block_sel();
            self.core.cell_sel = None;
        }
        cx.notify();
    }

    /// Takes back a change to a page that may not be changed; false when there was nothing to take back.
    pub(crate) fn take_back_change(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(doc) = self.unchanged.clone().filter(|doc| *doc != self.core.doc) else { return false };
        self.core.restore(doc);
        self.read_only_toast(cx);
        cx.notify();
        true
    }

    /// Folding is no change to the text: it stays.
    pub(super) fn keep_read_only_fold(&mut self) {
        if let Some(doc) = &mut self.unchanged {
            *doc = self.core.doc.clone();
        }
    }

    fn read_only_toast(&mut self, cx: &mut Context<Self>) {
        self.toast_kind(ToastTone::Info, "This note can't be changed right now", cx);
    }

    /// Typing and the editing shortcuts get the reminder.
    pub(super) fn read_only_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let (k, m) = (&ev.keystroke, ev.keystroke.modifiers);
        if m.platform || m.control || m.function {
            if m.platform && !m.control && matches!(k.key.as_str(), "v" | "x" | "z" | "b" | "i" | "u" | "k") {
                self.read_only_toast(cx);
            }
            return;
        }
        if k.key_char.as_ref().is_some_and(|c| !c.is_empty())
            || matches!(k.key.as_str(), "enter" | "backspace" | "delete" | "tab")
        {
            cx.stop_propagation();
            self.read_only_toast(cx);
        }
    }
}
