//! The toolbar over a selection.

use crate::design::menu::{PAD, ROW_H, SEP_H};
use crate::design::toolbar::{TOOLBAR_H, toolbar_layout};
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, Popover, TipExt, Toggle, Toolbar, color, icon};
use crate::editor::core::TITLE;
use crate::editor::format::Mark;
use crate::editor::menus;
use crate::editor::menus::TURN_ITEMS;
use crate::editor::overlays::{at, kind_icon, row};
use crate::editor::view::{Editor, Menu};
use crate::model::{BlockKind, Marks};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// The selection toolbar's items, left to right; `Rule` the line between two groups.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Tool {
    Turn,
    Bold,
    Strike,
    Italic,
    Underline,
    Link,
    Code,
    Equation,
    Brush,
    More,
    Rule,
}

/// Which go into More where the pane is too narrow for the bar, first to last: those least
/// reached for and with a key of their own first. T▾, A▾ and More stay on it.
const TOOL_FOLDS: [Tool; 8] =
    [Tool::Brush, Tool::Equation, Tool::Code, Tool::Link, Tool::Underline, Tool::Strike, Tool::Italic, Tool::Bold];

/// The selection toolbar's items (design::toolbar) with their widths, and those folded into More so it
/// is at most `room` wide: T▾, |, ≡▾, |, six marks and Turn into equation, A▾, Format painter, |, Comment, More; Markdown documents drop ≡▾
/// and A▾ (and the rule after ≡▾).
pub(super) fn toolbar_items(room: f32) -> (Vec<(Tool, f32)>, Vec<Tool>) {
    use crate::design::toolbar::w;
    use Tool::*;
    let all = [
        (Turn, w::DROPDOWN),
        (Rule, w::SEPARATOR),
        (Bold, w::TOGGLE),
        (Strike, w::TOGGLE),
        (Italic, w::TOGGLE),
        (Underline, w::TOGGLE),
        (Link, w::TOGGLE),
        (Code, w::TOGGLE),
        (Equation, w::TOGGLE),
        (Brush, w::TOGGLE),
        (Rule, w::SEPARATOR),
        (More, w::BUTTON),
    ];
    let mut folded: Vec<Tool> = vec![];
    loop {
        let mut v: Vec<(Tool, f32)> = all.iter().copied().filter(|(t, _)| !folded.contains(t)).collect();
        v.dedup_by(|b, a| a.0 == Rule && b.0 == Rule);
        let next = TOOL_FOLDS.into_iter().find(|t| !folded.contains(t));
        match next {
            Some(t) if toolbar_layout(&v.iter().map(|i| i.1).collect::<Vec<_>>()).1 > room => folded.push(t),
            // in More as they stood on the bar
            _ => return (v, all.iter().map(|i| i.0).filter(|t| folded.contains(t)).collect()),
        }
    }
}

/// Size picker: 24px cells 6 apart in 12px insets, inside a 1px box with 12px
/// margins, capped at `max-width: 312px` (cells then shrink).
pub(super) fn picker_width(cols: usize) -> f32 {
    (12. + cols as f32 * 24. + (cols - 1) as f32 * 6. + 12.).min(312.)
}

/// Header 12 + 20 + 12, the grid (no box round it), 12 below.
pub(super) fn picker_height(kind: menus::SlashKind) -> f32 {
    let rows = if kind == menus::SlashKind::Table { 9. * 24. + 8. * 6. } else { 80. };
    44. + rows + 12.
}

/// A 24pt tool with an 18pt editor glyph: the menus' icon grids (the
/// toolbars use design::toolbar). The glyph is `foreground` (shadcn's
/// ghost and Toggle glyphs take the text's colour); on shows only in the
/// fill: they sit on a popover, whose ground hides ghost's `muted` pressed
/// fill in the dark, so a pressed or keyboard-picked tool takes `accent`.
pub(super) fn tool(id: impl Into<ElementId>, ic: &str, on: bool) -> Button {
    Button::ghost(id).sized(ButtonSize::Xs).selected(on).when(on, |d| d.bg(color::accent())).child(icon(
        ic,
        18.,
        color::foreground(),
    ))
}

