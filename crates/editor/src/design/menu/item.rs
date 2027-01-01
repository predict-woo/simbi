//! A menu's rows, labels and separators.

use crate::design::base::{element, icon, label, under};
use crate::design::geo;
use crate::design::menu::rows::{DEPTH, LAYOUT, Light, lit_fill};
use crate::design::menu::{Act, LABEL_H, SEP_MY, SEP_W};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// A menu row (`DropdownMenuItem`: px-2 py-1.5, gap-2, `rounded-sm`; lit, `accent` under
/// `accent-foreground`): an optional glyph in the text's colour, the label, then whatever the caller
/// adds, then the trailing mark (a shortcut, a check, a submenu's chevron). Disabled, the whole row
/// at 50%.
#[derive(IntoElement)]
pub(crate) struct MenuItem {
    pub(crate) base: Stateful<Div>,
    icon: Option<SharedString>,
    leading: Option<AnyElement>,
    label: Option<SharedString>,
    extra: Vec<AnyElement>,
    shortcut: Option<SharedString>,
    checked: Option<bool>,
    switch: Option<bool>,
    submenu: bool,
    inset: bool,
    selected: bool,
    open: bool,
    destructive: bool,
    disabled: bool,
    opens: Option<Act>,
}

impl ParentElement for MenuItem {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.extra.extend(elements)
    }
}

impl MenuItem {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        MenuItem {
            base: div().id(id),
            icon: None,
            leading: None,
            label: None,
            extra: vec![],
            shortcut: None,
            checked: None,
            switch: None,
            submenu: false,
            inset: false,
            selected: false,
            open: false,
            destructive: false,
            disabled: false,
            opens: None,
        }
    }

    pub(crate) fn label(mut self, s: impl Into<SharedString>) -> Self {
        self.label = Some(s.into());
        self
    }

    /// A 16pt glyph before the label, in the text's colour.
    pub(crate) fn icon(mut self, name: impl Into<SharedString>) -> Self {
        let n = name.into();
        if !n.is_empty() {
            self.icon = Some(n)
        }
        self
    }

    /// Anything else before the label (an illustration, a swatch).
    pub(crate) fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }

    /// A key hint at the end (`DropdownMenuShortcut`).
    pub(crate) fn shortcut(mut self, s: impl Into<SharedString>) -> Self {
        self.shortcut = Some(s.into());
        self
    }

    /// One of a set of choices: a check at the end when on; when off, its room kept.
    pub(crate) fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }

    /// A setting the row turns on and off: a `Switch` at the end, sliding when it flips. A switch row
    /// keeps its menu open (Radix's CheckboxItem with `onSelect` prevented): its click toggles and
    /// nothing else, so callers must not close the menu from it; Esc and a click outside still do.
    pub(crate) fn switch(mut self, on: bool) -> Self {
        self.switch = Some(on);
        self
    }

    /// Opens a submenu: a chevron at the end.
    pub(crate) fn submenu(mut self, on: bool) -> Self {
        self.submenu = on;
        self
    }

    /// Keeps a glyph's room before the label though there is none (`data-inset`).
    pub(crate) fn inset(mut self) -> Self {
        self.inset = true;
        self
    }

    /// The keyboard's row: lit until the pointer moves onto the rows or leaves them.
    pub(crate) fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }

    /// Its submenu is open (`DropdownMenuSubTrigger`'s `data-open`): lit whatever the pointer does.
    pub(crate) fn open(mut self, on: bool) -> Self {
        self.open = on;
        self
    }

    pub(crate) fn destructive(mut self, on: bool) -> Self {
        self.destructive = on;
        self
    }

    pub(crate) fn disabled(mut self, on: bool) -> Self {
        self.disabled = on;
        self
    }
}

