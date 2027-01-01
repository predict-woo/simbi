//! Dragging in a table: selecting cells, moving rows and columns, and setting widths.

use crate::editor::core::Selection;
use crate::editor::reveal::Reveal;
use crate::editor::table::BAR;
use crate::editor::table_ops::{CellSel, CellSelKind};
use crate::editor::view::Editor;
use crate::model::{BlockId, Table};
use gpui::*;
use std::time::Instant;

pub(crate) enum Drag {
    /// Dragging the right border of column `col`, the table drawn in a text column `avail` wide.
    Resize { table: BlockId, col: usize, x0: f32, w0: f32, live: f32, avail: f32 },
    /// Extending a row / column selection along its bar.
    Bars { table: BlockId, cols: bool },
    /// Moving the selected lines `a..=b`, pressed on line `line`. It starts
    /// once the pointer is more than 2px from `from`; a press that never
    /// moves selects just `line`.
    Move {
        table: BlockId,
        cols: bool,
        line: usize,
        a: usize,
        b: usize,
        from: Point<Pixels>,
        at: Point<Pixels>,
        started: bool,
        drop: Option<TableDrop>,
    },
    /// the fill handle: the selected range's corner dragged; `to` the slot the cells would carry on to
    /// (down or up first, else right or left; None while the pointer is still over the range).
    Fill { table: BlockId, to: Option<(usize, usize)> },
}

/// Lines `a..=b` of `table` carried `off` along it with the pointer; `lo..hi` is where they are
/// at rest, from the grid's corner (across the columns or down the rows).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lift {
    pub(crate) table: BlockId,
    pub(crate) cols: bool,
    pub(crate) a: usize,
    pub(crate) b: usize,
    pub(crate) off: Pixels,
    pub(crate) lo: Pixels,
    pub(crate) hi: Pixels,
}

/// Where moving lines would go: before line boundary `to`, with the 2px
/// indicator `off` px from the grid's left (columns) or top (rows).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TableDrop {
    pub(crate) to: usize,
    pub(crate) off: Pixels,
}

impl Drag {
    pub(crate) fn table(&self) -> BlockId {
        match self {
            Drag::Resize { table, .. }
            | Drag::Bars { table, .. }
            | Drag::Move { table, .. }
            | Drag::Fill { table, .. } => *table,
        }
    }
}