impl Editor {
    pub(super) fn toolbar_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub(super) fn toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dropdown = match &self.menu {
            None => None,
            Some(m @ (Menu::TurnInto | Menu::TbMore)) => Some(m.clone()),
            _ => return None,
        };
        let sel = self.core.sel;
        if self.core.cell_sel.is_some()
            || self.toolbar_hidden
            || self.painter.as_ref().is_some_and(|p| p.painted)
            || matches!(self.menu, Some(Menu::Equation { .. }))
            || self.dragging
            || sel.is_collapsed()
            || self.core.in_block_mode()
            || self.slash.is_some()
        {
            return None;
        }
        if !self.toolbar_focused(window) {
            return None;
        }
        let (s, e) = self.core.ordered();
        if s.block == TITLE {
            return None;
        }
        let viewport = self.list.viewport_bounds();
        let anchor = selection_anchor(self.point_of(s), self.point_of(e), sel.head == s, viewport)?;
        // Keep the bar inside the pane on both sides: a selection near the right
        // edge used to push it, and its dropdowns, past the window.
        let (items, folded) = toolbar_items(f32::from(viewport.size.width) - 16.);
        let (at_x, tw) = toolbar_layout(&items.iter().map(|i| i.1).collect::<Vec<_>>());
        let on = |t: Tool| items.iter().any(|i| i.0 == t);
        let x_of = |t: Tool| items.iter().position(|i| i.0 == t).map_or(0., |i| at_x[i]);
        let pos = point(bar_left(anchor.x, px(tw), viewport, px(8.)), anchor.y);

