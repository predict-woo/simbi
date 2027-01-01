//! The mouse in the page: placing the caret, selecting, and what is under it.

use crate::editor::core::{Pos, TITLE};
use crate::editor::view::{CtxKind, Editor, Menu};
use crate::model::BlockId;
use crate::rich_text::layout::hit_test;
use gpui::*;

/// The marquee, as in Feishu: a drag that starts in the page's margin draws a box and selects the blocks it spans.
#[derive(Clone, Copy)]
pub(super) struct Marquee {
    /// Where it was pressed, and the page's scroll then (the box's corner moves with the page).
    pub(crate) from: Point<Pixels>,
    pub(crate) scroll: Pixels,
    /// The block nearest the press: the selection's anchor.
    pub(crate) anchor: BlockId,
    /// Past the few points a click may wander: drawing.
    pub(crate) on: bool,
    pub(crate) at: Point<Pixels>,
}

impl Editor {
    /// The text position under `p`, and whether it is the end of a wrapped row
    /// (the caret is drawn there rather than at the next row's start).
    pub(super) fn pos_at(&self, p: Point<Pixels>) -> Option<(Pos, bool)> {
        let us = self.core.units();
        let atomic = {
            let bb = self.block_bounds.borrow();
            us.iter().filter(|u| !u.text).find(|u| bb.get(&u.id).is_some_and(|b| b.contains(&p))).map(|u| u.id)
        };
        if let Some(id) = atomic {
            return Some((Pos::new(id, 0), false));
        }
        // A pinned header row covers the rows scrolled under it.
        let pinned = self.tables.stuck.borrow().iter().find(|(_, b)| b.contains(&p)).map(|(t, _)| *t);
        let ids: Vec<BlockId> = match pinned.and_then(|t| self.core.table(t)) {
            Some(t) => crate::editor::table::first_row_text(t),
            None => us.iter().filter(|u| u.text).map(|u| u.id).collect(),
        };
        let (mut pos, mut at_row_end) = hit_test(&self.cache, p, &ids)?;
        // In a tall row, the nearest text can belong to a different cell.
        // Resolve the clicked grid slot first so a click starts in that cell.
        if let Some((table, _, _)) = self.core.cell_of(pos.block)
            && let Some((r, c)) = self.slot_at(
                table,
                if pinned == Some(table) {
                    self.tables.geo.borrow().get(&(table, false, 0)).map(|b| point(p.x, b.center().y)).unwrap_or(p)
                } else {
                    p
                },
                false,
            )
            && let Some(t) = self.core.table(table)
        {
            let (r, c) = t.origin(if pinned == Some(table) { 0 } else { r }, c);
            let cell_ids: Vec<_> =
                ids.iter().copied().filter(|id| self.core.cell_of(*id) == Some((table, r, c))).collect();
            if let Some((cell_pos, cell_row_end)) = hit_test(&self.cache, p, &cell_ids) {
                let last = cell_ids.iter().rev().find(|id| self.cache.borrow().contains_key(id)).copied();
                (pos, at_row_end) = if let Some(id) = last
                    && self.cache.borrow().get(&id).is_some_and(|l| p.y > l.bounds.bottom())
                {
                    (Pos::new(id, self.core.len_of(id)), false)
                } else {
                    (cell_pos, cell_row_end)
                };
            }
        }
        Some((Pos::new(pos.block, pos.offset.min(self.core.len_of(pos.block))), at_row_end))
    }

