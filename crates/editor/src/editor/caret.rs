//! The caret's moves, and selecting with the keyboard.

use crate::editor::core::{Pos, Selection, TITLE};
use crate::editor::slash::ListKey;
use crate::editor::view::Editor;
use gpui::*;

impl Editor {
    pub(super) fn set_caret(&mut self, p: Pos, extend: bool) {
        self.core.extra.clear();
        self.core.cell_sel = None;
        self.caret_row_end = None;
        if extend {
            self.core.sel.head = p;
        } else {
            self.core.sel = Selection::caret(p);
        }
        self.core.pending_marks = None;
        self.core.break_coalescing();
        self.marked = None;
        if extend {
            self.toolbar_hidden = false;
        }
    }

    fn move_h(&mut self, right: bool, word: bool, extend: bool) {
        let s = self.core.sel;
        // In a line that reads right to left the arrows follow the reading
        // direction: → goes back towards the line's start, on its right.
        let rtl = self.core.text_of(s.head.block).is_some_and(|t| {
            let o = s.head.offset.min(t.text.len());
            let start = t.text[..o].rfind('\n').map_or(0, |i| i + 1);
            crate::bidi::rtl_line(t.text[start..].split('\n').next().unwrap_or(""))
        });
        let right = right != rtl;
        if !extend && !s.is_collapsed() {
            let (a, b) = self.core.ordered();
            self.set_caret(if right { b } else { a }, false);
            return;
        }
        let h = s.head;
        let us = self.core.units();
        let Some(i) = us.iter().position(|u| u.id == h.block) else { return };
        if us[i].text {
            let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            // A wrap boundary is two caret stops: the end of the row above and
            // the start of the row below, at the same offset.
            let at_row_end = self.caret_row_end == Some((h.block, h.offset));
            let starts_row = self.cache.borrow().get(&h.block).is_some_and(|l| l.starts_row(h.offset));
            if !word && right && at_row_end {
                return self.set_caret(Pos::new(h.block, h.offset), extend);
            }
            if !word && !right && starts_row && !at_row_end && h.offset > 0 {
                self.set_caret(Pos::new(h.block, h.offset), extend);
                self.caret_row_end = Some((h.block, h.offset));
                return;
            }
            if right && h.offset < text.len() {
                let o = if word {
                    crate::editor::core::next_word(&text, h.offset)
                } else {
                    crate::editor::core::next_grapheme(&text, h.offset)
                };
                return self.set_caret(Pos::new(h.block, o), extend);
            }
            if !right && h.offset > 0 {
                let o = if word {
                    crate::editor::core::prev_word(&text, h.offset)
                } else {
                    crate::editor::core::prev_grapheme(&text, h.offset)
                };
                return self.set_caret(Pos::new(h.block, o), extend);
            }
        }
        if right {
            if let Some(n) = us.get(i + 1) {
                self.set_caret(Pos::new(n.id, 0), extend);
            }
        } else if i > 0 {
            let p = us[i - 1].id;
            let len = self.core.len_of(p);
            self.set_caret(Pos::new(p, len), extend);
        }
    }

    pub(super) fn move_v(&mut self, down: bool, extend: bool) {
        self.move_v_in(down, extend, false)
    }

    /// Vim's `j` / `k`: rows as ↑/↓ go, but a selection never turns into a block selection and
    /// nothing is added below the last line.
    pub(super) fn move_v_vim(&mut self, down: bool, extend: bool) {
        self.move_v_in(down, extend, true)
    }

