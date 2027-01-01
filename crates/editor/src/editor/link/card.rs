//! The card over a link the pointer rests on.

use crate::design::{Button, ButtonSize, MenuItem, MenuSeparator, Popover, Separator, TipExt, ToastTone, icon};
use crate::editor::core::EditKind;
use crate::editor::format::Mark;
use crate::editor::link::{LinkRef, link_at};
use crate::editor::overlays::{at, row};
use crate::editor::toolbar::Tool;
use crate::editor::view::{Editor, Menu};
use crate::links::open;
use crate::model::Marks;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::time::Duration;

/// Show / hide delay of the hover card.
const CARD_DELAY: Duration = Duration::from_millis(1000);

const CARD_W: f32 = 8. + 184. + 8. + 32. + 32. + 9. + 32. + 8.;

const CARD_H: f32 = 40.;

/// The More button's left edge in the card.
const CARD_MORE_X: f32 = CARD_W - 8. - 24.;

/// The More menus: native-style, 200 wide.
const SUBMENU_W: f32 = crate::design::menu_w::SM;

impl Editor {
    /// Move the card towards what the pointer is over, after the delay.
    pub(super) fn sync_card(&mut self, cx: &mut Context<Self>) {
        let u = &mut self.link_ui;
        let busy = self.read_only || matches!(self.menu, Some(Menu::Link { .. })) || self.dragging;
        let want = if busy {
            None
        } else if u.over[0] || u.over[2] {
            u.card.clone()
        } else {
            u.target.clone()
        };
        if want == u.card {
            u.pending = None;
            return;
        }
        if u.pending.as_ref().is_some_and(|(w, _)| *w == want) {
            return;
        }
        let w = want.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CARD_DELAY).await;
            let _ = this.update(cx, |e, cx| {
                if e.link_ui.pending.as_ref().is_some_and(|(p, _)| *p == w) {
                    e.link_ui.pending = None;
                    e.set_card(w, cx);
                }
            });
        });
        u.pending = Some((want, task));
    }

    fn set_card(&mut self, card: Option<LinkRef>, cx: &mut Context<Self>) {
        let u = &mut self.link_ui;
        if card.is_some() {
            u.shown += 1;
        }
        u.card = card;
        u.more = false;
        u.over = [false; 3];
        cx.notify();
    }

    pub(crate) fn hide_link_card(&mut self, cx: &mut Context<Self>) {
        self.link_ui.pending = None;
        if self.link_ui.card.is_some() {
            self.set_card(None, cx);
        }
    }

    fn card_over(&mut self, i: usize, on: bool, cx: &mut Context<Self>) {
        self.link_ui.over[i] = on;
        if i > 0 {
            // More opens on hover and closes shortly after the pointer
            // leaves both the button and its menu.
            if on {
                self.link_ui.more_task = None;
                if !self.link_ui.more {
                    self.link_ui.more = true;
                    cx.notify();
                }
            } else if !self.link_ui.over[1] && !self.link_ui.over[2] {
                self.link_ui.more_task = Some(cx.spawn(async |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(200)).await;
                    let _ = this.update(cx, |e, cx| {
                        if !e.link_ui.over[1] && !e.link_ui.over[2] {
                            e.link_ui.more = false;
                            cx.notify();
                        }
                    });
                }));
            }
        }
        self.sync_card(cx);
    }

    fn remove_link(&mut self, (block, range): LinkRef, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_link_card(cx);
        self.core.checkpoint(EditKind::Other);
        if let Some(t) = self.core.text_mut(block) {
            t.update_marks(range, |m| m.link = None);
        }
        self.core.break_coalescing();
        self.changed_preserving_viewport(window, cx);
    }

    /// The URL of a link reference.
    pub(super) fn link_url(&self, (block, range): &LinkRef) -> Option<String> {
        self.core.text_of(*block).and_then(|t| link_at(t, range.start)).map(|(_, l)| l)
    }

    /// The hover card: URL, Edit link, Remove link | More.
    pub(crate) fn link_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lr = self.link_ui.card.clone()?;
        if self.menu.is_some() {
            return None;
        }
        let url = self.link_url(&lr)?;
        let rects = self.cache.borrow().get(&lr.0)?.rects_for(lr.1.clone());
        let first = *rects.first()?;
        let union = rects.iter().skip(1).fold(first, |a, b| a.union(b));
        let view_top = self.list.viewport_bounds().top();
        let x = union.center().x - px(CARD_W / 2.);
        let above = first.top() - px(7. + CARD_H) >= view_top;
        let (pos, corner) = if above {
            (point(x, first.top() - px(7.)), Anchor::BottomLeft)
        } else {
            (point(x, union.bottom() + px(7.)), Anchor::TopLeft)
        };
        let btn = |id: &'static str, ic: &'static str, on: bool| {
            Button::ghost(id)
                .sized(ButtonSize::Xs)
                .ml(px(8.))
                .selected(on)
                .when(on, |d| d.bg(crate::design::color::accent()))
                .child(icon(
                    ic,
                    18.,
                    if on { crate::design::color::foreground() } else { crate::design::color::muted_foreground() },
                ))
        };
        let edit = lr.clone();
        let remove = lr.clone();
        let more = self.link_ui.more;
        let submenu = more.then(|| {
            let u = url.clone();
            // A file or folder on this computer: where it is, too.
            let here = crate::links::local_path(&url);
            Popover::new("link-card-more")
                .menu()
                .absolute()
                .left(px(CARD_MORE_X - 9.))
                .top(px(8. + 24. + 2.))
                .w(px(SUBMENU_W))
                .on_hover(cx.listener(|e, h: &bool, _, cx| e.card_over(2, *h, cx)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(menu_item("lc-copy", "globe", "Copy original link").on_click(cx.listener(move |e, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(u.clone()));
                    e.link_ui.more = false;
                    e.toast_kind(ToastTone::Success, "Link copied to clipboard", cx);
                })))
                .when_some(here, |m, p| {
                    m.child(menu_item("lc-reveal", "folder", "Show in Finder").on_click(cx.listener(
                        move |e, _, _, cx| {
                            e.link_ui.more = false;
                            if !p.exists() {
                                e.toast_kind(ToastTone::Error, "The file was moved or deleted", cx)
                            } else {
                                cx.reveal_path(&p)
                            }
                            cx.notify();
                        },
                    )))
                })
        });
        let el = Popover::new("link-card")
            .relative()
            .h(px(CARD_H))
            .w(px(CARD_W))
            .p(px(8.))
            .flex()
            .items_center()
            .on_hover(cx.listener(|e, h: &bool, _, cx| e.card_over(0, *h, cx)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div().w(px(184.)).h(px(24.)).flex_none().px(px(6.)).flex().items_center().child(
                    div()
                        .ml(px(4.))
                        .pr(px(4.))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(crate::design::color::muted_foreground())
                        .child(crate::design::ui_text(crate::links::shown(&url))),
                ),
            )
            .child(btn("lc-edit", "pen-line", false).tip_above("Edit link", None).on_click(cx.listener(
                move |e, _, window, cx| {
                    let (b, r) = edit.clone();
                    e.open_link_panel(b, r, false, window, cx);
                },
            )))
            .child(
                btn("lc-remove", "unlink", false)
                    .tip_above("Remove link", None)
                    .on_click(cx.listener(move |e, _, window, cx| e.remove_link(remove.clone(), window, cx))),
            )
            .child(Separator::new().vertical().ml(px(8.)).h(px(18.)))
            .child(
                btn("lc-more", "layout-grid", more)
                    .on_hover(cx.listener(|e, h: &bool, _, cx| e.card_over(1, *h, cx)))
                    .on_click(cx.listener(|e, _, _, cx| {
                        e.link_ui.more = true;
                        cx.notify();
                    })),
            )
            .children(submenu)
            .with_animation(
                ("link-card-fade", self.link_ui.shown),
                Animation::new(Duration::from_millis(150)),
                |el, k| el.opacity(k),
            );
        let _ = window;
        Some(at(self.rel(pos), corner, el))
    }

    /// Hover only tracks an already open dropdown; clicks control its lifetime.
    pub(crate) fn tb_drop_over(&mut self, m: Menu, i: usize, on: bool, _cx: &mut Context<Self>) {
        self.link_ui.tb_task = None;
        if self.menu.as_ref() != Some(&m) {
            return;
        }
        self.link_ui.tb_over.retain(|value| *value != i);
        if on {
            self.link_ui.tb_over.push(i);
        }
    }

    /// The toolbar's More menu: what a narrow pane left off the bar (`folded`), search in the library, Search the web.
    pub(crate) fn tb_more_menu(&self, folded: &[Tool], room: f32, cx: &Context<Self>) -> Popover {
        let mark = |id: &'static str,
                    ic: &'static str,
                    label: &'static str,
                    keys: &'static str,
                    mark: Mark,
                    get: fn(&Marks) -> bool| {
            row(id, ic, label, false, false).checked(self.mark_active(get)).shortcut(keys).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    e.menu = None;
                    e.toggle_mark(mark, window, cx);
                }),
            )
        };
        let mut rows: Vec<MenuItem> = vec![];
        for t in folded {
            match t {
                Tool::Bold => rows.push(mark("tm-b", "bold", "Bold", "⌘ + B", Mark::Bold, |m| m.bold)),
                Tool::Strike => {
                    rows.push(mark("tm-s", "strikethrough", "Strikethrough", "⌘ + Shift + X", Mark::Strike, |m| {
                        m.strike
                    }))
                }
                Tool::Italic => rows.push(mark("tm-i", "italic", "Italic", "⌘ + I", Mark::Italic, |m| m.italic)),
                Tool::Underline => {
                    rows.push(mark("tm-u", "underline", "Underline", "⌘ + U", Mark::Underline, |m| m.underline))
                }
                Tool::Code => rows.push(mark("tm-code", "code", "Code", "⌘ + Control + C", Mark::Code, |m| m.code)),
                Tool::Link => rows.push(row("tm-link", "link", "Link", false, false).shortcut("⌘ + K").on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|e, _, window, cx| {
                        cx.stop_propagation();
                        e.menu = None;
                        e.link_from_selection(window, cx);
                    }),
                )),
                Tool::Equation => {
                    rows.push(row("tm-equation", "sigma", "Convert to equation", false, false).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _, window, cx| {
                            cx.stop_propagation();
                            e.menu = None;
                            e.selection_to_equation(window, cx);
                        }),
                    ))
                }
                Tool::Brush => rows.push(
                    row("tm-brush", "paint-roller", "Format painter", false, false)
                        .checked(self.painter.is_some())
                        .shortcut("⌘ + Control + Shift + C")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|e, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                e.brush_button(ev.click_count, window, cx);
                            }),
                        ),
                ),
                Tool::Turn | Tool::More | Tool::Rule => {}
            }
        }
        Popover::new("tb-more-menu")
            .menu()
            .w(px(if rows.is_empty() { SUBMENU_W } else { crate::design::menu_w::MD }))
            .when(!rows.is_empty(), |d| {
                d.fit(room).on_scroll(|_, _, cx| cx.stop_propagation()).children(rows).child(MenuSeparator::new())
            })
            .on_hover(cx.listener(|e, h: &bool, _, cx| e.tb_drop_over(Menu::TbMore, 1, *h, cx)))
            .child(menu_item("tm-web", "globe", "Search the web").on_click(cx.listener(|e, _, _, cx| {
                e.menu = None;
                let q = e.core.selected_text();
                open(cx, &web_search_url(&q));
                cx.notify();
            })))
    }
}

/// Percent-encode for a query value (`encodeURIComponent`).
fn encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Search the web: the site is a preference (the preferences), Google by default.
fn web_search_url(s: &str) -> String {
    search_with(s)
}

fn search_with(s: &str) -> String {
    format!("https://www.google.com/search?q={}", encode_query(s))
}

/// A menu row: glyph and label.
fn menu_item(id: &'static str, ic: &'static str, label: &'static str) -> MenuItem {
    MenuItem::new(id).icon(ic).label(label)
}

#[cfg(test)]
mod tests {

    #[test]
    fn web_search_encodes_the_query() {
        assert_eq!(
            crate::editor::link::card::search_with("中 &+"),
            "https://www.google.com/search?q=%E4%B8%AD%20%26%2B"
        );
    }
}
