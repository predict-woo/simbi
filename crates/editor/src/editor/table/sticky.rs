//! A long table's first row, staying at the top while the page scrolls.

use crate::editor::table::{BAR, Stuck};
use crate::model::BlockId;
use crate::theme::Theme;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;

/// Outer corner radius of the cell grid.
/// `top: 26px` for the pinned header row.
pub(super) const STICKY_TOP: f32 = 26.;

/// Shared by the pinned parts of one table during a frame.
#[derive(Default)]
pub(super) struct StickyState {
    pub(super) grid: Cell<Bounds<Pixels>>,
    dy: Cell<Pixels>,
}

/// Moves its child down by however far the header row has to go to stay
/// `STICKY_TOP` below the visible top, up to the table's bottom. The lead
/// (first header cell) works the offset out, records the pinned row and
/// paints the page-coloured band above it (from 10.5px above the table);
/// the rest follow it.
pub(super) struct Sticky {
    pub(super) child: AnyElement,
    pub(super) st: Rc<StickyState>,
    pub(super) lead: Option<(BlockId, Stuck)>,
}

impl Element for Sticky {
    type RequestLayoutState = ();
    type PrepaintState = Option<Bounds<Pixels>>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        let mut mask = None;
        if let Some((table, stuck)) = &self.lead {
            let g = self.st.grid.get();
            let max = (g.bottom() - bounds.bottom()).max(px(0.));
            let dy = (window.content_mask().bounds.top() + px(STICKY_TOP) - bounds.top()).clamp(px(0.), max);
            self.st.dy.set(dy);
            if dy > px(0.) {
                let top = bounds.top() + dy;
                stuck.borrow_mut().insert(
                    *table,
                    Bounds::from_corners(point(g.left() + px(BAR), top), point(g.right(), top + bounds.size.height)),
                );
                mask = Some(Bounds::from_corners(
                    point(g.left() - px(16.), (top - px(STICKY_TOP + 0.5)).max(bounds.top() - px(10.5))),
                    point(g.right(), top),
                ));
            }
        }
        window.with_element_offset(point(px(0.), self.st.dy.get()), |window| self.child.prepaint(window, cx));
        mask
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        mask: &mut Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(m) = *mask {
            window.paint_quad(fill(m, Theme::bg_body()));
        }
        self.child.paint(window, cx);
    }
}

/// Visible vertical clip for table overlays (column resizers, insert/drop lines):
/// starts `top_inset` below the pinned header offset `dy` and ends at the table's
/// bottom, keeping horizontal bounds from `viewport` so outer resizers aren't cut.
pub(super) fn sticky_clip_bounds(
    grid: Bounds<Pixels>,
    viewport: Bounds<Pixels>,
    dy: Pixels,
    top_inset: f32,
) -> Bounds<Pixels> {
    let top = (grid.top() + px(top_inset) + dy).min(grid.bottom());
    Bounds::from_corners(point(viewport.left(), top), point(viewport.right(), grid.bottom()))
}

/// Clips its child's hitboxes and painting to the table below `st.dy`, so column
/// resizers and vertical indicator lines never extend above a pinned header row
/// over the column bar and its insert buttons.
pub(super) struct StickyClip {
    pub(super) child: AnyElement,
    pub(super) st: Rc<StickyState>,
    pub(super) top_inset: f32,
}

impl Element for StickyClip {
    type RequestLayoutState = ();
    type PrepaintState = Bounds<Pixels>;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Bounds<Pixels> {
        let clip = sticky_clip_bounds(bounds, window.content_mask().bounds, self.st.dy.get(), self.top_inset);
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| self.child.prepaint(window, cx));
        clip
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        clip: &mut Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds: *clip }), |window| self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::sticky_clip_bounds;
    use crate::editor::table::BAR;

    use gpui::{Bounds, point, px};

    #[test]
    fn sticky_clip_bounds_keeps_lines_within_visible_table() {
        let grid = Bounds::from_corners(point(px(100.), px(-400.)), point(px(500.), px(600.)));
        let view = Bounds::from_corners(point(px(0.), px(0.)), point(px(800.), px(700.)));
        // Scrolled into the middle: sticky header sits at y = 26 (dy = 416).
        let c = sticky_clip_bounds(grid, view, px(416.), BAR);
        assert_eq!(c.top(), px(26.));
        assert_eq!(c.bottom(), px(600.));
        assert_eq!(c.left(), view.left());
        assert_eq!(c.right(), view.right());

        // Column-move drop indicator starts at the pinned column bar (y = 16).
        let m = sticky_clip_bounds(grid, view, px(416.), 0.);
        assert_eq!(m.top(), px(16.));
        assert_eq!(m.bottom(), px(600.));

        // Unscrolled: starts at grid.top() + BAR.
        let top_grid = Bounds::from_corners(point(px(100.), px(50.)), point(px(500.), px(250.)));
        let u = sticky_clip_bounds(top_grid, view, px(0.), BAR);
        assert_eq!(u.top(), px(60.));
        assert_eq!(u.bottom(), px(250.));

        // Never inverted even if dy exceeds grid height.
        let past = sticky_clip_bounds(top_grid, view, px(500.), BAR);
        assert_eq!(past.top(), past.bottom());
    }
}
