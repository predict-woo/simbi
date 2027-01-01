//! The menus of a property: its kind, and the days of a date.

use crate::design::{Button, ButtonSize, MenuItem, MenuSeparator, Popover, icon};
use crate::editor::overlays::at;
use crate::editor::props::PropEdit;
use crate::editor::view::{Editor, Menu};
use fdl_core::props;
use fdl_core::props::{Kind, Value};
use gpui::*;

impl Editor {
    pub(super) fn close_date_menu(&mut self) {
        if matches!(self.menu, Some(Menu::PropDate { .. })) {
            self.menu = None
        }
    }

    /// A date or date-time value clicked: typed into where it is, a calendar under it.
    pub(super) fn open_date(&mut self, key: String, shown: String, window: &mut Window, cx: &mut Context<Self>) {
        self.start_prop_edit(PropEdit::Value(key.clone()), &shown, window, cx);
        let t = crate::design::calendar::today();
        let month = if props::is_date(shown.get(..10).unwrap_or("")) {
            (shown[..4].parse().unwrap_or(t.0), shown[5..7].parse().unwrap_or(t.1))
        } else {
            (t.0, t.1)
        };
        self.menu = Some(Menu::PropDate { key, month });
        cx.notify();
    }

    /// A day picked in the calendar (None: Clear): the value, a date-time keeping its time.
    fn pick_date(
        &mut self,
        key: &str,
        day: Option<crate::design::calendar::Day>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.props_ui.edit = None;
        self.menu = None;
        let src = self.props_src();
        let Some(p) = props::get(&src, key) else { return };
        let v = match (p.value.kind(key), day) {
            (Some(Kind::DateTime), Some((y, m, d))) => {
                let time = match &p.value {
                    Value::DateTime(s) if s.len() >= 16 => s[11..16].to_string(),
                    _ => "00:00".into(),
                };
                Value::DateTime(format!("{y:04}-{m:02}-{d:02}T{time}"))
            }
            (Some(Kind::DateTime), None) => Value::DateTime(String::new()),
            (_, Some((y, m, d))) => Value::Date(format!("{y:04}-{m:02}-{d:02}")),
            (_, None) => Value::Date(String::new()),
        };
        self.write_props(props::set(&src, key, &v), window, cx);
        self.refocus_page(window, cx);
    }

    /// shadcn's DatePicker under a date's value: the calendar, Today and Clear.
    pub(crate) fn prop_date_menu(&self, key: &str, month: (i64, u32), cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.props_ui.val_bounds.borrow().get(key).copied()?;
        // the day typed so far, else the value's
        let typed = self.props_ui.edit.as_ref().map(|(_, f, _)| f.read(cx).text.trim().to_string()).unwrap_or_default();
        let day = typed
            .get(..10)
            .filter(|d| props::is_date(d))
            .map(|d| (d[..4].parse().unwrap_or(0), d[5..7].parse().unwrap_or(1), d[8..10].parse().unwrap_or(1)));
        let me = cx.entity().downgrade();
        let (k1, k2, k3, k4) = (key.to_string(), key.to_string(), key.to_string(), key.to_string());
        let (w1, w2, w3, w4) = (me.clone(), me.clone(), me.clone(), me);
        let cal = crate::design::Calendar::new("prop-cal", month.0, month.1)
            .selected(day)
            .on_pick(move |d, window, cx| {
                let k = k1.clone();
                let _ = w1.update(cx, |e, cx| e.pick_date(&k, Some(d), window, cx));
            })
            .on_month(move |y, m, _, cx| {
                let k = k2.clone();
                let _ = w2.update(cx, |e, cx| {
                    e.menu = Some(Menu::PropDate { key: k, month: (y, m) });
                    cx.notify()
                });
            });
        let foot = div()
            .px(px(12.))
            .pb(px(12.))
            .flex()
            .justify_between()
            .child(
                Button::outline("prop-cal-today")
                    .sized(ButtonSize::Xs)
                    .label("Today")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        let k = k3.clone();
                        let _ =
                            w3.update(cx, |e, cx| e.pick_date(&k, Some(crate::design::calendar::today()), window, cx));
                    }),
            )
            .child(
                Button::ghost("prop-cal-clear")
                    .sized(ButtonSize::Xs)
                    .label("Clear")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        let k = k4.clone();
                        let _ = w4.update(cx, |e, cx| e.pick_date(&k, None, window, cx));
                    }),
            );
        let pop = Popover::new("prop-date")
            .p(px(0.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(cal)
            .child(foot);
        let (pos, corner) = crate::design::hang(b, None);
        Some(at(self.rel(pos), corner, pop))
    }

    pub(super) fn open_prop_menu(&mut self, key: String, cx: &mut Context<Self>) {
        self.menu = if matches!(&self.menu, Some(Menu::Prop { key: k }) if *k == key) {
            None
        } else {
            Some(Menu::Prop { key })
        };
        cx.notify();
    }

    /// A name's menu: its type, Rename, Delete (Radix's DropdownMenu, hung from the name).
    pub(crate) fn prop_menu(&self, key: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.props_ui.key_bounds.borrow().get(key).copied()?;
        let src = self.props_src();
        let p = props::get(&src, key)?;
        let kind = p.value.kind(key);
        let muted = crate::design::color::muted_foreground();
        let stop = |i: MenuItem| i.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let mut menu = Popover::new("prop-menu")
            .menu()
            .w(px(crate::design::menu_w::SM))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if kind.is_some() {
            menu = menu.child(crate::design::MenuLabel::new("Property type"));
            for k in Kind::ALL {
                let (key, value) = (key.to_string(), p.value.clone());
                menu = menu.child(
                    stop(
                        MenuItem::new(SharedString::from(format!("prop-kind-{}", k.label())))
                            .leading(icon(k.glyph(), 16., muted))
                            .label(k.label())
                            .checked(kind == Some(k)),
                    )
                    .on_click(cx.listener(move |e, _, window, cx| {
                        e.menu = None;
                        e.set_prop(&key, value.convert(k), window, cx)
                    })),
                );
            }
            menu = menu.child(MenuSeparator::new());
        } else {
            menu = menu.child(
                stop(MenuItem::new("prop-source").leading(icon("code", 16., muted)).label("Edit in source")).on_click(
                    cx.listener(|e, _, window, cx| {
                        let s = e.props_src();
                        e.start_prop_edit(PropEdit::Source, &s, window, cx)
                    }),
                ),
            );
        }
        let k = key.to_string();
        menu = menu.child(
            stop(MenuItem::new("prop-rename").leading(icon("pen-line", 16., muted)).label("Rename")).on_click(
                cx.listener(move |e, _, window, cx| e.start_prop_edit(PropEdit::Key(k.clone()), &k, window, cx)),
            ),
        );
        let k = key.to_string();
        menu = menu.child(
            stop(
                MenuItem::new("prop-remove")
                    .leading(icon("trash-2", 16., crate::design::color::destructive()))
                    .label("Remove property")
                    .destructive(true),
            )
            .on_click(cx.listener(move |e, _, window, cx| {
                e.menu = None;
                let src = e.props_src();
                e.write_props(props::remove(&src, &k), window, cx);
            })),
        );
        let (pos, corner) = crate::design::hang(b, None);
        Some(at(self.rel(pos), corner, menu))
    }
}
