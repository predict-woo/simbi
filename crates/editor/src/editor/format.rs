//! What the page's text looks like: marks, and what kind of block each is.

use crate::editor::core::TITLE;
use crate::editor::view::{Editor, Menu};
use crate::editor::{core, keymap as k, menus};
use crate::model::{Align, BlockId, BlockKind, ColorName, Marks};
use gpui::*;

impl Editor {
    pub(crate) fn set_lang(&mut self, block: BlockId, lang: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.core.checkpoint(core::EditKind::Other);
        if let Some(b) = self.core.block_mut(block)
            && let BlockKind::Code { lang: l, raw, .. } = &mut b.kind
        {
            // A Markdown file's HTML block given another language is code in a fence from now on.
            if l != lang {
                *raw = false;
            }
            *l = lang.to_string();
        }
        self.last_lang = lang.to_string();
        self.close_menu_focus(window, cx);
        self.changed(window, cx);
    }

    pub(crate) fn open_lang_menu(&mut self, block: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.lang_field.update(cx, |f, cx| f.set_text("", cx));
        self.menu = Some(Menu::Lang { block, selected: 0 });
        let fh = self.lang_field.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    /// Blocks formatted as a whole: the selected blocks in block mode, the
    /// text in the selected table cells. None for a text selection.
    pub(crate) fn whole_blocks(&self) -> Option<Vec<BlockId>> {
        if self.core.cell_sel.is_some() {
            Some(self.core.cell_text_blocks())
        } else if self.core.in_block_mode() {
            Some(self.core.block_sel_ids())
        } else {
            None
        }
    }

    pub(crate) fn set_callout(
        &mut self,
        block: BlockId,
        f: impl FnOnce(&mut Option<ColorName>, &mut Option<ColorName>, &mut Option<ColorName>, &mut String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.checkpoint(core::EditKind::Other);
        if let Some(b) = self.core.block_mut(block)
            && let BlockKind::Callout { emoji, bg, border, text_color, .. } = &mut b.kind
        {
            let old = emoji.clone();
            f(bg, border, text_color, emoji);
            let name = |c: &Option<ColorName>| c.as_ref().map(|c| c.0.clone());
            let picked = (*emoji != old).then(|| emoji.clone());
            super::emoji::save_callout(name(bg).as_deref(), name(border).as_deref(), picked.as_deref());
        }
        self.changed_preserving_viewport(window, cx);
    }

    pub(crate) fn toggle_mark(&mut self, which: Mark, window: &mut Window, cx: &mut Context<Self>) {
        type Get = fn(&Marks) -> bool;
        type Set = fn(&mut Marks, bool);
        let (get, set): (Get, Set) = match which {
            Mark::Bold => (|m| m.bold, |m, v| m.bold = v),
            Mark::Italic => (|m| m.italic, |m, v| m.italic = v),
            Mark::Underline => (|m| m.underline, |m, v| m.underline = v),
            Mark::Strike => (|m| m.strike, |m, v| m.strike = v),
            Mark::Code => (|m| m.code, |m, v| m.code = v),
        };
        if let Some(ids) = self.whole_blocks() {
            // Code takes no marks (`apply_marks_to_blocks`), so it has no say in whether they're all on.
            let all = ids
                .iter()
                .filter(|id| !self.core.is_code(**id))
                .all(|id| self.core.text_of(*id).is_none_or(|t| t.all_marks(0..t.len(), get)));
            if all {
                self.core.apply_marks_to_blocks(&ids, move |m| set(m, false));
            } else {
                self.core.apply_marks_to_blocks(&ids, move |m| set(m, true));
            }
        } else if self.vim_enabled() {
            self.vim.format(&mut self.core, |core| core.toggle_mark(get, set));
        } else {
            self.core.toggle_mark(get, set);
        }
        self.changed(window, cx);
    }

    /// True when every selected character has the mark (toolbar active state).
    pub(crate) fn mark_active(&self, get: fn(&Marks) -> bool) -> bool {
        // blocks selected whole, or a selection in one block: no need of the page's units (listed for
        // every button of the toolbar, they took a frame ~5 ms in a million characters)
        if let Some(whole) = self.whole_blocks() {
            let mut any = false;
            for id in whole {
                if id == TITLE || !self.core.block(id).is_some_and(|b| b.kind.has_text()) || self.core.is_hidden(id) {
                    continue;
                }
                let Some(t) = self.core.text_of(id) else { continue };
                any = true;
                if !t.all_marks(0..t.len(), get) {
                    return false;
                }
            }
            return any;
        }
        if self.core.sel.anchor.block == self.core.sel.head.block {
            let (s, e) = self.core.ordered();
            let id = s.block;
            return id != TITLE
                && !self.core.is_hidden(id)
                && s.offset < e.offset
                && self.core.text_of(id).is_some_and(|t| t.all_marks(s.offset..e.offset, get));
        }
        let us = self.core.units();
        let (s, e) = self.core.ordered_in(&us);
        let (Some(si), Some(ei)) = (us.iter().position(|u| u.id == s.block), us.iter().position(|u| u.id == e.block))
        else {
            return false;
        };
        let mut any = false;
        for (i, u) in us.iter().enumerate().take(ei + 1).skip(si).filter(|(_, u)| u.text && u.id != TITLE) {
            let Some(t) = self.core.text_of(u.id) else { continue };
            let r = (if i == si { s.offset } else { 0 })..(if i == ei { e.offset } else { t.len() });
            if r.is_empty() {
                continue;
            }
            any = true;
            if !t.all_marks(r, get) {
                return false;
            }
        }
        any
    }

    pub(crate) fn turn(&mut self, kind: BlockKind, toggle: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        let ids = self.core.selected_blocks();
        let kind = match kind {
            BlockKind::Code { .. } => menus::code_block(&self.last_lang),
            BlockKind::Callout { .. } => self.new_callout_kind(),
            k => k,
        };
        if toggle {
            self.core.toggle_turn_into(&ids, kind);
        } else {
            self.core.turn_into(&ids, kind);
        }
        self.changed(window, cx);
    }

    pub(crate) fn align(&mut self, a: Align, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        // Markdown keeps alignment only as a table column's, which has no justified form.
        if a != Align::Justify
            && (self.core.cell_sel.is_some() || self.core.cell_of(self.core.sel.head.block).is_some())
        {
            self.core.table_align_columns(a);
            self.changed(window, cx);
        }
    }

    pub(crate) fn current_align(&self) -> Align {
        self.core.selected_blocks().first().and_then(|id| self.core.block(*id)).map(|b| b.align).unwrap_or_default()
    }

    pub(super) fn on_toggle_todo(&mut self, _: &k::ToggleTodo, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        if !self.guard(window, cx) {
            return;
        }
        for id in self.core.selected_blocks() {
            if matches!(self.core.kind_of(id), Some(BlockKind::Todo { .. })) {
                self.core.toggle_todo(id);
            }
        }
        self.changed(window, cx);
    }

    pub(super) fn on_bold(&mut self, _: &k::Bold, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Bold, window, cx);
        }
    }