impl RenderOnce for MenuItem {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let g = geo();
        let (danger, off, open) = (self.destructive, self.disabled, self.open);
        // inside a popover the menu decides which one row is lit; elsewhere the pointer and `selected`
        let scoped = DEPTH.with(|d| d.get()) > 0;
        let id = self.base.interactivity().element_id.clone();
        // a keyboard menu's row takes the focus (out of the tab order: the arrows move it); focused, it is the keyboard's row
        let keyed = scoped && LAYOUT.with(|s| s.borrow().as_ref().is_some_and(|r| r.borrow().keys));
        let focus = id
            .clone()
            .filter(|_| keyed && !off)
            .map(|id| window.use_keyed_state((id, "focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone());
        let sel = self.selected || focus.as_ref().is_some_and(|f| f.is_focused(window));
        if let Some(f) = &focus {
            self.base = self.base.track_focus(f);
        }
        let row_keys = (focus, self.opens.take(), self.label.clone());
        let lit = !off
            && (open
                || scoped
                    && id.as_ref().is_some_and(|id| {
                        LAYOUT.with(|s| s.borrow().as_ref().is_some_and(|r| r.borrow().lit.as_ref() == Some(id)))
                    }));
        // `focus:**:text-accent-foreground`: the label, its glyph, the shortcut, the caption
        let fg = if danger {
            crate::design::color::destructive()
        } else if lit {
            crate::design::color::accent_foreground()
        } else {
            crate::design::color::foreground()
        };
        let caption = if lit && !danger { fg } else { crate::design::color::muted_foreground() };
        let fill = if danger { crate::design::color::destructive_soft() } else { crate::design::color::accent() };
        let MenuItem { base, icon: ic, leading, label: lab, extra, shortcut, checked, switch, submenu, inset, .. } =
            self;
        let key = id.clone();
        under(base, |d| {
            d.relative()
                .flex_none()
                .h(px(g.menu_row_h))
                .mx(px(g.menu_pad))
                .px(px(g.menu_row_px))
                .flex()
                .items_center()
                .gap(px(g.menu_gap))
                .rounded(px(g.menu_row_r))
                .text_size(px(g.text))
                .line_height(px(crate::design::text::SM_LINE))
                .text_color(fg)
                .when(off, |d| d.opacity(0.5))
                .when(!off, |d| d.cursor_default())
                .when_some(id.filter(|_| scoped), |d, id| {
                    d.child(lit_fill(Light {
                        id,
                        selected: sel,
                        open,
                        sub: submenu,
                        off,
                        fill,
                        radius: g.menu_row_r,
                        keys: row_keys,
                    }))
                })
                .when(!scoped && !off, |d| d.hover(move |s| s.bg(fill)).when(sel || open, |d| d.bg(fill)))
                .when_some(ic, |d, n| d.child(icon(&n, 16., fg)))
                .when_some(leading, |d, el| d.child(el))
                .when(inset, |d| d.child(div().flex_none().w(px(16.))))
                .when_some(lab, |d, s| {
                    d.child(
                        div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label(s)),
                    )
                })
                .children(extra)
                .when_some(shortcut, |d, s| d.child(shortcut_text(s, caption)))
                .when_some(checked, |d, on| {
                    d.child(
                        div()
                            .flex_none()
                            .w(px(16.))
                            .flex()
                            .justify_center()
                            .when(on, |d| d.child(icon("check", 16., fg))),
                    )
                })
                .when(submenu, |d| d.child(icon("chevron-right", 16., fg)))
                .when_some(switch, |d, on| {
                    d.child(crate::design::Switch::new(key.unwrap_or_else(|| "menu-switch".into()), on))
                })
                // `data-disabled:pointer-events-none`: a sheet over it takes the pointer, so its click never fires;
                // the wheel goes through to the menu, which scrolls under it as under any row
                .when(off, |d| d.child(div().absolute().inset_0().block_mouse_except_scroll()))
        })
    }
}

/// `DropdownMenuShortcut`: text-xs, `tracking-widest` (0.1em after each glyph; GPUI has no letter
/// spacing, so the glyphs sit apart by it).
fn shortcut_text(s: SharedString, c: Hsla) -> Div {
    let xs = geo().text_xs;
    div()
        .flex_none()
        .ml_auto()
        .flex()
        .gap(px(xs * 0.1))
        .pr(px(xs * 0.1))
        .text_size(px(xs))
        .line_height(px(crate::design::text::XS_LINE))
        .text_color(c)
        .children(s.chars().map(|ch| div().child(SharedString::from(ch.to_string()))))
}

/// A small heading over a group of rows (`DropdownMenuLabel`: px-2 py-1.5, text-xs, `muted-foreground`;
/// font-medium wants a 500 weight, see DESIGN_SYSTEM.md).
#[derive(IntoElement)]
pub(crate) struct MenuLabel {
    base: Stateful<Div>,
    text: SharedString,
    inset: bool,
}

element!(MenuLabel);

impl MenuLabel {
    pub(crate) fn new(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        MenuLabel { base: div().id(ElementId::Name(text.clone())), text, inset: false }
    }
}

impl RenderOnce for MenuLabel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let t = self.text;
        let inset = self.inset;
        under(self.base, |d| {
            d.flex_none()
                .h(px(LABEL_H))
                .px(px(g.menu_pad + g.menu_row_px))
                .when(inset, |d| d.pl(px(g.menu_pad + 32.)))
                .flex()
                .items_center()
                .text_size(px(g.text_xs))
                .text_color(crate::design::color::muted_foreground())
                .whitespace_nowrap()
                .child(label(t))
        })
    }
}

/// A rule between groups of rows (`DropdownMenuSeparator`'s `border`, my-1): a 0.5pt hairline held in to the rows' content (their icon's and label's edge)
/// rather than shadcn's 1px edge to edge.
#[derive(IntoElement, Default)]
pub(crate) struct MenuSeparator;

impl MenuSeparator {
    pub fn new() -> Self {
        MenuSeparator
    }
}

impl RenderOnce for MenuSeparator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().flex_none().h(px(SEP_W)).my(px(SEP_MY)).mx(px(geo().rule_inset)).bg(crate::design::color::border())
    }
}