impl Editor {
    /// A text drag that reaches another cell of its table selects cells
    /// instead; back in the first cell it is a text selection again. True
    /// while cells are selected.
    pub(crate) fn cell_drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some((table, ar, ac)) = self.core.cell_of(self.core.sel.anchor.block) else { return false };
        let ours = self.core.cell_sel.is_some_and(|s| s.table == table);
        let Some((r, c)) = self.slot_at(table, p, ours) else { return false };
        let Some(t) = self.core.table(table) else { return false };
        let head = t.origin(r, c);
        if head == (ar, ac) {
            if ours {
                self.core.cell_sel = None;
                cx.notify();
            }
            return false;
        }
        let s = CellSel { table, anchor: (ar, ac), head, kind: CellSelKind::Range };
        if self.core.cell_sel != Some(s) {
            self.core.sel = Selection::caret(self.core.sel.anchor);
            self.core.block_sel = None;
            self.core.cell_sel = Some(s);
            self.menu = None;
            cx.notify();
        }
        true
    }

    /// Mouse down on segment `i` of a bar: select that row / column (shift
    /// extends) and follow the pointer along the bar. On an already selected
    /// segment it picks the selected lines up to move them instead.
    pub(super) fn bar_down(
        &mut self,
        table: BlockId,
        cols: bool,
        i: usize,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (p, shift) = (ev.position, ev.modifiers.shift);
        window.focus(&self.focus, cx);
        self.menu = None;
        self.slash = None;
        self.toolbar_hidden = false;
        self.tables.danger = false;
        self.tables.insert = None;
        let kind = if cols { CellSelKind::Cols } else { CellSelKind::Rows };
        let head = if cols { (0, i) } else { (i, 0) };
        if !shift
            && self.core.cell_sel.is_some_and(|s| s.kind == kind)
            && let Some((t, r)) = self.core.cell_range()
            && t == table
        {
            let (a, b) = if cols { (r.left, r.right) } else { (r.top, r.bottom) };
            if (a..=b).contains(&i) {
                self.tables.drag =
                    Some(Drag::Move { table, cols, line: i, a, b, from: p, at: p, started: false, drop: None });
                cx.notify();
                return;
            }
        }
        let anchor = match self.core.cell_sel {
            Some(s) if shift && s.table == table && s.kind == kind => s.anchor,
            _ => head,
        };
        self.core.select_cells(CellSel { table, anchor, head, kind });
        self.tables.drag = Some(Drag::Bars { table, cols });
        cx.notify();
    }

    /// Mouse down on a line's grip (shown on its bar segment while hovered, as Feishu's): that line (or the selected lines it is one of) is picked up at once to
    /// move; a press that never moves just selects it.
    pub(super) fn grip_down(
        &mut self,
        table: BlockId,
        cols: bool,
        i: usize,
        p: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.menu = None;
        self.slash = None;
        self.tables.danger = false;
        self.tables.insert = None;
        let kind = if cols { CellSelKind::Cols } else { CellSelKind::Rows };
        let held = self.core.cell_sel.is_some_and(|s| s.kind == kind)
            && self.core.cell_range().is_some_and(|(t, r)| {
                t == table && if cols { (r.left..=r.right).contains(&i) } else { (r.top..=r.bottom).contains(&i) }
            });
        if !held {
            let head = if cols { (0, i) } else { (i, 0) };
            self.core.select_cells(CellSel { table, anchor: head, head, kind });
        }
        let Some((_, r)) = self.core.cell_range() else { return };
        let (a, b) = if cols { (r.left, r.right) } else { (r.top, r.bottom) };
        self.tables.drag = Some(Drag::Move { table, cols, line: i, a, b, from: p, at: p, started: false, drop: None });
        cx.notify();
    }

    /// While lines move, how far they are carried with the pointer (along the table only, kept
    /// within it), from last frame's bar segments.
    fn table_lift(&self) -> Option<Lift> {
        let &Some(Drag::Move { table, cols, a, b, from, at, started: true, .. }) = &self.tables.drag else {
            return None;
        };
        let geo = self.tables.geo.borrow();
        let n = (0..).take_while(|i| geo.contains_key(&(table, cols, *i))).count();
        let (first, last) = (geo.get(&(table, cols, 0))?, geo.get(&(table, cols, n.checked_sub(1)?))?);
        let (sa, sb) = (geo.get(&(table, cols, a))?, geo.get(&(table, cols, b))?);
        let o = point(geo.get(&(table, false, 0))?.left(), geo.get(&(table, true, 0))?.top());
        let d = if cols { at.x - from.x } else { at.y - from.y };
        let (min, max) = if cols {
            (first.left() - sa.left(), last.right() - sb.right())
        } else {
            (first.top() - sa.top(), last.bottom() - sb.bottom())
        };
        let (lo, hi) = if cols { (sa.left() - o.x, sb.right() - o.x) } else { (sa.top() - o.y, sb.bottom() - o.y) };
        Some(Lift { table, cols, a, b, off: d.max(min).min(max), lo, hi })
    }

    pub(crate) fn table_drag_move(
        &mut self,
        p: Point<Pixels>,
        pressed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !pressed {
            return self.end_table_drag(window, cx);
        }
        if let Some(Drag::Resize { x0, w0, live, .. }) = &mut self.tables.drag {
            *live = (*w0 + f32::from(p.x) - *x0).max(Table::MIN_WIDTH);
            cx.notify();
        } else if let Some(Drag::Bars { table, cols }) = self.tables.drag
            && let Some((r, c)) = self.slot_at(table, p, true)
            && let Some(s) = &mut self.core.cell_sel
            && s.table == table
        {
            let head = if cols { (0, c) } else { (r, 0) };
            if s.head != head {
                s.head = head;
                cx.notify();
            }
        } else if let Some(Drag::Fill { table, .. }) = self.tables.drag {
            let to = self.fill_target(table, p);
            if let Some(Drag::Fill { to: t, .. }) = &mut self.tables.drag
                && *t != to
            {
                *t = to;
                cx.notify();
            }
        } else if let Some(Drag::Move { from, at, started, .. }) = &mut self.tables.drag {
            *at = p;
            if !*started && ((p.x - from.x).abs() > px(2.) || (p.y - from.y).abs() > px(2.)) {
                *started = true;
                self.toolbar_hidden = true;
            }
            self.update_table_drop();
            cx.notify();
        }
    }

    fn update_table_drop(&mut self) {
        if let Some(l) = self.table_lift() {
            self.tables.lift = Some(l)
        }
        let Some(Drag::Move { table, cols, a, b, at, started: true, .. }) = self.tables.drag else { return };
        let d = self.table_drop_at(table, cols, a, b, at);
        if let Some(Drag::Move { drop, .. }) = &mut self.tables.drag {
            *drop = d;
        }
    }

    /// Where lines `a..=b` would go with the pointer at `p`, from last
    /// frame's bar segments.
    fn table_drop_at(&self, table: BlockId, cols: bool, a: usize, b: usize, p: Point<Pixels>) -> Option<TableDrop> {
        let hot = px(20.);
        let t = self.core.table(table)?;
        let geo = self.tables.geo.borrow();
        let segs = |c: bool| (0..).map_while(|i| geo.get(&(table, c, i)).copied()).collect::<Vec<_>>();
        let (cs, rs) = (segs(true), segs(false));
        let (c0, r0) = (*cs.first()?, *rs.first()?);
        let (left, right, top, bottom) = (c0.left(), cs.last()?.right(), r0.top(), rs.last()?.bottom());
        let view = self.list.viewport_bounds();
        if p.x < left - hot || p.x > right.min(view.right()) || p.y < top - hot || p.y > bottom + hot {
            return None;
        }
        let lines = if cols { &cs } else { &rs };
        let n = lines.len();
        let edge = |m: usize, after: bool| {
            let s = lines[m];
            let off = match (cols, after) {
                (true, false) => s.left() - c0.left() + px(BAR - 1.),
                (true, true) => s.right() - c0.left() + px(BAR),
                (false, false) => s.top() - r0.top() + px(BAR - 1.),
                (false, true) => s.bottom() - r0.top() + px(BAR),
            };
            TableDrop { to: m + after as usize, off }
        };
        // Next to the moving lines themselves: no move.
        let stays = |d: &TableDrop| (a..=b + 1).contains(&d.to);
        // Within 20px of the table's start / end edge: the first / last line
        // (the right edge counts from 20px inside the table).
        let (v, lo, hi) = if cols { (p.x, left, right - hot) } else { (p.y, top, bottom) };
        let zone = if (v - lo).abs() <= hot {
            Some(edge(0, false))
        } else if (hi - v).abs() <= hot {
            Some(edge(n - 1, true))
        } else {
            None
        };
        if let Some(d) = zone.filter(|d| !stays(d)) {
            return Some(d);
        }
        // Otherwise within 20px of a side of the cell under the pointer; up
        // to 26px above / left of the table counts as its first row / column.
        let fix = |v: Pixels, o: Pixels| if v < o && v >= o - px(26.) { o } else { v };
        let (x, y) = (fix(p.x, left), fix(p.y, top));
        let r = rs.iter().position(|s| y >= s.top() && y < s.bottom())?;
        let c = cs.iter().position(|s| x >= s.left() && x < s.right())?;
        let (or, oc) = t.origin(r, c);
        let cell = &t.rows[or][oc];
        let (i, span) = if cols { (oc, cell.colspan) } else { (or, cell.rowspan) };
        let last = (i + span.max(1) as usize - 1).min(n - 1);
        let (lo, hi) =
            if cols { (lines[i].left(), lines[last].right()) } else { (lines[i].top(), lines[last].bottom()) };
        let d = if (v - lo).abs() <= hot {
            edge(i, false)
        } else if (hi - v).abs() <= hot {
            edge(last, true)
        } else {
            return None;
        };
        // `checkCanDrop`: lines can't go into the middle of a merged cell.
        let e = d.to;
        let across = if cols { t.rows.len() } else { t.ncols() };
        let splits =
            e > 0 && e < n && (0..across).any(|k| if cols { t.origin(k, e).1 != e } else { t.origin(e, k).0 != e });
        (!splits && !stays(&d)).then_some(d)
    }

    /// While lines are moved with the pointer within 20px of the page's top
    /// or bottom edge, the page scrolls 6px every 10ms.
    pub(crate) fn table_autoscroll(&mut self, window: &mut Window) {
        self.update_table_drop();
        let dir = match &self.tables.drag {
            Some(Drag::Move { started: true, at, .. }) => {
                let v = self.list.viewport_bounds();
                if at.y < v.top() + px(20.) {
                    -1.
                } else if at.y > v.bottom() - px(20.) {
                    1.
                } else {
                    0.
                }
            }
            _ => 0.,
        };
        if dir == 0. {
            self.tables.scrolled = None;
            return;
        }
        let now = Instant::now();
        let dt = self.tables.scrolled.map_or(0., |t| (now - t).as_secs_f32().min(0.05));
        self.tables.scrolled = Some(now);
        self.list.scroll_by(px(dir * 600. * dt));
        window.request_animation_frame();
    }

    pub(crate) fn end_table_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.tables.drag.take() else { return };
        self.tables.scrolled = None;
        self.tables.lift = None;
        match d {
            Drag::Resize { table, col, live, w0, avail, .. } if live.round() != w0.round() => {
                let Some(t) = self.core.table(table) else { return cx.notify() };
                let widths = self.table_widths(table, t, avail);
                if !self.core.table_set_width_from(table, col, live, widths) {
                    return cx.notify();
                }
                self.changed_preserving_viewport(window, cx);
                self.hold_long_table(table);
            }
            Drag::Move { table, cols, started: true, drop, .. } => {
                self.toolbar_hidden = false;
                if let Some(d) = drop
                    && self.core.table_move_selected(d.to)
                {
                    self.changed_preserving_viewport(window, cx);
                    if cols {
                        self.hold_long_table(table);
                    }
                }
            }
            Drag::Fill { to: Some(to), .. } => self.table_fill(to, fdl_core::table::fill::Fill::Series, window, cx),
            // A click on a selected segment selects just its line.
            Drag::Move { table, cols, line, .. } => {
                let head = if cols { (0, line) } else { (line, 0) };
                let kind = if cols { CellSelKind::Cols } else { CellSelKind::Rows };
                self.core.select_cells(CellSel { table, anchor: head, head, kind });
            }
            _ => {}
        }
        cx.notify();
    }

    /// A long table's rows above the page are about to be measured again: the row at its top stays there.
    fn hold_long_table(&mut self, table: BlockId) {
        if !self.tables.rows.borrow().contains_key(&table) {
            return;
        }
        let top = self.list.viewport_bounds().top();
        let geo = self.tables.geo.borrow();
        let at = (0..).map_while(|r| geo.get(&(table, false, r)).map(|b| (r, *b))).find(|(_, b)| b.bottom() > top);
        let hold = at.filter(|(r, b)| *r > 0 && b.top() <= top + px(200.)).and_then(|(r, _)| {
            let id = self.core.table(table)?.rows.get(r)?.iter().find_map(|c| c.blocks.first())?.id;
            Some((id, f32::from(self.block_bounds.borrow().get(&id)?.top() - top)))
        });
        drop(geo);
        if let Some((id, y)) = hold {
            self.reveal = Some((Reveal::Keep(id, 0., y), 0));
        }
    }

    /// While a column is resized or lines are moved, a layer over the page keeps the cursor.
    pub(crate) fn table_drag_overlay(&self) -> Option<AnyElement> {
        let layer = |c: CursorStyle| div().id("table-drag-overlay").absolute().inset_0().occlude().cursor(c);
        let el = match &self.tables.drag {
            Some(Drag::Resize { .. }) => layer(CursorStyle::ResizeLeftRight),
            Some(Drag::Move { started: true, .. }) => layer(CursorStyle::ClosedHand),
            Some(Drag::Fill { .. }) => layer(CursorStyle::Crosshair),
            _ => return None,
        };
        Some(deferred(el).with_priority(crate::design::layer::LIFT).into_any_element())
    }
}