    pub(super) fn on_italic(&mut self, _: &k::Italic, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Italic, window, cx);
        }
    }

    pub(super) fn on_underline(&mut self, _: &k::Underline, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Underline, window, cx);
        }
    }

    pub(super) fn on_strike(&mut self, _: &k::Strike, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Strike, window, cx);
        }
    }

    pub(super) fn on_inline_code(&mut self, _: &k::InlineCode, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.toggle_mark(Mark::Code, window, cx);
        }
    }

    fn turn_key(&mut self, kind: BlockKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.turn(kind, true, window, cx);
        }
    }

    pub(super) fn on_turn_text(&mut self, _: &k::TurnText, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Text, w, cx)
    }

    pub(super) fn on_turn_h1(&mut self, _: &k::TurnH1, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(1), w, cx)
    }

    pub(super) fn on_turn_h2(&mut self, _: &k::TurnH2, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(2), w, cx)
    }

    pub(super) fn on_turn_h3(&mut self, _: &k::TurnH3, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(3), w, cx)
    }

    pub(super) fn on_turn_h4(&mut self, _: &k::TurnH4, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(4), w, cx)
    }

    pub(super) fn on_turn_h5(&mut self, _: &k::TurnH5, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(5), w, cx)
    }

    pub(super) fn on_turn_h6(&mut self, _: &k::TurnH6, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(6), w, cx)
    }

    pub(super) fn on_turn_h7(&mut self, _: &k::TurnH7, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(7), w, cx)
    }

    pub(super) fn on_turn_h8(&mut self, _: &k::TurnH8, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(8), w, cx)
    }

    pub(super) fn on_turn_h9(&mut self, _: &k::TurnH9, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::heading(9), w, cx)
    }

    pub(super) fn on_turn_ordered(&mut self, _: &k::TurnOrdered, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Ordered { seq: None }, w, cx)
    }

    pub(super) fn on_turn_bullet(&mut self, _: &k::TurnBullet, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Bullet, w, cx)
    }

    pub(super) fn on_turn_todo(&mut self, _: &k::TurnTodo, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Todo { done: false }, w, cx)
    }

    pub(super) fn on_turn_code(&mut self, _: &k::TurnCode, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(menus::code_block("Plain Text"), w, cx)
    }

    pub(super) fn on_turn_quote(&mut self, _: &k::TurnQuote, w: &mut Window, cx: &mut Context<Self>) {
        self.turn_key(BlockKind::Quote, w, cx)
    }

    pub(super) fn on_align_left(&mut self, _: &k::AlignLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.align(Align::Left, window, cx);
        }
    }

    pub(super) fn on_align_center(&mut self, _: &k::AlignCenter, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.align(Align::Center, window, cx);
        }
    }

    pub(super) fn on_align_right(&mut self, _: &k::AlignRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.align(Align::Right, window, cx);
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
}
