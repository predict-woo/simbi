//! The formatting bar over a selection.

use fdl_core::model::BlockKind;
use gpui_kit::{
    assets::IconName,
    component::{
        Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        separator::Separator,
    },
    prelude::*,
    *,
};

use super::Editor;
use crate::actions::{EditLink, ToggleFormat, TurnInto};

const FORMATS: [(ToggleFormat, IconName, &str); 4] = [
    (ToggleFormat::Bold, IconName::Bold, "Bold"),
    (ToggleFormat::Italic, IconName::Italic, "Italic"),
    (ToggleFormat::Strikethrough, IconName::Strikethrough, "Strikethrough"),
    (ToggleFormat::Code, IconName::Code, "Code"),
];

const KINDS: [(TurnInto, IconName, &str); 5] = [
    (TurnInto::Heading(1), IconName::Heading1, "Heading 1"),
    (TurnInto::Heading(2), IconName::Heading2, "Heading 2"),
    (TurnInto::BulletList, IconName::List, "Bullet list"),
    (TurnInto::TaskList, IconName::ListTodo, "Task list"),
    (TurnInto::Quote, IconName::TextQuote, "Quote"),
];

impl Editor {
    /// The bar is for text that has been selected, not while it is being.
    pub(super) fn shows_format_bar(&self, window: &Window) -> bool {
        let selects_text = !self.core.sel.is_collapsed() && self.core.cell_sel.is_none();
        let in_code = matches!(self.core.kind_of(self.core.sel.anchor.block), Some(BlockKind::Code { .. }));
        self.focus.is_focused(window) && self.drag.is_none() && self.composing.is_none() && selects_text && !in_code
    }

    pub(super) fn render_format_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let kind = self.core.kind_of(self.core.ordered().0.block);
        let button = |icon: IconName, label: &'static str| Button::new(label).ghost().small().icon(icon).tooltip(label);
        let formats = FORMATS.map(|(format, icon, label)| {
            button(icon, label)
                .selected(self.selection_has(format))
                .on_click(cx.listener(move |this, _, window, cx| this.on_toggle_format(&format, window, cx)))
        });
        let kinds = KINDS.map(|(into, icon, label)| {
            button(icon, label)
                .selected(kind.is_some_and(|kind| same_kind(kind, &into.kind())))
                .on_click(cx.listener(move |this, _, window, cx| this.on_turn_into(&into, window, cx)))
        });
        let link = button(IconName::Link, "Link")
            .on_click(cx.listener(|this, _, window, cx| this.on_edit_link(&EditLink, window, cx)));
        h_flex()
            .id("format-bar")
            // Using the bar must not take the focus and the selection with it.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .gap_0p5()
            .children(formats)
            .child(link)
            .child(Separator::vertical().h_4().mx_1())
            .children(kinds)
            .into_any_element()
    }

    /// Whether all of the selected text has a format.
    fn selection_has(&self, format: ToggleFormat) -> bool {
        let mark = format.mark();
        let units = self.units();
        let mut any = false;
        for unit in &units {
            let Some(range) = self.core.range_in(unit.id, &units).filter(|range| !range.is_empty()) else { continue };
            let Some(text) = self.core.text_of(unit.id) else { continue };
            any = true;
            if !text.all_marks(range, mark.is_on) {
                return false;
            }
        }
        any
    }
}

fn same_kind(a: &BlockKind, b: &BlockKind) -> bool {
    match (a, b) {
        (BlockKind::Heading { level: a, .. }, BlockKind::Heading { level: b, .. }) => a == b,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}
