//! Properties: the page's front matter as a panel above the text. Rows of name and value; a name's menu changes its type,
//! renames or removes it; source edits the YAML itself. Every change is one
//! `Core::set_props` (one undo step); the text it writes comes from
//! `fdl_core::props`, which rewrites only the lines of the property changed.
mod draw;
mod menus;

use crate::design::geo;
use crate::editor::view::Editor;
use crate::input::{TextField, TextFieldEvent};
use crate::theme::Theme;
use fdl_core::props;
use fdl_core::props::{Kind, Value};
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A row's height (the design system's small field).
fn row_h() -> f32 {
    geo().field_sm_h
}

/// The name column (icon, name), the same on every page.
const KEY_W: f32 = 148.;

/// What is being typed into the panel.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PropEdit {
    /// The value of the property named so.
    Value(String),
    /// A property's new name.
    Key(String),
    /// The name of one being added.
    NewKey,
    /// The next item of a list.
    Item(String),
    /// The YAML itself.
    Source,
}

#[derive(Default)]
pub(crate) struct PropsUi {
    /// Properties folded away (this page, while it's open).
    pub(crate) folded: bool,
    pub(crate) edit: Option<(PropEdit, Entity<TextField>, Subscription)>,
    /// Where each name was drawn (last frame), for its menu.
    pub(crate) key_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// Where each value was drawn, for a date's calendar.
    pub(crate) val_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
}

/// A name as typed, without the `:` (or `：`) a YAML habit puts after it.
fn key_typed(s: &str) -> &str {
    s.trim().trim_end_matches([':', '：']).trim_end()
}

/// A list item's chip colour: the same words, the same colour, on every page.
pub(crate) fn slot(s: &str) -> usize {
    s.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)) % 9
}

impl Editor {
    fn props_src(&self) -> String {
        self.core.doc.props.clone().unwrap_or_default()
    }

    /// Whether the panel shows: there are properties, or one is being added.
    pub(crate) fn has_props_panel(&self) -> bool {
        !props::parse(&self.props_src()).is_empty()
            || matches!(self.props_ui.edit, Some((PropEdit::NewKey | PropEdit::Source, ..)))
    }

    /// Writes `yaml` as the page's properties: one undo step.
    fn write_props(&mut self, yaml: String, window: &mut Window, cx: &mut Context<Self>) {
        self.core.set_props(yaml);
        self.changed_preserving_viewport(window, cx);
    }

