//! Clicking and dragging.

use fdl_core::{
    editor::core::{Core, Pos, Selection, word_at},
    model::{BlockId, BlockKind},
};
use gpui_kit::*;

use super::Editor;
use crate::{links::LinkTarget, style::PAGE_BOTTOM};

/// A selection being dragged out.
pub(super) struct Drag {
    /// Where the pointer is, for scrolling on while it rests past an edge.
    pointer: Point<Pixels>,
    scrolling: bool,
}

/// The fastest a drag past the edge scrolls, per frame.
const MAX_SCROLL_STEP: Pixels = px(24.);

impl Editor {
    pub(super) fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.insert_menu = None;
        self.form = None;
        if event.click_count == 1 && !event.modifiers.shift && self.act_on(event, window, cx) {
            return;
        }
        if self.is_below_text(event.position) && !event.modifiers.shift {
            return self.click_below(cx);
        }
        let Some((pos, at_row_end)) = self.position_at(event.position) else { return };
        self.place_caret(pos, at_row_end, event.modifiers.shift, cx);
        match event.click_count {
            2 => {
                let word = word_at(self.text_of(pos.block), pos.offset);
                self.select_within(pos.block, word);
            }
            3.. => self.select_within(pos.block, 0..self.core.len_of(pos.block)),
            _ => {}
        }
        // The caret is where the person is looking.
        self.reveal_caret = false;
        self.drag = Some(Drag { pointer: event.position, scrolling: false });
    }

    pub(super) fn on_drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return cx.notify();
        }
        // A click trembles a little without meaning to select.
        if (event.position - drag.pointer).magnitude() < 2. && self.core.sel.is_collapsed() {
            return;
        }
        drag.pointer = event.position;
        self.select_to_pointer(cx);
        self.scroll_with_drag(window, cx);
    }

    pub(super) fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn select_to_pointer(&mut self, cx: &mut Context<Self>) {
        let Some(pointer) = self.drag.as_ref().map(|drag| drag.pointer) else { return };
        if let Some((pos, at_row_end)) = self.position_at(pointer) {
            self.place_caret(pos, at_row_end, true, cx);
            self.reveal_caret = false;
        }
    }

    /// Keeps scrolling, frame by frame, while the pointer is above or below
    /// the visible part.
    fn scroll_with_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = self.list.viewport_bounds();
        let Some(drag) = self.drag.as_mut().filter(|drag| !drag.scrolling) else { return };
        let past = if drag.pointer.y < viewport.top() {
            drag.pointer.y - viewport.top()
        } else {
            (drag.pointer.y - viewport.bottom()).max(px(0.))
        };
        if past == px(0.) {
            return;
        }
        drag.scrolling = true;
        self.list.scroll_by((past * 0.2).clamp(-MAX_SCROLL_STEP, MAX_SCROLL_STEP));
        cx.on_next_frame(window, |this, window, cx| {
            if let Some(drag) = &mut this.drag {
                drag.scrolling = false;
                this.select_to_pointer(cx);
                this.scroll_with_drag(window, cx);
            }
        });
        cx.notify();
    }

    pub(super) fn select_within(&mut self, block: BlockId, range: std::ops::Range<usize>) {
        self.core.sel = Selection { anchor: Pos::new(block, range.start), head: Pos::new(block, range.end) };
    }

    /// Acts on what is under the pointer: a `[[target]]` and an equation on a
    /// click, a URL on a click with the command key, so that its text can still
    /// be edited.
    fn act_on(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pos) = self.character_at(event.position) else { return false };
        if self.edit_equation(pos, window, cx) {
            // A press focuses the text unless told otherwise.
            window.prevent_default();
            return true;
        }
        let Some(link) = self.link_over(pos) else { return false };
        match LinkTarget::parse(&link) {
            LinkTarget::Note(target) if (self.options.is_known_target)(target) => {
                cx.emit(super::EditorEvent::TargetClicked(target.to_owned().into()));
                true
            }
            LinkTarget::Url(url) if event.modifiers.platform => {
                cx.open_url(url);
                true
            }
            _ => false,
        }
    }

    /// The character drawn under a point.
    fn character_at(&self, point: Point<Pixels>) -> Option<Pos> {
        let layouts = self.layouts.borrow();
        layouts.iter().find_map(|(block, layout)| Some(Pos::new(*block, layout.character_at(point)?)))
    }

    fn link_over(&self, pos: Pos) -> Option<String> {
        let text = self.core.text_of(pos.block)?;
        let (_, marks) = text.spans().find(|(range, _)| range.contains(&pos.offset))?;
        marks.link.clone()
    }

    /// The place in the document nearest to a point, among what is drawn.
    pub(super) fn position_at(&self, point: Point<Pixels>) -> Option<(Pos, bool)> {
        let distance = |bounds: Bounds<Pixels>| {
            let beside = |at: Pixels, low: Pixels, high: Pixels| f32::from((low - at).max(at - high).max(px(0.)));
            let vertical = beside(point.y, bounds.top(), bounds.bottom());
            (vertical, beside(point.x, bounds.left(), bounds.right()))
        };
        let layouts = self.layouts.borrow();
        let blocks = self.block_bounds.borrow();
        let texts = layouts.iter().map(|(id, layout)| (*id, layout.bounds()));
        let (block, _) = texts
            .chain(blocks.iter().map(|(id, bounds)| (*id, *bounds)))
            .min_by(|(_, a), (_, b)| distance(*a).partial_cmp(&distance(*b)).unwrap_or(std::cmp::Ordering::Equal))?;
        let stop = layouts.get(&block).map(|layout| layout.stop_at(point)).unwrap_or_default();
        Some((Pos::new(block, stop.offset), stop.at_row_end))
    }

    fn is_below_text(&self, point: Point<Pixels>) -> bool {
        let last = self.list.bounds_for_item(self.lines.len() - 1);
        last.is_some_and(|line| point.y > line.bottom() - PAGE_BOTTOM)
    }

    /// A click below the text goes on writing there.
    fn click_below(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.units().last().copied() else { return };
        if last.text && last.scope.is_none() && !matches!(self.core.kind_of(last.id), Some(BlockKind::Code { .. })) {
            let end = Pos::new(last.id, self.core.len_of(last.id));
            return self.place_caret(end, false, false, cx);
        }
        self.edit(cx, |core: &mut Core| {
            let line = core.trailing_line();
            core.sel = Selection::caret(Pos::new(line, 0));
        });
    }
}