    fn move_v_in(&mut self, down: bool, extend: bool, vim: bool) {
        let h = self.core.sel.head;
        let us = self.core.units_near(h.block);
        let Some(i) = us.iter().position(|u| u.id == h.block) else { return };
        let cache = self.cache.clone();
        let cache = cache.borrow();
        let goal = self
            .goal_x
            .or_else(|| {
                cache.get(&h.block).map(|l| {
                    if self.caret_row_end == Some((h.block, h.offset)) {
                        l.position_at_row_end(h.offset).x
                    } else {
                        l.position_for(h.offset).x
                    }
                })
            })
            .unwrap_or_default();
        if us[i].text
            && let Some(l) = cache.get(&h.block)
            && !l.rows.is_empty()
        {
            let ri = l.row_index_for_caret(h.offset, self.caret_row_end == Some((h.block, h.offset)));
            let target = if down { (ri + 1 < l.rows.len()).then_some(ri + 1) } else { ri.checked_sub(1) };
            if let Some(t) = target {
                let (o, at_row_end) = l.caret_in_row(t, goal);
                drop(cache);
                self.set_caret(Pos::new(h.block, o), extend);
                self.caret_row_end = at_row_end.then_some((h.block, o));
                self.goal_x = Some(goal);
                return;
            }
        }
        if extend && h.block != TITLE && !vim {
            drop(cache);
            // Past a table cell's first / last line it selects that one cell (Feishu).
            if let Some(s) = self.core.cell_edge_sel(h.block, down) {
                self.core.select_cells(s);
                self.goal_x = None;
                return;
            }
            let len = self.core.len_of(h.block);
            // At the edge of a block Shift+↑/↓ goes to the block edge first, then into block selection.
            if us[i].text && !down && h.offset > 0 {
                self.set_caret(Pos::new(h.block, 0), true);
            } else if us[i].text && down && h.offset < len {
                self.set_caret(Pos::new(h.block, len), true);
            } else {
                self.core.extend_into_blocks(down);
            }
            return;
        }
        // In a Table, ↑/↓ out of a cell keep its column instead of the reading order.
        let next = match self.core.cell_vertical(&us, i, down) {
            Some(k) => k.map(|k| &us[k]),
            None if down => us.get(i + 1),
            None => i.checked_sub(1).map(|k| &us[k]),
        };
        let p = match next {
            Some(u) if u.text => {
                let o = cache
                    .get(&u.id)
                    .filter(|l| !l.rows.is_empty())
                    .map(|l| l.index_in_row(if down { 0 } else { l.rows.len() - 1 }, goal))
                    .unwrap_or(0);
                Pos::new(u.id, o.min(self.core.len_of(u.id)))
            }
            Some(u) => Pos::new(u.id, 0),
            None if vim => return,
            None if down && h.block != TITLE => {
                drop(cache);
                let id = self.core.trailing_line();
                self.set_caret(Pos::new(id, 0), false);
                self.goal_x = None;
                return;
            }
            None if down => Pos::new(h.block, self.core.len_of(h.block)),
            None => Pos::new(h.block, 0),
        };
        drop(cache);
        self.set_caret(p, extend);
        self.goal_x = Some(goal);
    }

    fn line_edge(&mut self, end: bool, extend: bool) {
        let h = self.core.sel.head;
        let (o, at_row_end) = {
            let cache = self.cache.borrow();
            match cache.get(&h.block) {
                Some(l) if !l.rows.is_empty() => {
                    let ri = l.row_index_for_caret(h.offset, self.caret_row_end == Some((h.block, h.offset)));
                    let r = &l.rows[ri];
                    // The end of a wrapped row is a caret stop of its own: the
                    // caret stays on this row instead of the next one's start.
                    if end { (r.range.end, l.row_wraps(ri)) } else { (r.range.start, false) }
                }
                _ => {
                    if end {
                        (self.core.len_of(h.block), false)
                    } else {
                        (0, false)
                    }
                }
            }
        };
        self.set_caret(Pos::new(h.block, o), extend);
        self.caret_row_end = at_row_end.then_some((h.block, o));
    }

