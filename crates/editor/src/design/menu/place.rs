//! Where a menu goes: under its trigger, or beside the row it is a submenu of.

use crate::design::menu::PAD;
use gpui::*;
use std::cell::Cell;

/// A menu's padding (p-1), all round.
/// shadcn's `sideOffset`: a button's menu hangs this far below the button.
pub(crate) const SIDE_OFFSET: f32 = 4.;

/// The window margin a menu keeps (`snap_to_window_with_margin`): Base UI's `collisionPadding`,
/// 5 on every positioner (`MenuPositioner`, `PopoverPositioner`, `TooltipPositioner`).
pub(crate) const EDGE: f32 = 5.;

/// Where a row's submenu goes off its menu's edge (`beside`'s `gap`): shadcn's
/// `DropdownMenuSubContent` hangs off the row (`sideOffset=0`), which is `PAD` in from the edge, so
/// the submenu covers that much of its menu.
pub(crate) const SUB_GAP: f32 = -PAD;

/// How far a submenu's top sits above its row's (`alignOffset=-3`): its first row 1 below the row
/// that opened it.
pub(crate) const SUB_RISE: f32 = 3.;

/// Where a context menu hangs off the pointer that opened it (`ContextMenuContent` `side="right"
/// align="start" alignOffset=4`): its top-left 4 below the pointer.
pub(crate) fn at_pointer(p: Point<Pixels>) -> Point<Pixels> {
    p + point(px(0.), px(4.))
}

/// Where the menu of the button measured at `b` goes, as GPUI Kit's `Popup` and shadcn's DropdownMenu
/// place it: `SIDE_OFFSET` under the button, their left edges lined up; the point, and the corner of the menu
/// `anchored` puts on it. Only the button's bounds count, never the pointer, so a click anywhere on the
/// button opens the menu in one place and the menu never covers it. Below unless it doesn't fit there:
/// a menu `menu_h` tall goes above when it fits there, else to the side with more room; without its
/// height, above only when below is short (under 160) and above is longer. Whichever side, `room` caps
/// the menu to what is there and `Popover::fit` scrolls the rest.
pub(crate) fn hang(b: Bounds<Pixels>, menu_h: Option<f32>) -> (Point<Pixels>, Anchor) {
    let vh = viewport();
    let below = f32::from(vh - b.bottom()) - SIDE_OFFSET - EDGE;
    let above = f32::from(b.top()) - SIDE_OFFSET - EDGE;
    let up = match menu_h {
        Some(h) => h > below && (h <= above || above > below),
        None => below < 160. && above > below,
    };
    let corner = if up { Anchor::BottomLeft } else { Anchor::TopLeft };
    (point(b.left(), if up { b.top() - px(SIDE_OFFSET) } else { b.bottom() + px(SIDE_OFFSET) }), corner)
}

/// Where a row's submenu goes (Radix's `DropdownMenuSubContent`: side right, align start, and its
/// collision handling): its top-left `gap` off the top-right of `menu`, the menu's span across with
/// the submenu's top as its top (height 0); when it overflows the window there and fits better on
/// the other side, `gap` off the menu's left edge instead (`left` starts on the left, flipping
/// right). Up and down, and across when neither side fits, it is kept `EDGE` inside the window.
/// The caller sets the position mode and the child (`beside_in` does both for a submenu drawn in
/// its menu's parent).
pub(crate) fn beside(menu: Bounds<Pixels>, gap: f32, left: bool) -> Anchored {
    let (corner, anchor, dx) =
        if left { (Anchor::TopLeft, Anchor::TopRight, -gap) } else { (Anchor::TopRight, Anchor::TopLeft, gap) };
    anchored().attach(menu, corner).anchor(anchor).offset(point(px(dx), px(0.))).snap_to_window_with_margin(margin())
}

/// `beside` for a submenu `el` drawn in its menu's `relative()` parent, the menu `menu_w` wide at the
/// parent's left: the submenu's top `top` below the parent's, on the right unless that overflows.
pub(crate) fn beside_in(menu_w: f32, top: f32, gap: f32, el: impl IntoElement) -> AnyElement {
    // `anchored` moves by whole points: a top between them (a 0.5pt rule above the row) is padded
    let (whole, part) = (top.floor(), top - top.floor());
    let menu = Bounds::new(point(px(0.), px(whole)), size(px(menu_w), px(0.)));
    div()
        .absolute()
        .top_0()
        .left_0()
        .child(beside(menu, gap, false).position_mode(AnchoredPositionMode::Local).child(div().pt(px(part)).child(el)))
        .into_any_element()
}

/// The margin a menu keeps inside the window (`snap_to_window_with_margin`): `EDGE`.
pub(crate) fn margin() -> Edges<Pixels> {
    Edges::all(px(EDGE))
}

thread_local! {
    /// The window's height, as last laid out (`set_viewport`): `hang` and `room` are asked where no
    /// window is at hand (a click handler, a state change).
    static VIEWPORT: Cell<f32> = const { Cell::new(f32::MAX) };
    static WIDTH: Cell<f32> = const { Cell::new(f32::MAX) };
}

/// Notes the window's height for `hang` and `room`: the window's root calls it as it renders.
pub(crate) fn set_viewport(window: &Window) {
    let size = window.viewport_size();
    VIEWPORT.with(|v| v.set(f32::from(size.height)));
    WIDTH.with(|v| v.set(f32::from(size.width)));
}

fn viewport() -> Pixels {
    px(VIEWPORT.with(|v| v.get()))
}
