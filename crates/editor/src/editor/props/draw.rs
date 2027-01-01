//! The properties as they are drawn.

use crate::design::{Badge, Button, ButtonSize, Checkbox, geo, icon};
use crate::editor::props::{KEY_W, PropEdit, row_h, slot};
use crate::editor::view::{Editor, Menu};
use crate::input::TextField;
use crate::theme::Theme;
use fdl_core::props;
use fdl_core::props::{Kind, Value};
use gpui::prelude::FluentBuilder;
use gpui::*;

impl Editor {
    /// The panel under the title (None: nothing to show).
    pub(crate) fn props_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // the properties preference off: no panel (the front matter stays in the file as it is)
        if !crate::prefs::properties() || !self.has_props_panel() {
            return None;
        }
        let src = self.props_src();
        let ro = self.read_only;
        let editing = self.props_ui.edit.as_ref().map(|(w, f, _)| (w.clone(), f.clone()));
        let folded = self.props_ui.folded && editing.is_none();
        let source = matches!(editing, Some((PropEdit::Source, _)));
        let muted = crate::design::color::muted_foreground();
        let text_sm = geo().text;
        let hov = |id: ElementId| {
            div()
                .id(id)
                .h(px(row_h()))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(geo().field_sm_r))
                .cursor_default()
                .when(!ro, |d| d.hover(|s| s.bg(crate::design::color::accent())))
        };
        // Properties ▾ ……… source
        let head = div()
            .group("props-head")
            .h(px(row_h()))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                hov("props-fold".into())
                    .ml(px(-8.))
                    .gap(px(4.))
                    .text_size(px(text_sm))
                    .text_color(muted)
                    .child(
                        icon("chevron-down", 14., muted)
                            .with_transformation(Transformation::rotate(percentage(if folded { -0.25 } else { 0. }))),
                    )
                    .child("Properties")
                    .on_click(cx.listener(|e, _, _, cx| {
                        e.props_ui.folded = !e.props_ui.folded;
                        cx.notify()
                    })),
            )
            .child(div().flex_1())
            .when(!ro, |d| {
                d.child(
                    Button::ghost("props-source")
                        .sized(ButtonSize::Xs)
                        .icon("code")
                        .label(if source { "Done" } else { "Source" })
                        .text_color(muted)
                        .when(!source, |b| b.opacity(0.).group_hover("props-panel", |s| s.opacity(1.)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |e, _, window, cx| {
                            if source {
                                e.commit_prop_edit(window, cx);
                                e.refocus_page(window, cx)
                            } else {
                                let s = e.props_src();
                                e.start_prop_edit(PropEdit::Source, &s, window, cx)
                            }
                        })),
                )
            });
        let mut panel = div()
            .group("props-panel")
            .relative()
            .mt(px(4.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .child(head)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if folded {
            return Some(panel.into_any_element());
        }
        if source {
            let f = editing.map(|(_, f)| f).unwrap();
            let el = div()
                .mt(px(2.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(geo().field_r))
                .border_1()
                .border_color(crate::design::color::ring())
                .bg(crate::design::color::background())
                .text_size(px(13.))
                .child(f);
            return Some(panel.child(el).into_any_element());
        }
        let bounds = self.props_ui.key_bounds.clone();
        bounds.borrow_mut().clear();
        self.props_ui.val_bounds.borrow_mut().clear();
        let mut seen = std::collections::HashSet::new();
        for p in props::parse(&src) {
            if !seen.insert(p.key.clone()) {
                continue;
            }
            let key = p.key.clone();
            let kind = p.value.kind(&key);
            let glyph = kind.map_or("braces", Kind::glyph);
            let menu_open = matches!(&self.menu, Some(Menu::Prop { key: k }) if *k == key);
            let key_cell = match &editing {
                Some((PropEdit::Key(k), f)) if *k == key => div()
                    .w(px(KEY_W))
                    .flex_none()
                    .h(px(row_h()))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(geo().field_sm_r))
                    .border_1()
                    .border_color(crate::design::color::ring())
                    .child(f.clone())
                    .into_any_element(),
                _ => {
                    let rec = bounds.clone();
                    let k = key.clone();
                    hov(SharedString::from(format!("prop-key-{key}")).into())
                        .w(px(KEY_W))
                        .flex_none()
                        .gap(px(6.))
                        .when(menu_open, |d| d.bg(crate::design::color::accent()))
                        .child(icon(glyph, 14., muted))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(text_sm))
                                .text_color(muted)
                                .child(key.clone()),
                        )
                        .child(
                            canvas(
                                move |b, _, _| {
                                    rec.borrow_mut().insert(k.clone(), b);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .when(!ro, |d| {
                            let k = key.clone();
                            d.on_click(cx.listener(move |e, _, _, cx| e.open_prop_menu(k.clone(), cx)))
                        })
                        .into_any_element()
                }
            };
            let rec = self.props_ui.val_bounds.clone();
            let k = key.clone();
            let value_cell = div()
                .flex_1()
                .min_w_0()
                .flex()
                .relative()
                .child(self.prop_value_el(&key, &p.value, kind, editing.as_ref(), cx))
                .child(
                    canvas(
                        move |b, _, _| {
                            rec.borrow_mut().insert(k.clone(), b);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );
            panel = panel.child(div().flex().items_start().gap(px(4.)).child(key_cell).child(value_cell));
        }
        if !ro {
            panel = panel.child(match &editing {
                Some((PropEdit::NewKey, f)) => div()
                    .w(px(KEY_W))
                    .h(px(row_h()))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(geo().field_sm_r))
                    .border_1()
                    .border_color(crate::design::color::ring())
                    .child(f.clone())
                    .into_any_element(),
                _ => hov("props-add".into())
                    .w(px(KEY_W))
                    .gap(px(6.))
                    .text_size(px(text_sm))
                    .text_color(muted)
                    .child(icon("plus", 14., muted))
                    .child("Add property")
                    .on_click(cx.listener(|e, _, window, cx| e.add_prop(window, cx)))
                    .into_any_element(),
            });
        }
        Some(panel.into_any_element())
    }

    /// A value's cell: what it is, by its type; a field while it's typed in.
    fn prop_value_el(
        &self,
        key: &str,
        v: &Value,
        kind: Option<Kind>,
        editing: Option<&(PropEdit, Entity<TextField>)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ro = self.read_only;
        let text_sm = geo().text;
        let cell = |id: String| {
            div()
                .id(SharedString::from(id))
                .flex_1()
                .min_w_0()
                .min_h(px(row_h()))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(geo().field_sm_r))
                .cursor_default()
                .text_size(px(text_sm))
                .text_color(Theme::text())
        };
        let typing = |w: &PropEdit| matches!(editing, Some((e, _)) if e == w);
        let field = |f: &Entity<TextField>| f.clone();
        let k = key.to_string();
        match kind {
            Some(Kind::Checkbox) => {
                let on = matches!(v, Value::Checkbox(true));
                cell(format!("prop-val-{key}"))
                    .when(!ro, |d| {
                        d.hover(|s| s.bg(crate::design::color::accent())).on_click(
                            cx.listener(move |e, _, window, cx| e.set_prop(&k, Value::Checkbox(!on), window, cx)),
                        )
                    })
                    .child(Checkbox::new(on))
                    .into_any_element()
            }
            Some(Kind::List) => {
                let items = v.items();
                let adding = typing(&PropEdit::Item(key.to_string()));
                let mut d = cell(format!("prop-val-{key}")).flex_wrap().gap(px(4.)).py(px(4.));
                for (i, it) in items.iter().enumerate() {
                    let chip = Badge::chip(it.clone(), slot(it)).max_w(px(180.)).when(adding, |b| b.closable());
                    let k = k.clone();
                    d = d.child(div().id(SharedString::from(format!("prop-item-{key}-{i}"))).child(chip).when(
                        adding,
                        |c| {
                            c.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |e, _, window, cx| {
                                    cx.stop_propagation();
                                    let src = e.props_src();
                                    let mut items = props::get(&src, &k).map(|p| p.value.items()).unwrap_or_default();
                                    if i < items.len() {
                                        items.remove(i);
                                    }
                                    e.write_props(props::set(&src, &k, &Value::List(items)), window, cx);
                                }),
                            )
                        },
                    ));
                }
                if let Some((_, f)) = editing.filter(|_| adding) {
                    d = d.child(div().min_w(px(80.)).flex_1().child(field(f)));
                } else if items.is_empty() {
                    d = d.child(div().text_color(crate::design::color::placeholder()).child("Empty"));
                }
                d.when(!ro && !adding, |d| {
                    d.hover(|s| s.bg(crate::design::color::accent())).on_click(
                        cx.listener(move |e, _, window, cx| {
                            e.start_prop_edit(PropEdit::Item(k.clone()), "", window, cx)
                        }),
                    )
                })
                .when(adding, |d| d.border_1().border_color(crate::design::color::ring()))
                .into_any_element()
            }
            None => {
                // YAML the panel doesn't edit: shown as it is, edited in source.
                cell(format!("prop-val-{key}"))
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_family(crate::theme::CODE_FONT)
                            .text_size(px(13.))
                            .text_color(crate::design::color::muted_foreground())
                            .child(v.display()),
                    )
                    .when(!ro, |d| {
                        d.hover(|s| s.bg(crate::design::color::accent())).on_click(cx.listener(|e, _, window, cx| {
                            let s = e.props_src();
                            e.start_prop_edit(PropEdit::Source, &s, window, cx)
                        }))
                    })
                    .into_any_element()
            }
            Some(_) => {
                if let Some((_, f)) = editing.filter(|_| typing(&PropEdit::Value(key.to_string()))) {
                    return cell(format!("prop-val-{key}"))
                        .border_1()
                        .border_color(crate::design::color::ring())
                        .child(div().flex_1().child(field(f)))
                        .into_any_element();
                }
                let shown = v.display();
                let empty = shown.is_empty();
                let hint = match kind {
                    Some(Kind::Date) => "YYYY-MM-DD",
                    Some(Kind::DateTime) => "YYYY-MM-DDTHH:MM",
                    Some(Kind::Number) => "0",
                    _ => "Empty",
                };
                cell(format!("prop-val-{key}"))
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(empty, |d| d.text_color(crate::design::color::placeholder()))
                            .child(if empty { hint.to_string() } else { shown.clone() }),
                    )
                    .when(!ro, |d| {
                        d.hover(|s| s.bg(crate::design::color::accent())).on_click(cx.listener(
                            move |e, _, window, cx| {
                                if matches!(kind, Some(Kind::Date | Kind::DateTime)) {
                                    e.open_date(k.clone(), shown.clone(), window, cx)
                                } else {
                                    e.start_prop_edit(PropEdit::Value(k.clone()), &shown, window, cx)
                                }
                            },
                        ))
                    })
                    .into_any_element()
            }
        }
    }
}