    pub(crate) fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_multi_ime();
        if self.start_multi(ev, window, cx) {
            return;
        }
        self.multi_drag = None;
        self.multi_ends.clear();
        self.core.extra.clear();
        window.focus(&self.focus, cx);
        self.menu = None;
        self.menu_hovered = false;
        self.slash = None;
        self.toolbar_hidden = false;
        self.marked = None;
        self.tables.danger = false;
        self.hide_link_card(cx);
        self.link_ui.click = None;
        self.gap_press = None;
        self.marquee = None;
        // A click puts the caret where it lands, off the middle.
        self.tw_centred = false;
        self.brush_press();
        if ev.click_count == 1 && !ev.modifiers.shift && self.gap_at(ev.position).is_some() {
            // The paragraph comes on release (a drag inserts nothing).
            self.gap_press = Some(ev.position);
            self.core.clear_block_sel();
            return cx.notify();
        }
        let Some((pos, at_row_end)) = self.pos_at(ev.position) else { return };
        // A press on a cell's left edge selects that one cell (Feishu).
        if ev.click_count == 1
            && !ev.modifiers.shift
            && let Some(s) = self.cell_edge_at(pos.block, ev.position)
        {
            self.core.select_cells(s);
            self.goal_x = None;
            self.dragging = false;
            self.restart_blink(window, cx);
            return cx.notify();
        }
        let eq = self.cache.borrow().get(&pos.block).and_then(|l| l.equation_at(ev.position));
        if let Some(ix) = eq
            && !ev.modifiers.shift
            && !self.read_only
        {
            // Keep the root's focus tracking from taking focus back.
            window.prevent_default();
            return self.open_equation_editor(Pos::new(pos.block, ix), window, cx);
        }
        if ev.click_count == 1 && !ev.modifiers.shift {
            self.link_press(ev);
        }
        self.core.clear_block_sel();
        self.goal_x = None;
        let text = self.core.text_of(pos.block).map(|t| t.text.clone()).unwrap_or_default();
        if ev.modifiers.shift {
            self.set_caret(pos, true);
            self.cell_drag_to(ev.position, cx);
        } else if ev.click_count == 2 && !text.is_empty() {
            let r = crate::editor::core::word_at(&text, pos.offset);
            self.set_caret(Pos::new(pos.block, r.start), false);
            self.core.sel.head = Pos::new(pos.block, r.end);
        } else if ev.click_count >= 3 {
            self.set_caret(Pos::new(pos.block, 0), false);
            self.core.sel.head = Pos::new(pos.block, text.len());
        } else {
            self.set_caret(pos, false);
            self.caret_row_end = at_row_end.then_some((pos.block, pos.offset));
        }
        // A click out of a `$x$` typed delimiters first makes it an equation.
        if self.core.equation_on_leave() {
            self.changed_preserving_viewport(window, cx);
        }
        self.dragging = ev.click_count == 1;
        // Beside the text column a drag selects blocks instead (the caret above is a click's).
        if self.dragging && !ev.modifiers.shift && self.beside_column(ev.position) {
            self.marquee = self.top_block_near(ev.position.y).map(|anchor| Marquee {
                from: ev.position,
                scroll: self.list.scroll_px_offset_for_scrollbar().y,
                anchor,
                on: false,
                at: ev.position,
            });
        }
        self.restart_blink(window, cx);
        cx.notify();
    }

    /// Right-click on the page: the menu for what was hit.
    ///
    /// The selection rule is the one browsers keep getting wrong: a click
    /// *inside* the selection keeps it, anywhere else moves the caret and
    /// clears it. The menu then matches what its items will act on, and
    /// copy / cut never act on something the user can't see selected.
    pub(crate) fn on_right_click(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_multi_ime();
        // The page's own click handling must not also run.
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        // A context menu replaces whatever was open, like any other click.
        self.menu = None;
        self.spell.menu = None;
        self.menu_hovered = false;
        self.slash = None;
        self.marked = None;
        self.hide_link_card(cx);
        if self.read_only {
            // Nothing to change, but what is selected can still be copied.
            let Some((pos, _)) = self.pos_at(ev.position) else { return cx.notify() };
            let sel = self.core.selection_holds(pos);
            self.menu = Some(Menu::Ctx { pos: self.rel(ev.position), kind: CtxKind::ReadOnly { sel }, sub: None });
            return cx.notify();
        }
        self.dragging = false;
        self.gap_press = None;
        self.tables.danger = false;
        let Some((pos, at_row_end)) = self.pos_at(ev.position) else { return cx.notify() };
        // A table cell: row / column operations act on the slot under the pointer,
        // so the cell selection is left as it is (a multi-cell selection the
        // click sits inside stays, for Merge cells).
        if let Some((block, row, col)) = self.core.cell_of(pos.block) {
            self.menu =
                Some(Menu::Ctx { pos: self.rel(ev.position), kind: CtxKind::Cell { block, row, col }, sub: None });
            return cx.notify();
        }
        // Nothing to put a caret in (image, file, divider, ...): the block menu
        // already has Cut / Copy / Delete and Add below for those.
        // The title is text too, though no block.
        if pos.block != TITLE && !self.core.block(pos.block).is_some_and(|b| b.kind.has_text()) {
            return self.open_block_menu(pos.block, false, window, cx);
        }
        let in_sel = self.core.selection_holds(pos);
        // A word with a wavy line: selected, its corrections on top of the menu.
        if !in_sel && self.spell_right_click(pos, self.rel(ev.position), window, cx) {
            return;
        }
        if !in_sel {
            self.core.clear_block_sel();
            self.set_caret(pos, false);
            self.caret_row_end = at_row_end.then_some((pos.block, pos.offset));
            self.restart_blink(window, cx);
        }
        let kind = if in_sel { CtxKind::Selection } else { CtxKind::Caret };
        self.menu = Some(Menu::Ctx { pos: self.rel(ev.position), kind, sub: None });
        cx.notify();
    }

    pub(crate) fn drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_at = Some(p);
        if self.marquee.is_some() {
            return self.marquee_to(p, cx);
        }
        if self.cell_drag_to(p, cx) {
            return;
        }
        if let Some((pos, at_row_end)) = self.pos_at(p)
            && pos != self.core.sel.head
        {
            self.core.sel.head = pos;
            // Dragging to the end of a line selects up to its last character.
            self.caret_row_end = at_row_end.then_some((pos.block, pos.offset));
            cx.notify();
        }
    }

    /// Whether `p` is in the page's margin, beside every top-level block as drawn (the handles'
    /// lane included): a drag from there is a marquee.
    fn beside_column(&self, p: Point<Pixels>) -> bool {
        let bb = self.block_bounds.borrow();
        let (l, r) = self
            .core
            .doc
            .blocks
            .iter()
            .filter_map(|b| bb.get(&b.id))
            .fold((f32::MAX, f32::MIN), |(l, r), b| (l.min(f32::from(b.left())), r.max(f32::from(b.right()))));
        l <= r && self.list.viewport_bounds().contains(&p) && (f32::from(p.x) < l - 4. || f32::from(p.x) > r + 4.)
    }

    /// The top-level block drawn at height `y`, or the nearest one above or below.
    fn top_block_near(&self, y: Pixels) -> Option<BlockId> {
        let bb = self.block_bounds.borrow();
        let y = f32::from(y);
        self.core
            .doc
            .blocks
            .iter()
            .filter_map(|b| bb.get(&b.id).map(|r| (b.id, r)))
            .min_by(|(_, a), (_, b)| {
                let d = |r: &Bounds<Pixels>| (f32::from(r.top()) - y).max(y - f32::from(r.bottom())).max(0.);
                d(a).total_cmp(&d(b))
            })
            .map(|(id, _)| id)
    }

    /// A marquee's drag: past a few points the box draws, and the blocks from the one it started
    /// by to the one under the pointer are selected (Feishu), for Delete, Drag, Copy as a handle's are.
    fn marquee_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(m) = &mut self.marquee else { return };
        m.at = p;
        if !m.on {
            let d = p - m.from;
            if f32::from(d.x).hypot(f32::from(d.y)) <= 4. {
                return;
            }
            m.on = true;
            self.link_ui.click = None;
            self.toolbar_hidden = true;
        }
        let anchor = m.anchor;
        if let Some(head) = self.top_block_near(p.y) {
            self.core.select_blocks(anchor, head);
        }
        cx.notify();
    }

    /// The marquee's box (window coordinates), its first corner moving with the page,
    /// clamped to the editor viewport so dragging into the sidebar or header never spills over them.
    pub(super) fn marquee_box(&self) -> Option<Bounds<Pixels>> {
        let m = self.marquee.filter(|m| m.on)?;
        let from = point(m.from.x, m.from.y + self.list.scroll_px_offset_for_scrollbar().y - m.scroll);
        Some(clamp_marquee_box(from, m.at, self.list.viewport_bounds()))
    }

    /// A text drag held near the page's top or bottom edge (or past it) scrolls
    /// the page like a block drag does, 600px/s, and the selection follows
    ///. Runs every frame; the pointer may not move meanwhile.
    pub(super) fn text_autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.drag_at.filter(|_| self.dragging) else { return };
        // Switching away mid-drag stops the page (as a block drag does).
        let active = window.is_window_active();
        if *self.drag_active.get_or_insert(active) && !active {
            self.drag_scrolled = None;
            return;
        }
        let v = self.list.viewport_bounds();
        let dir = if at.y < v.top() + px(20.) {
            -1.
        } else if at.y > v.bottom() - px(20.) {
            1.
        } else {
            0.
        };
        if dir == 0. {
            self.drag_scrolled = None;
            return;
        }
        // Last frame's layout already shows the rows scrolled in: extend to them.
        self.drag_to(at, cx);
        let now = std::time::Instant::now();
        let dt = self.drag_scrolled.map_or(0., |t| (now - t).as_secs_f32().min(0.05));
        self.drag_scrolled = Some(now);
        self.list.scroll_by(px(dir * 600. * dt));
        window.request_animation_frame();
    }

    /// Mouse-up (or a move without the button) ends a text drag. Events can
    /// arrive before the frame that registers the window-level drag listeners,
    /// so the element-level handlers call this too.
    pub(crate) fn end_drag(&mut self, p: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if self.dragging {
            if let Some(p) = p {
                self.drag_to(p, cx);
                self.link_release(cx);
            }
            self.link_ui.click = None;
            self.dragging = false;
            self.marquee = None;
            self.drag_at = None;
            self.drag_scrolled = None;
            self.drag_active = None;
            self.vim_after_pointer();
            cx.notify();
        }
    }

    pub(crate) fn on_hover_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag_multi(ev, window, cx) {
            return;
        }
        if self.painter.is_some() {
            cx.notify()
        }
        if self.resizing_image() {
            return match ev.pressed_button {
                Some(MouseButton::Left) => self.resize_to(ev.position.x, cx),
                _ => self.end_resize(cx),
            };
        }
        if self.crop_dragging() {
            return match ev.pressed_button {
                Some(MouseButton::Left) => self.crop_drag_to(ev.position, ev.modifiers.shift, cx),
                _ => self.end_crop_drag(cx),
            };
        }
        if self.block_drag.is_some() {
            return self.block_drag_move(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx);
        }
        if self.tables.drag.is_some() {
            return self.table_drag_move(ev.position, ev.pressed_button == Some(MouseButton::Left), window, cx);
        }
        if self.dragging {
            match ev.pressed_button {
                Some(MouseButton::Left) => self.drag_to(ev.position, cx),
                _ => self.end_drag(None, cx),
            }
        }
        let p = ev.position;
        // Typing hides the handle until the pointer reaches another block (Feishu's:
        // a nudge over the line being typed in leaves it hidden).
        if self.typing && self.hover_target(p) != self.hover {
            self.typing = false;
            cx.notify();
        }
        // A clicked callout dropdown stays open until a selection or outside click.
        if ev.pressed_button.is_none() {
            self.link_hover(ev, cx);
        }
        if self.read_only {
            return;
        }
        if ev.pressed_button.is_none() {
            self.image_hover(p, cx);
        }
        if ev.pressed_button.is_some() || matches!(self.menu, Some(Menu::Block { .. }) | Some(Menu::Add { .. })) {
            return;
        }
        // Over the floating outline or the Show outline button: no block under it is hovered so
        // the deferred block handle never sits on top of the outline panel or toggle button.
        if self.cat_rect.get().is_some_and(|r| r.contains(&p))
            || self.cat_pin_rect.get().is_some_and(|r| r.dilate(px(2.)).contains(&p))
        {
            if self.hover.take().is_some() {
                cx.notify();
            }
            return;
        }
        let best = self.hover_target(p);
        if best.is_some() && best != self.hover {
            self.hover = best;
            cx.notify();
        } else if best.is_none() {
            self.hover_left(p, cx);
        }
    }

    /// The pointer is off every block's reach (the margins, out
    /// of the page): the handle goes, as Feishu's does, unless the pointer is
    /// crossing the gap to the next line or is on the handle itself.
    pub(super) fn hover_left(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(id) = self.hover else { return };
        if self.dragging
            || self.block_drag.is_some()
            || matches!(self.menu, Some(Menu::Block { .. }) | Some(Menu::Add { .. }))
        {
            return;
        }
        if self.cat_pin_rect.get().is_some_and(|r| r.dilate(px(2.)).contains(&p)) {
            self.hover = None;
            return cx.notify();
        }
        let near = self.block_bounds.borrow().get(&id).is_some_and(|b| {
            Bounds::from_corners(point(b.left() - px(62.), b.top() - px(12.)), point(b.right(), b.bottom() + px(12.)))
                .contains(&p)
        }) || self.handle_rect(id, self.is_empty_line(id)).is_some_and(|r| r.dilate(px(4.)).contains(&p));
        if !near {
            self.hover = None;
            cx.notify();
        }
    }

    /// The block whose handle `p` would show: the smallest handle target
    /// under it, or in the 62px left of one (its handle's reach).
    pub(super) fn hover_target(&self, p: Point<Pixels>) -> Option<BlockId> {
        let bb = self.block_bounds.borrow();
        let mut best: Option<(f32, BlockId)> = None;
        for id in &self.handle_targets {
            let Some(b) = bb.get(id) else { continue };
            let ext = Bounds::from_corners(point(b.left() - px(62.), b.top()), b.bottom_right());
            if ext.contains(&p) {
                let area = f32::from(b.size.width) * f32::from(b.size.height);
                if best.is_none_or(|(a, _)| area < a) {
                    best = Some((area, *id));
                }
            }
        }
        best.map(|(_, id)| id)
    }

    /// Click in the empty area below the content: focus a trailing empty paragraph.
    pub(crate) fn on_click_below(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        window.focus(&self.focus, cx);
        if self.read_only {
            return;
        }
        self.menu = None;
        self.slash = None;
        self.core.clear_block_sel();
        let id = self.core.trailing_line();
        self.set_caret(Pos::new(id, 0), false);
        cx.stop_propagation();
        self.changed(window, cx);
    }
}

