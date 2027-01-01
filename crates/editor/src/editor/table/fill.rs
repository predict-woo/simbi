//! Filling cells from the ones beside them, by the selection's corner.

use crate::design::TipExt;
use crate::editor::table::drag::Drag;
use crate::editor::table_ops::CellSel;
use crate::editor::view::Editor;
use crate::model::{BlockId, CellRange};
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;

/// The last the fill handle drop, while nothing has changed since: its options button fills the same cells the other way.
#[derive(Clone, Copy)]
pub(crate) struct Filled {
    pub(crate) before: CellSel,
    pub(crate) to: (usize, usize),
    pub(crate) mode: fdl_core::table::fill::Fill,
    pub(crate) generation: u64,
    /// Its menu (Copy cells / Fill series) is open.
    pub(crate) menu: bool,
}

impl Editor {
    /// Where a the fill handle drag over `p` would fill to: the axis the pointer has gone further out along
    /// (rows first on a tie), the far edge of the range kept on the other.
    pub(super) fn fill_target(&self, table: BlockId, p: Point<Pixels>) -> Option<(usize, usize)> {
        let (_, g) = self.core.cell_range().filter(|(t, _)| *t == table)?;
        let (r, c) = self.slot_at(table, p, true)?;
        let dr = if r > g.bottom { r - g.bottom } else { g.top.saturating_sub(r) };
        let dc = if c > g.right { c - g.right } else { g.left.saturating_sub(c) };
        if dr == 0 && dc == 0 {
            return None;
        }
        Some(if dr >= dc { (r, g.right) } else { (g.bottom, c) })
    }

    /// The cells a the fill handle drag to `to` would write, beside the range `g`.
    pub(crate) fn fill_region(g: CellRange, to: (usize, usize)) -> Option<CellRange> {
        let (r, c) = to;
        Some(if r > g.bottom {
            CellRange { top: g.bottom + 1, bottom: r, ..g }
        } else if r < g.top {
            CellRange { top: r, bottom: g.top - 1, ..g }
        } else if c > g.right {
            CellRange { left: g.right + 1, right: c, ..g }
        } else if c < g.left {
            CellRange { left: c, right: g.left - 1, ..g }
        } else {
            return None;
        })
    }

    /// Fill the selected cells to `to` (`Core::table_fill`), keeping what the options button needs.
    pub(super) fn table_fill(
        &mut self,
        to: (usize, usize),
        mode: fdl_core::table::fill::Fill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(before) = self.core.cell_sel else { return };
        if !self.core.table_fill(to, mode) {
            return;
        }
        self.changed_preserving_viewport(window, cx);
        self.tables.filled = Some(Filled { before, to, mode, generation: self.core.generation, menu: false });
    }

    /// The options button's choice: the last fill undone and done again the other way.
    pub(crate) fn table_refill(
        &mut self,
        mode: fdl_core::table::fill::Fill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(f) = self.tables.filled.take() else { return };
        if f.mode == mode || f.generation != self.core.generation {
            return;
        }
        self.core.undo();
        self.core.select_cells(f.before);
        self.table_fill(f.to, mode, window, cx);
    }
}

/// the fill handle: the small square on the selected cells' bottom right corner (the crosshair over it),
/// over the cells round it; after a drop, its options button beside it and, open, its menu.
pub(super) fn fill_knob(table: BlockId, filled: Option<Filled>, cx: &mut Context<Editor>) -> AnyElement {
    use fdl_core::table::fill::Fill;
    let size = 8.;
    let knob = div()
        .id(("table-fill", table.0))
        .absolute()
        .right(px(-size / 2. - 0.5))
        .bottom(px(-size / 2. - 0.5))
        .size(px(size))
        .rounded(px(1.))
        .bg(Theme::primary())
        .border_1()
        .border_color(Theme::bg_body())
        .cursor(CursorStyle::Crosshair)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |e, _, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                e.tables.filled = None;
                e.tables.drag = Some(Drag::Fill { table, to: None });
                cx.notify();
            }),
        );
    let opts = filled.map(|f| {
        let item = |id: &'static str, glyph: &'static str, name: &str, mode: Fill| {
            crate::design::MenuItem::new(id)
                .icon(glyph.to_string())
                .label(name)
                .checked(f.mode == mode)
                .on_click(cx.listener(move |e, _, window, cx| e.table_refill(mode, window, cx)))
        };
        div()
            .absolute()
            .right(px(-30.))
            .bottom(px(-28.))
            .size(px(22.))
            .child(
                div()
                    .id(("table-fill-opts", table.0))
                    .size_full()
                    .rounded(px(crate::design::geo().tool_r))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(Theme::bg_body())
                    .shadow(crate::design::shadow::popover())
                    .cursor_pointer()
                    .hover(|s| s.bg(Theme::fill_hover()))
                    .child(crate::design::icon("copy", 13., Theme::quiet()))
                    .tip("Fill options", None)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|e, _, _, cx| {
                        if let Some(f) = &mut e.tables.filled {
                            f.menu = !f.menu;
                        }
                        cx.notify();
                    })),
            )
            .when(f.menu, |d| {
                d.child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopLeft)
                            .snap_to_window_with_margin(crate::design::menu::place::margin())
                            .offset(point(px(0.), px(26.)))
                            .child(
                                crate::design::Popover::new("table-fill-menu")
                                    .occlude()
                                    .w(px(crate::design::menu_w::SM))
                                    .py(px(4.))
                                    .on_mouse_down_out(cx.listener(|e, _, _, cx| {
                                        if let Some(f) = &mut e.tables.filled {
                                            f.menu = false;
                                        }
                                        cx.notify();
                                    }))
                                    .child(item("table-fill-copy", "copy", "Copy cells", Fill::Copy))
                                    .child(item("table-fill-series", "list-ordered", "Fill series", Fill::Series)),
                            ),
                    )
                    .with_priority(crate::design::layer::PAGE_MENU),
                )
            })
    });
    // over the cells after this one, which paint later; under the page's toolbars and menus (priority 1 up)
    deferred(div().absolute().inset_0().child(knob).children(opts))
        .with_priority(crate::design::layer::GROUND)
        .into_any_element()
}
