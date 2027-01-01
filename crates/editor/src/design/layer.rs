//! The layers what floats is painted on: the `deferred(…).with_priority(…)` of every overlay, as one
//! ladder from the document up to the window's edge. A higher step paints over a lower one, whatever
//! the tree; within one step, the later in the tree is on top. Pick a step by what has to stay over
//! what, never write a number: `tools/dsm/dsm.py --check` counts a priority outside this file
//! (`raw_priorities`, held at none). Gaps are left so a step can go in between without moving the rest.

/// 0, a deferred's own: over the cells round it, under every popup (a table's fill handle).
pub(crate) const GROUND: usize = 0;
/// 1: a popup inside the document's column (the insert menu, the block menu's), under the window's.
pub(crate) const DOC: usize = 1;
/// 2: menus, popovers and dropdowns.
pub(crate) const MENU: usize = 2;
/// 4: what is being dragged.
pub(crate) const LIFT: usize = 4;
/// 6: the fill handle's menu.
pub(crate) const PAGE_MENU: usize = 6;
/// 10: what takes the whole window (the picture viewer).
pub(crate) const VIEWER: usize = 10;
pub(crate) const TOAST: usize = 20;
