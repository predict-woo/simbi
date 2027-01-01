//! The outline beside the page.

use crate::design::{Pointer, TipExt, TipSide, icon, ui_text};
use crate::editor::core::TITLE;
use crate::editor::outline::drag::CatDrag;
use crate::editor::outline::entries::CatEntry;
use crate::editor::outline::labels::{rich_cut, rich_label};
use crate::editor::outline::{CAT_TOP, CatMode, FLOAT_X, INDENT, PIN_H, RESPONSE_MAX, ROW_H};
use crate::editor::view::Editor;
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::rc::Rc;

impl Editor {
    pub(crate) fn render_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mode = self.layout.cat;
        self.cat_rect.set(None);
        self.cat_pin_rect.set(None);
        if mode == CatMode::None {
            return None;
        }
        // When a narrow-margin block handle
        // overlaps the button, hide the button's visual while hovering the text
        // or grip, but keep its rect tracked so moving onto the button's spot
        // clears `hover` and brings the button right back.
        let top = CAT_TOP;
        let overlapped = mode == CatMode::Unpinned
            && self.handle_block().is_some_and(|hb| {
                let pr = unpinned_button_bounds(self.content_origin.get(), top);
                self.handle_rect(hb, self.is_empty_line(hb)).is_some_and(|hr| hr.intersects(&pr))
            });
        let floating = mode == CatMode::Forced;
        let pinned = self.cat_pinned;
        // where it is in the margin, as the panel floats out of it
        let pin_x = px(if floating { 14. - FLOAT_X } else { 14. });
        let pin = crate::design::Button::ghost(SharedString::from(format!("cat-pin-{pinned}")))
            .sized(crate::design::ButtonSize::Xs)
            .absolute()
            .left(pin_x)
            .top(px(10.))
            .when(overlapped, |b| b.opacity(0.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // a move, not `on_hover`: the tooltip below takes the element's one hover listener
            .when(mode == CatMode::Unpinned, |b| {
                b.on_mouse_move(cx.listener(|ed, _: &MouseMoveEvent, _, cx| {
                    if ed.hover.take().is_some() {
                        cx.notify();
                    }
                }))
            })
            .child(icon(
                if pinned { "catalogue-collapse" } else { "catalogue-list" },
                16.,
                crate::design::color::muted_foreground(),
            ))
            .tip_label(if pinned { "Hide table of contents" } else { "Show table of contents" }.into(), TipSide::Above)
            .on_click(cx.listener(move |ed, _, _, cx| ed.set_cat_pinned(!pinned, cx)));
        // When unpinned, wrap the toggle in `deferred` with priority 2 (above block handles at 1)
        // so a handle on a narrow margin never covers or blocks the Show outline button.
        let pin: AnyElement = if mode == CatMode::Unpinned {
            deferred(pin).with_priority(crate::design::layer::MENU).into_any_element()
        } else {
            pin.into_any_element()
        };

        let pane = self.pane_size();
        let list_w = match mode {
            CatMode::Pinned(u) => Some(u.min(RESPONSE_MAX) - 4.),
            CatMode::Forced => Some(self.cat_width.1.min(f32::from(pane.width) - 2. * FLOAT_X) - 4.),
            _ => None,
        };
        let body = list_w.map(|w| self.catalogue_list(w, f32::from(pane.height) - top - PIN_H - 40., window, cx));
        let edge = px(if floating { FLOAT_X } else { 0. });
        let pin_rect = self.cat_pin_rect.clone();
        Some(
            div()
                .id("catalogue")
                .absolute()
                .left(edge)
                .top(px(top))
                .pl(px(4.))
                .pt(px(PIN_H))
                .when(list_w.is_some(), |d| {
                    d.block_mouse_except_scroll().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                })
                .cursor(CursorStyle::Arrow)
                .when(list_w.is_none(), |d| {
                    d.w(px(42.)).h(px(PIN_H)).pt_0().child(
                        canvas(
                            move |b, _, _| {
                                pin_rect.set(Some(Bounds::new(
                                    point(b.left() + px(14.), b.top() + px(10.)),
                                    size(px(28.), px(24.)),
                                )))
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                })
                // Glass over the text: the popover's face, translucent, with its ring and drop, so
                // the list reads as a layer above the page, not as text over text.
                // Opaque (Feishu's): text showing through at 5% read as text over text in the dark.
                // The ring at least one device pixel, which 0.5pt is not on a 1x screen.
                .when(floating, |d| {
                    let mut sh = crate::design::shadow::popover();
                    if let Some(r) = sh.first_mut() {
                        r.spread_radius = r.spread_radius.max(px(1. / window.scale_factor()));
                    }
                    let rect = self.cat_rect.clone();
                    d.bg(crate::design::color::popover())
                        .rounded(px(crate::design::R))
                        .shadow(sh)
                        .child(canvas(move |b, _, _| rect.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                })
                .child(pin)
                .children(body)
                .into_any_element(),
        )
    }

    fn catalogue_list(&mut self, width: f32, max_h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Catalogue-only folding: hide everything deeper below a folded row.
        let entries = self.cat_entries.clone();
        let mut rows: Vec<(CatEntry, bool)> = vec![];
        let mut hide_below: Option<usize> = None;
        for (i, e) in entries.iter().enumerate() {
            if let Some(l) = hide_below {
                if e.level > l {
                    continue;
                }
                hide_below = None;
            }
            let parent = e.id != TITLE && entries.get(i + 1).is_some_and(|n| n.level > e.level);
            if parent && self.cat_collapsed.contains(&e.id) {
                hide_below = Some(e.level);
            }
            rows.push((e.clone(), parent));
        }
        let active = self.cat_active;
        if active != self.cat_shown_active {
            self.cat_shown_active = active;
            if let Some(ix) = rows.iter().position(|(e, _)| Some(e.id) == active) {
                self.cat_scroll.scroll_to_item(ix, ScrollStrategy::Top);
            }
        }
        self.cat_rows = rows.iter().map(|(e, _)| (e.id, e.level)).collect();
        let collapsed = self.cat_collapsed.clone();
        let mut style = window.text_style();
        style.font_family = crate::theme::UI_FONT.into();
        let entity = cx.entity();
        let hover = self.cat_hover;
        let n = rows.len();
        let rows = Rc::new(rows);
        let h = (n as f32 * ROW_H + 22.).min(max_h.max(ROW_H));
        let scrolls = n as f32 * ROW_H + 22. > h;
        // a list that scrolls runs out to the side, its rows `room_for` clear of the shared scrollbar's lane
        let text_w = if scrolls { width - crate::design::scroll::room_for(0.) } else { width - 11. };
        let list = uniform_list("catalogue-list", n, move |range, window, cx| {
            range
                .map(|ix| {
                    let (e, parent) = &rows[ix];
                    let folded = collapsed.contains(&e.id);
                    let title = e.id == TITLE;
                    let size = if title { 14. } else { 13. };
                    let fold_w = 16.;
                    let indent = INDENT * (e.level - 1) as f32;
                    let avail = text_w - indent - fold_w;
                    // The outline: quiet secondary rows, the current one in full text colour.
                    let on = Some(e.id) == active;
                    let strong = title || e.h1 || on;
                    let full_w = match &e.rich {
                        Some(_) => {
                            if strong {
                                e.w.1
                            } else {
                                e.w.0
                            }
                        }
                        None => {
                            let runs = crate::design::ui_runs(
                                &e.text,
                                &TextStyle { font_size: px(size).into(), ..style.clone() },
                                &[],
                                style.color,
                            );
                            f32::from(window.text_system().shape_line(e.text.clone(), px(size), &runs, None).width)
                        }
                    };
                    let color = if on { Theme::text() } else { Theme::text_caption() };
                    let (id, ent, ent2, ent3) = (e.id, entity.clone(), entity.clone(), entity.clone());
                    let group = SharedString::from(format!("cat-row-{ix}"));
                    let row = div()
                        .id(("cat-row", ix))
                        .relative()
                        .group(group.clone())
                        .w(px(text_w))
                        .h(px(ROW_H))
                        .pb(px(8.))
                        .pl(px(indent))
                        .flex()
                        .cursor_control()
                        .child(
                            div().id(("cat-fold", ix)).flex_none().w(px(fold_w)).h(px(22.)).px(px(3.)).py(px(6.)).when(
                                *parent,
                                |d| {
                                    d.child(
                                        div()
                                            .size(px(10.))
                                            .when(!folded, |d| {
                                                d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
                                            })
                                            .child(
                                                icon(
                                                    if folded { "triangle-right" } else { "triangle-down" },
                                                    10.,
                                                    Theme::icon(),
                                                )
                                                .hover(|s| s.text_color(Theme::text())),
                                            ),
                                    )
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        ent2.update(cx, |ed, cx| {
                                            if !ed.cat_collapsed.remove(&id) {
                                                ed.cat_collapsed.insert(id);
                                            }
                                            cx.notify();
                                        });
                                    })
                                },
                            ),
                        )
                        .child(
                            div()
                                .id(("cat-label", ix))
                                .flex_1()
                                .min_w_0()
                                .h(px(22.))
                                .text_size(px(size))
                                .line_height(px(22.))
                                .when(strong, |d| d.font_weight(FontWeight::SEMIBOLD))
                                .text_color(color)
                                .hover(|s| s.text_color(Theme::text()))
                                .whitespace_nowrap()
                                .map(|d| match &e.rich {
                                    None => d.overflow_hidden().text_ellipsis().child(ui_text(e.text.clone())),
                                    // A formula row: the label drawn rich, clipped, and an ellipsis when it is cut,
                                    // in the colour a plain row's hover gives it.
                                    Some(rich) => {
                                        let ent = entity.clone();
                                        let hot = if hover == Some(id) { Theme::text() } else { color };
                                        d.flex()
                                            .on_hover(move |h, _, cx| {
                                                ent.update(cx, |ed, cx| {
                                                    let next =
                                                        if *h { Some(id) } else { ed.cat_hover.filter(|x| *x != id) };
                                                    if ed.cat_hover != next {
                                                        ed.cat_hover = next;
                                                        cx.notify();
                                                    }
                                                })
                                            })
                                            // clipped in a box 6 taller each way than the row, so a fraction, taller than
                                            // the 22pt line, is drawn whole into the gap between rows (GPUI's x-only
                                            // overflow still clips y at the bounds)
                                            .relative()
                                            .child(
                                                div()
                                                    .absolute()
                                                    .left_0()
                                                    .right_0()
                                                    .top(px(-6.))
                                                    .h(px(34.))
                                                    .flex()
                                                    .items_center()
                                                    .overflow_hidden()
                                                    .child(rich_label(
                                                        id,
                                                        &if full_w > avail {
                                                            rich_cut(e, rich, strong, avail, window, cx)
                                                        } else {
                                                            rich.clone()
                                                        },
                                                        hot,
                                                        strong,
                                                    )),
                                            )
                                    }
                                }),
                        )
                        // Held, a heading can be dragged to another place in the outline.
                        .when(!title, |d| {
                            d.on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                                let from = ev.position;
                                ent3.update(cx, |ed, _| {
                                    ed.cat_drag = Some(CatDrag { id, from, started: false, drop: None })
                                });
                            })
                        })
                        .on_click(move |_, _, cx| {
                            ent.update(cx, |ed, cx| {
                                // A drag let go on its own row isn't a click.
                                if !ed.cat_drag.as_ref().is_some_and(|d| d.started) {
                                    ed.jump_to_heading(id, cx)
                                }
                            })
                        });
                    if full_w > avail { row.tip_label(e.text.to_string(), TipSide::Right) } else { row }
                })
                .collect()
        })
        .track_scroll(&self.cat_scroll)
        .w(px(if scrolls { width } else { width - 11. }))
        .h(px(h))
        // A list that scrolls ends 44 below its last row: GPUI 0.2's
        // uniform_list counted the bottom padding twice.
        .pb(px(if scrolls { 44. } else { 22. }));
        // A list that scrolls keeps the wheel: the page under it stays put.
        let handle = self.cat_scroll.0.borrow().base_handle.clone();
        let top = self.cat_list_top.clone();
        let mark = self.cat_drop_mark(width);
        let dragging = self.cat_drag.as_ref().is_some_and(|d| d.started);
        div()
            .id("cat-list-box")
            .relative()
            .w(px(width))
            .when(scrolls, |d| d.on_scroll(|_, _, cx| cx.stop_propagation()))
            .child(canvas(move |b, _, _| top.set(b.top()), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .child(list)
            .child(self.cat_bar.render(&handle))
            .children(mark)
            .when(dragging, |d| d.cursor(CursorStyle::ClosedHand))
            .on_mouse_move(cx.listener(|ed, ev: &MouseMoveEvent, _, cx| {
                ed.cat_drag_move(ev.position, ev.pressed_button == Some(MouseButton::Left), cx)
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|ed, _, window, cx| ed.cat_drag_end(window, cx)))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|ed, _, _, cx| {
                    ed.cat_drag = None;
                    cx.notify()
                }),
            )
            .on_hover(cx.listener(|ed, h: &bool, _, cx| {
                // Out of the outline, nowhere to drop.
                if !*h && let Some(d) = &mut ed.cat_drag {
                    d.drop = None;
                    cx.notify()
                }
            }))
            .into_any_element()
    }
}

/// The unpinned Show outline button's bounds in window coordinates, for a pane at `origin` of `pane`
/// size with the catalogue container at `top`.
pub(super) fn unpinned_button_bounds(origin: Point<Pixels>, top: f32) -> Bounds<Pixels> {
    Bounds::new(point(origin.x + px(4. + 14.), origin.y + px(top + 10.)), size(px(28.), px(24.)))
}