    /// Add property (the header's entry, the panel's last row): a name to type.
    pub(crate) fn add_prop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.props_ui.folded = false;
        self.start_prop_edit(PropEdit::NewKey, "", window, cx);
    }

    /// Starts typing `what`, the field holding `text`.
    fn start_prop_edit(&mut self, what: PropEdit, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let source = what == PropEdit::Source;
        let placeholder = match &what {
            PropEdit::NewKey | PropEdit::Key(_) => "Property name",
            PropEdit::Item(_) => "Add…",
            PropEdit::Source => "key: value",
            PropEdit::Value(_) => "Empty",
        };
        let f = cx.new(|cx| {
            let mut f = TextField::new(placeholder, cx);
            f.size = geo().text;
            f.line_height = row_h() - 8.;
            f.color = Theme::text();
            if source {
                f.multiline = true;
                f.wrap = true;
                f.mono = true;
                f.line_height = 22.;
            }
            f.set_text(text, cx);
            f.select_all_text(cx);
            f
        });
        let sub = cx.subscribe_in(&f, window, |e, _, ev: &TextFieldEvent, window, cx| e.on_prop_field(*ev, window, cx));
        window.focus(&f.focus_handle(cx), cx);
        self.props_ui.edit = Some((what, f, sub));
        cx.notify();
    }

    fn on_prop_field(&mut self, ev: TextFieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((what, f, _)) = &self.props_ui.edit else { return };
        let (what, f) = (what.clone(), f.clone());
        match ev {
            TextFieldEvent::Cancel => {
                self.props_ui.edit = None;
                self.close_date_menu();
                self.refocus_page(window, cx);
            }
            // a list takes item after item; ⏎ on an empty one ends it
            TextFieldEvent::Submit if matches!(what, PropEdit::Item(_)) && !f.read(cx).text.trim().is_empty() => {
                self.commit_prop_edit(window, cx);
                f.update(cx, |f, cx| f.set_text("", cx));
                if let PropEdit::Item(k) = what {
                    self.start_prop_edit(PropEdit::Item(k), "", window, cx)
                }
            }
            TextFieldEvent::Submit if what == PropEdit::Source => {}
            TextFieldEvent::Submit | TextFieldEvent::Tab => {
                self.commit_prop_edit(window, cx);
                if self.props_ui.edit.is_none() {
                    self.refocus_page(window, cx)
                }
            }
            TextFieldEvent::BackspaceEmpty => {
                if let PropEdit::Item(k) = &what {
                    let src = self.props_src();
                    if let Some(p) = props::get(&src, k) {
                        let mut items = p.value.items();
                        if items.pop().is_some() {
                            self.write_props(props::set(&src, k, &Value::List(items)), window, cx)
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// The page takes the keyboard back, the caret where it was.
    fn refocus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// What was typed goes into the properties; the field closes (but for a
    /// new property's name, which moves on to its value).
    pub(crate) fn commit_prop_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((what, f, _)) = self.props_ui.edit.take() else { return };
        self.close_date_menu();
        let text = f.read(cx).text.clone();
        let src = self.props_src();
        match what {
            PropEdit::Value(k) => {
                let kind = props::get(&src, &k).and_then(|p| p.value.kind(&k)).unwrap_or(Kind::Text);
                self.write_props(props::set(&src, &k, &Value::typed(kind, &text)), window, cx);
            }
            PropEdit::Key(k) => self.write_props(props::rename(&src, &k, key_typed(&text)), window, cx),
            PropEdit::NewKey => {
                let k = key_typed(&text).to_string();
                if k.is_empty() {
                    cx.notify();
                    return;
                }
                if props::get(&src, &k).is_none() {
                    let v = if props::LIST_KEYS.contains(&k.as_str()) {
                        Value::List(vec![])
                    } else {
                        Value::Text(String::new())
                    };
                    self.write_props(props::set(&src, &k, &v), window, cx);
                }
                let list = props::get(&self.props_src(), &k).is_some_and(|p| p.value.kind(&k) == Some(Kind::List));
                let what = if list { PropEdit::Item(k) } else { PropEdit::Value(k) };
                let text = match &what {
                    PropEdit::Value(k) => {
                        props::get(&self.props_src(), k).map(|p| p.value.display()).unwrap_or_default()
                    }
                    _ => String::new(),
                };
                self.start_prop_edit(what, &text, window, cx);
            }
            PropEdit::Item(k) => {
                let mut items = props::get(&src, &k).map(|p| p.value.items()).unwrap_or_default();
                items.extend(text.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from));
                self.write_props(props::set(&src, &k, &Value::List(items)), window, cx);
            }
            PropEdit::Source => {
                let yaml = if props::is_empty(&text) {
                    String::new()
                } else if text.ends_with('\n') {
                    text
                } else {
                    format!("{text}\n")
                };
                self.write_props(yaml, window, cx);
            }
        }
        cx.notify();
    }

    /// Each frame: a field the pointer or keyboard left is done with (gpui's
    /// blur listeners don't reach fields in list rows; `tick_image_ui` does the same).
    pub(crate) fn tick_props_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, f, _)) = &self.props_ui.edit else { return };
        if !f.read(cx).is_focused(window) {
            self.commit_prop_edit(window, cx)
        }
    }

    fn set_prop(&mut self, key: &str, v: Value, window: &mut Window, cx: &mut Context<Self>) {
        let src = self.props_src();
        self.write_props(props::set(&src, key, &v), window, cx);
    }
}