        let head_kind = self.core.kind_of(s.block).cloned().unwrap_or(BlockKind::Text);
        let mark_btn = |id: &'static str,
                        ic: &'static str,
                        tip: &'static str,
                        keys: &'static str,
                        md: Option<&'static str>,
                        mark: Mark,
                        get: fn(&Marks) -> bool| {
            let active = self.mark_active(get);
            Toggle::tool(id).icon(ic).pressed(active).tip_md(tip, Some(keys), md).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    e.menu = None;
                    e.toggle_mark(mark, window, cx);
                }),
            )
        };
        // Hover opens the dropdowns; a press keeps them open.
        let open = |m: Menu| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                e.menu = Some(m.clone());
                cx.notify();
            })
        };
        let hover = |m: Menu| cx.listener(move |e: &mut Editor, h: &bool, _, cx| e.tb_drop_over(m.clone(), 0, *h, cx));
        let turn_below = (window.viewport_size().height - pos.y - px(52.)).max(px(0.));
        let turn_above = (pos.y - px(8.)).max(px(0.));
        let turn_up = turn_below < px(338.) && turn_above > turn_below;
        let turn_height = if turn_up { turn_above } else { turn_below }.min(px(338.));
        let more_rows = 2 + folded.len();
        let more_height = px(2. * PAD + more_rows as f32 * ROW_H + if folded.is_empty() { 0. } else { SEP_H });
        let more_above = (pos.y - px(10.)).max(px(0.));
        let more_below = (window.viewport_size().height - pos.y - px(52.)).max(px(0.));
        // Down unless it doesn't fit there, like the other dropdowns.
        let more_up = more_below < more_height && more_above > more_below;
        let drop = |m: Menu, x: f32| {
            div()
                .id("tb-drop")
                .absolute()
                .when(matches!(m, Menu::TurnInto) && turn_up, |d| d.bottom(px(TOOLBAR_H + 4.)))
                .when(!matches!(m, Menu::TurnInto) || !turn_up, |d| d.top(px(TOOLBAR_H + 4.)))
                .left(px(x))
                .on_hover(cx.listener(move |e: &mut Editor, h: &bool, _, cx| e.tb_drop_over(m.clone(), 1, *h, cx)))
        };
        // A menu's trigger: its glyph and a chevron, `muted` while the menu is open.
        let trigger = |id: &'static str, ic: &str, m: Menu| {
            Button::ghost(id)
                .sized(ButtonSize::Sm)
                .icon(ic.to_string())
                .icon_end("chevron-down")
                .has_popup()
                .selected(dropdown.as_ref() == Some(&m))
        };
        // Where the dropdowns' buttons start; the colour panel is wider than the
        // bar's right-hand section, so it is right-aligned inside the bar
        // instead of hanging past its edge.
        let x_turn = x_of(Tool::Turn);
        let sep = ButtonGroupSeparator::new;
        let bar = Toolbar::new("toolbar")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                trigger("tb-turn", kind_icon(&head_kind), Menu::TurnInto)
                    .on_hover(hover(Menu::TurnInto))
                    .on_mouse_down(MouseButton::Left, open(Menu::TurnInto)),
            )
            .child(sep())
            .when(on(Tool::Bold), |d| {
                d.child(mark_btn("tb-b", "bold", "Bold", "⌘ + B", Some("**text** Space"), Mark::Bold, |m| m.bold))
            })
            .when(on(Tool::Strike), |d| {
                d.child(mark_btn(
                    "tb-s",
                    "strikethrough",
                    "Strikethrough",
                    "⌘ + Shift + X",
                    Some("~~text~~ Space"),
                    Mark::Strike,
                    |m| m.strike,
                ))
            })
            .when(on(Tool::Italic), |d| {
                d.child(mark_btn("tb-i", "italic", "Italic", "⌘ + I", Some("*text* Space"), Mark::Italic, |m| {
                    m.italic
                }))
            })
            .when(on(Tool::Underline), |d| {
                d.child(mark_btn(
                    "tb-u",
                    "underline",
                    "Underline",
                    "⌘ + U",
                    Some("~text~ Space"),
                    Mark::Underline,
                    |m| m.underline,
                ))
            })
            .when(on(Tool::Link), |d| {
                d.child(
                    // Link makes one, so it is never pressed; a toggle for its size
                    Toggle::tool("tb-link").icon("link").tip_above("Link", Some("⌘ + K")).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _, window, cx| {
                            cx.stop_propagation();
                            e.link_from_selection(window, cx);
                        }),
                    ),
                )
            })
            .when(on(Tool::Code), |d| {
                d.child(mark_btn("tb-code", "code", "Code", "⌘ + Control + C", Some("`code`"), Mark::Code, |m| {
                    m.code
                }))
            })
            .when(on(Tool::Equation), |d| {
                d.child(
                    // Turn into equation acts, it is never pressed; a toggle for its size, as Link
                    Toggle::tool("tb-equation")
                        .icon("sigma")
                        .tip_md("Convert to equation", None, Some("$$text$$"))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|e, _, window, cx| {
                                cx.stop_propagation();
                                e.menu = None;
                                e.selection_to_equation(window, cx);
                            }),
                        ),
                )
            })
            .when(on(Tool::Brush), |d| {
                d.child(
                    // Format painter: pressed while the brush is in hand; a double click keeps it
                    Toggle::tool("tb-brush")
                        .icon("paint-roller")
                        .pressed(self.painter.is_some())
                        .tip_above("Format painter", Some("⌘ + Control + Shift + C"))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|e, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                e.brush_button(ev.click_count, window, cx);
                            }),
                        ),
                )
            })
            .when(
                items.iter().any(|i| {
                    matches!(
                        i.0,
                        Tool::Bold
                            | Tool::Strike
                            | Tool::Italic
                            | Tool::Underline
                            | Tool::Link
                            | Tool::Code
                            | Tool::Equation
                            | Tool::Brush
                    )
                }),
                |d| d.child(sep()),
            )
            .child(
                Button::ghost("tb-more")
                    .sized(ButtonSize::Sm)
                    .icon("layout-grid")
                    .has_popup()
                    .selected(matches!(dropdown, Some(Menu::TbMore)))
                    .on_hover(hover(Menu::TbMore))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _, _, cx| {
                            cx.stop_propagation();
                            e.menu = Some(Menu::TbMore);
                            cx.notify();
                        }),
                    ),
            );

        let drop_el: Option<AnyElement> = match dropdown {
            Some(Menu::TurnInto) => {
                let mut list = Popover::new("tb-turn-menu")
                    .menu()
                    .w(px(crate::design::menu_w::SM))
                    .fit(f32::from(turn_height))
                    .on_scroll(|_, _, cx| cx.stop_propagation());
                for (i, it) in TURN_ITEMS.iter().enumerate() {
                    let k = (it.kind)();
                    if matches!(k, BlockKind::Callout { .. }) {
                        continue;
                    }
                    let active = menus::same_kind(&head_kind, &k);
                    list = list.child(row(("tt", i), it.icon, it.label, false, false).checked(active).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            e.menu = None;
                            e.turn(k.clone(), false, window, cx);
                        }),
                    ));
                }
                Some(drop(Menu::TurnInto, x_turn).child(list).into_any_element())
            }
            Some(Menu::TbMore) => Some(
                div()
                    .absolute()
                    .when(more_up, |d| d.bottom(px(TOOLBAR_H + 4.)))
                    .when(!more_up, |d| d.top(px(TOOLBAR_H + 4.)))
                    .right_0()
                    .child(self.tb_more_menu(&folded, f32::from(if more_up { more_above } else { more_below }), cx))
                    .into_any_element(),
            ),
            _ => None,
        };
        Some(at(self.rel(pos), Anchor::TopLeft, bar.overlays(drop_el)))
    }
}

