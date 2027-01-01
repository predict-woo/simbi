//! The handle beside a block: where it is, and what it shows.

use crate::design::icon;
use crate::editor::core::Pos;
use crate::editor::overlays::{Probe, at, kind_icon};
use crate::editor::view::{Editor, Menu};
use crate::model::{BlockId, BlockKind};
use crate::theme::Theme;
use gpui::*;

/// Table handle: 44.5 left of the grid, centred on the column-dot row 16.5 above it.
const TABLE_HANDLE_DX: f32 = 44.5;

const TABLE_HANDLE_DY: f32 = 16.5 + 13.;

impl Editor {
    /// Handle bounds (window coords) for a block: centered on its first line.
    pub(super) fn handle_rect(&self, id: BlockId, add: bool) -> Option<Bounds<Pixels>> {
        let b = self.block_rect(id)?;
        let (top, lh) = {
            let first = self.probed(Probe::Point(Pos::new(id, 0)));
            match (self.core.kind_of(id), first) {
                (Some(BlockKind::Code { .. }), _) => (b.top() + px(3.), px(26.)),
                (_, Some(l)) => (l.top(), l.size.height),
                _ => (b.top(), px(26.).min(b.size.height)),
            }
        };
        if matches!(self.core.kind_of(id), Some(BlockKind::Table(_))) {
            return Some(Bounds::new(
                point(b.left() - px(TABLE_HANDLE_DX), b.top() - px(TABLE_HANDLE_DY)),
                size(px(42.), px(26.)),
            ));
        }
        let w = px(self.handle_w(add));
        Some(Bounds::new(point(b.left() + px(self.handle_dx(id, add)), top + (lh - px(26.)) / 2.), size(w, px(26.))))
    }

    pub(super) fn handle_w(&self, add: bool) -> f32 {
        if add { 28. } else { 42. }
    }

    /// The handle's left edge relative to the block (tables aside).
    pub(super) fn handle_dx(&self, id: BlockId, add: bool) -> f32 {
        let mut dx = if add { -34. } else { -48. };
        // Foldable blocks leave room for the fold arrow between handle and text.
        if self.core.can_fold(id) {
            dx -= 14.;
        }
        // A quote's own children put theirs where the quote's would be.
        if matches!(self.core.parent_of(id).map(|p| &p.kind), Some(BlockKind::Quote)) {
            dx -= 14.;
        }
        dx
    }

    pub(super) fn is_empty_line(&self, id: BlockId) -> bool {
        self.core
            .block(id)
            .is_some_and(|b| matches!(b.kind, BlockKind::Text) && b.text.is_empty() && b.children.is_empty())
    }

    /// The block that shows the handle this frame.
    pub(super) fn handle_block(&self) -> Option<BlockId> {
        if self.read_only
            || self.dragging
            || self.slash.is_some()
            || self.block_drag.as_ref().is_some_and(|d| d.started)
        {
            return None;
        }
        match &self.menu {
            // A right-click menu brings no handle: the pointer is not there
            // to drag anything.
            Some(Menu::Ctx { .. }) => None,
            Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) => Some(*block),
            _ => self.hover.filter(|_| !self.typing).filter(|_| !self.hover_clipped),
        }
    }

    /// The handle, laid out together with its block (not from last frame's
    /// bounds) so it never lags behind when the block changes height.
    /// `first_line` is the height of the block's first line box.
    pub(super) fn handle(&self, id: BlockId, first_line: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let kind = self.core.kind_of(id)?.clone();
        let add = self.is_empty_line(id);
        let (w, left) = match (add, &kind) {
            (false, BlockKind::Table(_)) => (42., -TABLE_HANDLE_DX),
            _ => (self.handle_w(add), self.handle_dx(id, add)),
        };
        // Tables put the handle on the row of column dots above the grid.
        let top = if matches!(kind, BlockKind::Table(_)) { -TABLE_HANDLE_DY } else { (first_line - 26.) / 2. };
        let active =
            matches!(&self.menu, Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) if *block == id);
        // design::toolbar::block_handle: an outline ButtonGroup
        let glyph = (!add).then(|| icon(kind_icon(&kind), 12., Theme::quiet()));
        let el = crate::design::toolbar::block_handle(id.0, glyph, w, active).relative().on_mouse_down(
            MouseButton::Left,
            cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if !add {
                    e.press_handle(id, ev.position);
                }
                e.toggle_block_menu(id, add, window, cx);
            }),
        );
        Some(at(point(px(left), px(top)), Anchor::TopLeft, el))
    }

    /// The handle as the drag card carries it, white as the card, under the pointer
    /// that grabbed it (the closed hand stays over its open-hand segments).
    pub(super) fn handle_face(&self, id: BlockId) -> Option<AnyElement> {
        let kind = self.core.kind_of(id)?;
        let glyph = icon(kind_icon(kind), 12., Theme::quiet());
        let face = crate::design::toolbar::block_handle(id.0, Some(glyph), 42., false);
        Some(
            div()
                .relative()
                .child(face)
                .child(div().absolute().inset_0().cursor(CursorStyle::ClosedHand))
                .into_any_element(),
        )
    }
}