/// Clamps a marquee's box to the editor viewport so dragging past the page's left
/// edge (into the sidebar) or top/bottom edges never paints outside the editor.
fn clamp_marquee_box(from: Point<Pixels>, at: Point<Pixels>, view: Bounds<Pixels>) -> Bounds<Pixels> {
    let clamp = |p: Point<Pixels>| point(p.x.clamp(view.left(), view.right()), p.y.clamp(view.top(), view.bottom()));
    let (a, b) = (clamp(from), clamp(at));
    Bounds::from_corners(point(a.x.min(b.x), a.y.min(b.y)), point(a.x.max(b.x), a.y.max(b.y)))
}

#[cfg(test)]
mod marquee_tests {
    use super::clamp_marquee_box;
    use gpui::{Bounds, point, px};

    #[test]
    fn clamp_marquee_box_stays_inside_editor_viewport() {
        let view = Bounds::from_corners(point(px(260.), px(48.)), point(px(1200.), px(800.)));
        // Dragging from the left margin into the sidebar and header clamps to viewport edges.
        let b = clamp_marquee_box(point(px(300.), px(200.)), point(px(80.), px(10.)), view);
        assert_eq!(b.left(), px(260.));
        assert_eq!(b.right(), px(300.));
        assert_eq!(b.top(), px(48.));
        assert_eq!(b.bottom(), px(200.));
        // A drag wholly inside the viewport is unchanged.
        let inside = clamp_marquee_box(point(px(320.), px(100.)), point(px(350.), px(300.)), view);
        assert_eq!(inside, Bounds::from_corners(point(px(320.), px(100.)), point(px(350.), px(300.))));
        // A scrolled-off start corner above the viewport clamps to viewport.top().
        let scrolled = clamp_marquee_box(point(px(320.), px(-50.)), point(px(340.), px(250.)), view);
        assert_eq!(scrolled.top(), px(48.));
        assert_eq!(scrolled.bottom(), px(250.));
    }
}