/// Where a bar `w` wide centred on `at` starts, kept `margin` inside its pane on both sides (the left one
/// when it is wider than the pane). All in window coordinates, as the pane's bounds are: the text toolbar's
/// limits were the page's own, so in a pane to the right it sat over the one on the left.
pub(super) fn bar_left(at: Pixels, w: Pixels, pane: Bounds<Pixels>, margin: Pixels) -> Pixels {
    let left = pane.left() + margin;
    (at - w / 2.).max(left).min((pane.right() - margin - w).max(left))
}

// Virtualized selections may have only one measured endpoint. Prefer the usual
// position above the first line or below the last, then keep clear of the moving end.
fn selection_anchor(
    start: Option<(Point<Pixels>, Pixels)>,
    end: Option<(Point<Pixels>, Pixels)>,
    backwards: bool,
    pane: Bounds<Pixels>,
) -> Option<Point<Pixels>> {
    let top = pane.top();
    let bottom = (pane.bottom() - px(40.)).max(top);
    let visible = |(p, h): &(Point<Pixels>, Pixels)| p.y + *h > top && p.y < pane.bottom();
    let (first, last) = (start.filter(visible), end.filter(visible));
    let (head, _) = if backwards { first.or(last) } else { last.or(first) }?;
    let y = first
        .map(|(p, _)| p.y - px(45.))
        .filter(|y| *y >= top)
        .or_else(|| last.map(|(p, h)| p.y + h + px(5.)).filter(|y| *y <= bottom))
        .unwrap_or(if head.y < top + pane.size.height * 0.5 { bottom } else { top });
    Some(point(head.x, y))
}

#[cfg(test)]
mod tests {

    use gpui::{Bounds, point, px, size};

    #[test]
    fn toolbar_tracks_a_virtualized_selection() {
        let pane = Bounds::new(point(px(0.), px(50.)), size(px(600.), px(400.)));
        let line = |y| Some((point(px(200.), px(y)), px(20.)));
        let y = |s, e| crate::editor::toolbar::selection_anchor(s, e, false, pane).map(|p| p.y);
        assert_eq!(y(line(120.), None), Some(px(75.)));
        assert_eq!(y(None, line(310.)), Some(px(335.)));
        assert_eq!(y(line(-20.), line(420.)), Some(px(50.)));
        assert_eq!(y(None, None), None);
    }
}