    pub(super) fn on_move_left(
        &mut self,
        _: &crate::editor::keymap::MoveLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Left, window, cx) {
            return;
        }
        if self.core.in_block_mode() {
            self.core.block_sel_horizontal(false);
        } else {
            self.goal_x = None;
            self.move_h(false, false, false);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_move_right(
        &mut self,
        _: &crate::editor::keymap::MoveRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Right, window, cx) {
            return;
        }
        if self.core.in_block_mode() {
            self.core.block_sel_horizontal(true);
        } else {
            self.goal_x = None;
            self.move_h(true, false, false);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_move_up(
        &mut self,
        _: &crate::editor::keymap::MoveUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Up, window, cx) {
            return;
        }
        if self.core.in_block_mode() {
            self.core.block_sel_move(false, false);
        } else {
            self.move_v(false, false);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_move_down(
        &mut self,
        _: &crate::editor::keymap::MoveDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Down, window, cx) {
            return;
        }
        if self.core.in_block_mode() {
            self.core.block_sel_move(true, false);
        } else {
            self.move_v(true, false);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_select_left(
        &mut self,
        _: &crate::editor::keymap::SelectLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        if !self.core.in_block_mode() {
            self.goal_x = None;
            self.move_h(false, false, true);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_select_right(
        &mut self,
        _: &crate::editor::keymap::SelectRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        if !self.core.in_block_mode() {
            self.goal_x = None;
            self.move_h(true, false, true);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_select_up(
        &mut self,
        _: &crate::editor::keymap::SelectUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        if self.core.in_block_mode() {
            self.core.block_sel_move(false, true);
        } else {
            self.move_v(false, true);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_select_down(
        &mut self,
        _: &crate::editor::keymap::SelectDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        if self.core.in_block_mode() {
            self.core.block_sel_move(true, true);
        } else {
            self.move_v(true, true);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_word_left(
        &mut self,
        _: &crate::editor::keymap::WordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.move_h(false, true, false);
        self.changed(window, cx);
    }

    pub(super) fn on_word_right(
        &mut self,
        _: &crate::editor::keymap::WordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.move_h(true, true, false);
        self.changed(window, cx);
    }

    pub(super) fn on_select_word_left(
        &mut self,
        _: &crate::editor::keymap::SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.move_h(false, true, true);
        self.changed(window, cx);
    }

    pub(super) fn on_select_word_right(
        &mut self,
        _: &crate::editor::keymap::SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.move_h(true, true, true);
        self.changed(window, cx);
    }

    pub(super) fn on_line_start(
        &mut self,
        _: &crate::editor::keymap::LineStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.line_edge(false, false);
        self.changed(window, cx);
    }

    pub(super) fn on_line_end(
        &mut self,
        _: &crate::editor::keymap::LineEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.line_edge(true, false);
        self.changed(window, cx);
    }

    pub(super) fn on_select_line_start(
        &mut self,
        _: &crate::editor::keymap::SelectLineStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.line_edge(false, true);
        self.changed(window, cx);
    }

    pub(super) fn on_select_line_end(
        &mut self,
        _: &crate::editor::keymap::SelectLineEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.core.in_block_mode() {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.goal_x = None;
        self.line_edge(true, true);
        self.changed(window, cx);
    }

    pub(super) fn on_page_up(
        &mut self,
        _: &crate::editor::keymap::PageUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page_key(false, false, window, cx)
    }

    pub(super) fn on_page_down(
        &mut self,
        _: &crate::editor::keymap::PageDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page_key(true, false, window, cx)
    }

    pub(super) fn on_select_page_up(
        &mut self,
        _: &crate::editor::keymap::SelectPageUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page_key(false, true, window, cx)
    }

    pub(super) fn on_select_page_down(
        &mut self,
        _: &crate::editor::keymap::SelectPageDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page_key(true, true, window, cx)
    }

    /// PageUp / PageDown: the page moves a screen less two lines, and the caret goes to where
    /// it was on the screen (Shift: the selection's end with it), as a browser's text does; with
    /// the page already at its top or end, to the document's start or end.
    fn page_key(&mut self, down: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.clear_block_sel();
        let vp = self.list.viewport_bounds();
        let h = self.core.sel.head;
        let caret = self
            .cache
            .borrow()
            .get(&h.block)
            .map(|l| {
                let p = if self.caret_row_end == Some((h.block, h.offset)) {
                    l.position_at_row_end(h.offset)
                } else {
                    l.position_for(h.offset)
                };
                point(p.x, p.y + px(4.))
            })
            .filter(|p| vp.contains(p));
        let x = self.goal_x.or(caret.map(|p| p.x)).unwrap_or(vp.left());
        // (a caret out of sight: the line nearest the edge the page comes in from)
        let at = point(x, caret.map_or(if down { vp.top() + px(8.) } else { vp.bottom() - px(8.) }, |p| p.y));
        let before = self.list.scroll_px_offset_for_scrollbar().y;
        let step = (vp.size.height - px(48.)).max(px(48.));
        self.list.scroll_by(if down { step } else { -step });
        cx.notify();
        // The page is laid out at its new place the frame after next.
        cx.on_next_frame(window, move |_, window, cx| {
            cx.on_next_frame(window, move |e, window, cx| e.page_land(down, extend, at, before, window, cx))
        });
    }

    fn page_land(
        &mut self,
        down: bool,
        extend: bool,
        at: Point<Pixels>,
        before: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved = (self.list.scroll_px_offset_for_scrollbar().y - before).abs() >= px(1.);
        let p = if moved { self.pos_at(at) } else { None };
        match p {
            Some((p, row_end)) => {
                self.set_caret(p, extend);
                self.caret_row_end = row_end.then_some((p.block, p.offset));
                self.goal_x = Some(at.x);
            }
            None if down => {
                let Some(id) = self.core.units().last().map(|u| u.id) else { return };
                let len = self.core.len_of(id);
                self.set_caret(Pos::new(id, len), extend);
                self.goal_x = None;
            }
            None => {
                self.set_caret(Pos::new(TITLE, 0), extend);
                self.goal_x = None;
            }
        }
        self.changed(window, cx);
    }

    pub(super) fn on_doc_start(
        &mut self,
        _: &crate::editor::keymap::DocStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.clear_block_sel();
        self.goal_x = None;
        self.set_caret(Pos::new(TITLE, 0), false);
        self.changed(window, cx);
    }

    pub(super) fn on_doc_end(
        &mut self,
        _: &crate::editor::keymap::DocEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.clear_block_sel();
        self.goal_x = None;
        if let Some(u) = self.core.units().last() {
            let len = self.core.len_of(u.id);
            self.set_caret(Pos::new(u.id, len), false);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_select_to_doc_start(
        &mut self,
        _: &crate::editor::keymap::SelectToDocStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.block_sel_to_edge(false);
        self.changed(window, cx);
    }

    pub(super) fn on_select_to_doc_end(
        &mut self,
        _: &crate::editor::keymap::SelectToDocEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.list_menu_key(ListKey::CloseAndPass, window, cx);
        self.core.block_sel_to_edge(true);
        self.changed(window, cx);
    }
}
