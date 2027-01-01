//! The grid in the insert menu that a new table's size is picked with.

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::design::{Pointer, Popover, color};
use crate::editor::menus::SlashKind;
use crate::editor::view::Editor;
use crate::theme::Theme;

/// The largest table it offers, in rows and columns.
const MOST: usize = 9;
const CELL: f32 = 24.;
const GAP: f32 = 6.;
const PAD: f32 = 12.;
const TITLE_H: f32 = 20.;
const GRID: f32 = MOST as f32 * (CELL + GAP) - GAP;
pub(crate) const HEIGHT: f32 = PAD + TITLE_H + PAD + GRID + PAD;

impl Editor {
    /// The cell under the pointer is the table's last one, and a click inserts it.
    pub(crate) fn size_picker(&self, cx: &mut Context<Self>) -> Popover {
        let (rows, cols) = self.size_pick;
        let title = div()
            .h(px(TITLE_H))
            .flex()
            .justify_between()
            .text_size(px(12.))
            .line_height(px(TITLE_H))
            .text_color(color::muted_foreground())
            .child("Insert a table")
            .when(rows > 0, |d| d.child(div().text_color(color::foreground()).child(format!("{cols} x {rows}"))));
        let grid = div()
            .id("size-grid")
            .flex()
            .flex_col()
            .gap(px(GAP))
            .cursor_control()
            .on_hover(cx.listener(|e, hovered: &bool, _, cx| {
                if !*hovered {
                    e.pick_size((0, 0), cx);
                }
            }))
            .on_click(cx.listener(|e, _, window, cx| {
                if e.size_pick != (0, 0) {
                    e.run_slash_sized(SlashKind::Table, Some(e.size_pick), window, cx);
                }
            }))
            .children((1..=MOST).map(|row| {
                div().flex().gap(px(GAP)).children((1..=MOST).map(|col| {
                    let (fill, edge) = if row <= rows && col <= cols {
                        (Theme::size_cell_picked(), Theme::size_cell_picked())
                    } else {
                        (Theme::fill_hover(), Theme::line())
                    };
                    div()
                        .id(("size-cell", row * (MOST + 1) + col))
                        .size(px(CELL))
                        .border_2()
                        .bg(fill)
                        .border_color(edge)
                        .on_mouse_move(cx.listener(move |e, _: &MouseMoveEvent, _, cx| e.pick_size((row, col), cx)))
                }))
            }));
        Popover::new("size-picker")
            .w(px(GRID + 2. * PAD))
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(PAD))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(title)
            .child(grid)
    }

    fn pick_size(&mut self, size: (usize, usize), cx: &mut Context<Self>) {
        if self.size_pick != size {
            self.size_pick = size;
            cx.notify();
        }
    }
}
