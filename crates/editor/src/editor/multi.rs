//! Several carets and selections at once, made with the mouse. The rows they fall on are the ones
//! drawn, so a column of carets follows what is seen.

use super::core::{Pos, Selection};
use super::view::Editor;
use gpui::*;
use std::ops::Range;

pub(super) struct MultiDrag {
    origin: Point<Pixels>,
    anchor: Pos,
    base: Vec<Selection>,
    column: bool,
    middle: bool,
    moved: bool,
}

impl Editor {
    pub(super) fn restore_multi_ime(&mut self) -> bool {
        let Some((before, generation)) = self.multi_ime.take() else { return false };
        if generation != self.core.generation {
            return false;
        }
        self.core = *before;
        self.core.generation = generation.wrapping_add(1);
        self.marked = None;
        true
    }

    pub(super) fn multi_allowed(&self) -> bool {
        !self.read_only
            && !self.vim_enabled()
            && !self.core.in_block_mode()
            && self.core.cell_sel.is_none()
            && !self.core.is_in_table(self.core.sel.head.block)
    }

    fn remember_wrap(&mut self) {
        if self.core.extra.is_empty() {
            self.multi_ends.clear();
        }
        if let Some((id, offset)) = self.caret_row_end {
            let p = Pos::new(id, offset);
            if !self.multi_ends.contains(&p) {
                self.multi_ends.push(p);
            }
        }
    }

    pub(super) fn multi_key(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || !self.multi_allowed() || self.marked.is_some() {
            return;
        }
        self.slash = None;
        self.core.break_coalescing();
        self.core.pending_marks = None;
        match action {
            "next" => self.core.add_next_occurrence(),
            "split" => self.split_rows(),
            _ => {
                self.remember_wrap();
                let mut all = self.core.selections();
                let old = self.core.sel;
                self.move_v(action == "below", false);
                if self.core.text_of(self.core.sel.head.block).is_some()
                    && !self.core.is_in_table(self.core.sel.head.block)
                {
                    all.push(self.core.sel);
                } else {
                    self.core.sel = old;
                }
                self.core.set_selections(all);
            }
        }
        self.toolbar_hidden = self.core.sel.is_collapsed();
        self.changed(window, cx);
    }

    fn split_rows(&mut self) {
        let us = self.core.units();
        let mut out = Vec::new();
        let cache = self.cache.borrow();
        for s in self.core.selections() {
            if s.is_collapsed() {
                out.push(s);
                continue;
            }
            let first = out.len();
            for u in us.iter().filter(|u| u.text && u.scope.is_none()) {
                let Some(r) = self.core.selection_range(s, u.id, &us) else { continue };
                let Some(t) = self.core.text_of(u.id) else { continue };
                let mut add = |row: Range<usize>| {
                    let start = r.start.max(row.start);
                    let end = r.end.min(row.end);
                    if start < end || (row.is_empty() && r.start <= start && start <= r.end) {
                        out.push(Selection { anchor: Pos::new(u.id, start), head: Pos::new(u.id, end) });
                    }
                };
                if let Some(l) = cache.get(&u.id).filter(|l| !l.rows.is_empty()) {
                    for row in &l.rows {
                        add(row.range.clone());
                    }
                } else {
                    // Virtualized blocks without a shaped layout still have hard lines.
                    let mut at = 0;
                    for line in t.text.split('\n') {
                        add(at..at + line.len());
                        at += line.len() + 1;
                    }
                }
            }
            if out.len() > first && out[first].anchor == s.head {
                out[first..].reverse();
            }
        }
        drop(cache);
        self.core.set_selections(out);
    }

    pub(super) fn start_multi(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let middle = ev.button == MouseButton::Middle;
        if !(middle || ev.modifiers.alt) || !self.multi_allowed() || self.marked.is_some() {
            return false;
        }
        let Some((anchor, end)) = self.pos_at(ev.position) else { return false };
        if self.core.text_of(anchor.block).is_none() || self.core.is_in_table(anchor.block) {
            return false;
        }
        let column = middle || ev.modifiers.shift;
        if !middle {
            self.remember_wrap();
            self.multi_ends.retain(|p| *p != anchor);
            if end {
                self.multi_ends.push(anchor);
            }
        }
        self.multi_drag =
            Some(MultiDrag { origin: ev.position, anchor, base: self.core.selections(), column, middle, moved: false });
        if !middle {
            window.focus(&self.focus, cx);
            self.core.break_coalescing();
            self.core.pending_marks = None;
            self.slash = None;
            self.toolbar_hidden = true;
            if column {
                self.core.set_selections(vec![Selection::caret(anchor)]);
            } else {
                self.core.add_caret(anchor);
            }
            self.caret_row_end = end.then_some((anchor.block, anchor.offset));
            self.changed_preserving_viewport(window, cx);
        }
        true
    }

    pub(super) fn drag_multi(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.multi_drag.as_mut() else { return false };
        if ev.pressed_button != Some(if d.middle { MouseButton::Middle } else { MouseButton::Left }) {
            self.multi_drag = None;
            return false;
        }
        let p = ev.position;
        let a = d.origin;
        if !d.moved && (a.x - p.x).abs() + (a.y - p.y).abs() < px(3.) {
            return true;
        }
        d.moved = true;
        let mut ranges = Vec::new();
        if d.column {
            self.multi_ends.clear();
            let cache = self.cache.borrow();
            for u in self.core.units().into_iter().filter(|u| u.text && u.scope.is_none()) {
                let Some(l) = cache.get(&u.id) else { continue };
                for (i, row) in l.rows.iter().enumerate() {
                    let top = l.bounds.top() + row.y;
                    if top > p.y.max(a.y) || top + row.h <= p.y.min(a.y) {
                        continue;
                    }
                    let anchor = Pos::new(u.id, l.index_in_row(i, a.x));
                    let (offset, end) = l.caret_in_row(i, p.x);
                    let head = Pos::new(u.id, offset);
                    if end {
                        self.multi_ends.push(head);
                    }
                    ranges.push(Selection { anchor, head });
                }
            }
            if p.y < a.y {
                ranges.reverse();
            }
        } else {
            let anchor = d.anchor;
            ranges.clone_from(&d.base);
            let Some((head, _)) = self.pos_at(p) else { return true };
            if self.core.text_of(head.block).is_none() || self.core.is_in_table(head.block) {
                return true;
            }
            ranges.push(Selection { anchor, head });
        }
        if !ranges.is_empty() {
            window.focus(&self.focus, cx);
            self.core.break_coalescing();
            self.toolbar_hidden = true;
            self.slash = None;
            self.core.pending_marks = None;
            self.core.set_selections(ranges);
            let h = self.core.sel.head;
            self.caret_row_end = self.multi_ends.contains(&h).then_some((h.block, h.offset));
            self.changed_preserving_viewport(window, cx);
        }
        true
    }

    pub(super) fn middle_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.start_multi(ev, window, cx);
    }

    pub(super) fn finish_multi(&mut self) -> bool {
        let moved = self.multi_drag.take().is_some_and(|d| d.moved);
        if moved {
            self.toolbar_hidden = self.core.sel.is_collapsed();
        }
        moved
    }
}
