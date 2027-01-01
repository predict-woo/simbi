//! Buttons (shadcn's `Button`): five variants in four sizes, a label and / or a glyph.
//!
//! ```ignore
//! Button::primary("ok").label("OK").on_click(…)
//! Button::ghost("undo").icon("undo").sized(ButtonSize::Tool).tip("Undo", None)
//! ```

use super::base::{element, icon, label, under};
use super::{Pointer, color, geo, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ButtonVariant {
    /// `primary` under `primary-foreground`; `primary/80` under the pointer.
    Primary,
    /// A `border` hairline with shadow-xs on the page (`input` on `input/30` in the dark); `muted`
    /// under the pointer.
    Outline,
    /// Text only: `muted` under the pointer (`muted/50` in the dark) and when on (`selected`, as
    /// shadcn's `Toggle` and an `aria-expanded` trigger). On a raised surface in the dark, where
    /// `muted` is the surface, a step up: `accent_hover` under the pointer, `accent` when on.
    Ghost,
    /// `destructive` text on `destructive/10`.
    Destructive,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ButtonSize {
    /// h-9: dialogs and forms.
    Default,
    /// h-8: panels.
    Sm,
    /// 28: toolbars, a panel's tools (ours: shadcn has 24 and 32, see DESIGN_SYSTEM.md).
    Tool,
    /// h-6 (`xs` / `icon-xs`): the small ✕ and arrows inside a field or a bar; text-xs, 12pt glyphs.
    Xs,
}

impl ButtonSize {
    pub(crate) fn h(self) -> f32 {
        let g = geo();
        match self {
            ButtonSize::Default => g.button_h,
            ButtonSize::Sm => g.button_sm_h,
            ButtonSize::Tool => g.tool_h,
            ButtonSize::Xs => 24.,
        }
    }
    /// `[&_svg]:size-4`, `size-3` at xs beside a label. An icon-only xs button keeps the 16pt glyph
    fn icon(self, square: bool) -> f32 {
        match self {
            ButtonSize::Xs if !square => 12.,
            _ => 16.,
        }
    }
    /// px-2.5, px-2 at xs.
    fn px(self) -> f32 {
        match self {
            ButtonSize::Default | ButtonSize::Sm => geo().button_px,
            ButtonSize::Tool | ButtonSize::Xs => 8.,
        }
    }
    /// The side a glyph is on (`has-data-[icon=inline-start]`): pl-2, pl-1.5 at sm and xs.
    fn px_icon(self) -> f32 {
        match self {
            ButtonSize::Default => 8.,
            _ => 6.,
        }
    }
    /// gap-1.5, gap-1 at sm and xs.
    fn gap(self) -> f32 {
        match self {
            ButtonSize::Default => 6.,
            _ => 4.,
        }
    }
}

type Click = std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct Button {
    base: Stateful<Div>,
    variant: ButtonVariant,
    size: ButtonSize,
    icon: Option<SharedString>,
    icon_end: Option<SharedString>,
    label: Option<SharedString>,
    selected: bool,
    has_popup: bool,
    disabled: bool,
    click: Option<Click>,
    still: bool,
    optical: bool,
}
element!(Button, parent);

impl Button {
    pub(crate) fn new(id: impl Into<ElementId>, variant: ButtonVariant) -> Self {
        Button {
            base: div().id(id),
            variant,
            size: ButtonSize::Default,
            icon: None,
            icon_end: None,
            label: None,
            selected: false,
            has_popup: false,
            disabled: false,
            click: None,
            still: false,
            optical: false,
        }
    }
    pub(crate) fn primary(id: impl Into<ElementId>) -> Self {
        Self::new(id, ButtonVariant::Primary)
    }
    pub(crate) fn outline(id: impl Into<ElementId>) -> Self {
        Self::new(id, ButtonVariant::Outline)
    }
    /// A quiet button; its size is a toolbar's (28) unless asked otherwise.
    pub(crate) fn ghost(id: impl Into<ElementId>) -> Self {
        Self::new(id, ButtonVariant::Ghost).sized(ButtonSize::Tool)
    }

    pub(crate) fn sized(mut self, s: ButtonSize) -> Self {
        self.size = s;
        self
    }
    pub(crate) fn label(mut self, s: impl Into<SharedString>) -> Self {
        self.label = Some(s.into());
        self
    }
    /// A glyph before the label; alone, the button is square.
    pub(crate) fn icon(mut self, name: impl Into<SharedString>) -> Self {
        let n = name.into();
        if !n.is_empty() {
            self.icon = Some(n)
        }
        self
    }
    /// A glyph after the label (a chevron); with `icon` and no label, a menu's trigger (not square).
    pub(crate) fn icon_end(mut self, name: impl Into<SharedString>) -> Self {
        self.icon_end = Some(name.into());
        self
    }
    /// Pressed or in use (a toolbar tool with a filter on, a menu's trigger while it is open:
    /// `aria-expanded` / `aria-pressed`): `muted` (one step up on a raised surface in the dark).
    pub(crate) fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }
    /// Opens a menu or a popover (`aria-haspopup`): it never sinks when pressed (shadcn's
    /// `active:not-aria-[haspopup]:translate-y-px`), so what hangs from it opens where it rests.
    pub(crate) fn has_popup(mut self) -> Self {
        self.has_popup = true;
        self
    }
    /// Keeps its face under the pointer: the editor's block handle, white beside the white card
    /// it lifts.
    pub(crate) fn still(mut self) -> Self {
        self.still = true;
        self
    }
    /// Not available: the whole button at 50% (`disabled:opacity-50`), no pointer; its click and
    /// tooltip don't fire (`disabled:pointer-events-none`).
    pub(crate) fn disabled(mut self, on: bool) -> Self {
        self.disabled = on;
        self
    }
    /// Its click. ↩ runs it as the key goes down and space as it comes up, as a `<button>` does
    /// (Base UI's `useButton`; GPUI's own keyboard click waits for either key's release).
    pub(crate) fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(std::rc::Rc::new(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (g, dark, v, sz) = (geo(), crate::theme::dark(), self.variant, self.size);
        // the press nudge moves a relative box; one the caller placed absolutely keeps still
        let placed = self.base.style().position == Some(Position::Absolute) || self.base.style().inset.top.is_some();
        let square = self.label.is_none() && self.icon_end.is_none();
        // the glyph takes the text's colour (`[&_svg]` inherits `currentColor`)
        let fg = match v {
            ButtonVariant::Primary => color::primary_foreground(),
            ButtonVariant::Destructive => color::destructive(),
            _ => color::foreground(),
        };
        // `rounded-md`; `rounded-[min(var(--radius-md),8px)]` at xs and `…10px` at sm: 8 either way at R = 10
        let r = g.button_r.min(if sz == ButtonSize::Xs { 8. } else { 10. });
        let (icon_l, icon_r, label_s, disabled, selected, has_popup) =
            (self.icon, self.icon_end, self.label, self.disabled, self.selected, self.has_popup);
        let (still, optical) = (self.still, self.optical);
        // `focus-visible:border-ring ring-ring/50`; destructive `border-destructive/40 ring-destructive/20` (`/40` in the
        // dark); `aria-invalid` `border-destructive` (`/50`) with a `destructive/20` (`/40`) ring
        let bad = super::alpha(color::destructive(), if dark { 0.4 } else { 0.2 });
        let tint = if v == ButtonVariant::Destructive {
            super::focus::Tint { ring: bad, edge: super::alpha(color::destructive(), 0.4) }
        } else {
            super::focus::Tint::default()
        };
        if let (Some(f), false) = (self.click.take(), disabled) {
            let g = f.clone();
            // ↩ answered on its way down, so its release doesn't click again
            self.base = self
                .base
                .on_click(move |ev, window, cx| {
                    if !super::focus::by_enter(ev) {
                        g(ev, window, cx)
                    }
                })
                .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key != "enter" || ev.keystroke.modifiers.modified() || ev.is_held {
                        return;
                    }
                    f(
                        &ClickEvent::Keyboard(KeyboardClickEvent {
                            button: KeyboardButton::Enter,
                            bounds: Bounds::default(),
                        }),
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                });
        }
        // a ghost's fills: `muted` (`muted/50` under the pointer in the dark); on a raised surface in the dark, a step up
        let (ghost_hover, ghost_on) = super::toolbar::ghost_fills(false);
        let id = self.base.interactivity().element_id.clone();
        let out =
            under(self.base, |d| {
                // every variant has a clear 1px border (`.cn-button`), which the focus ring and `aria-invalid` colour
                let d =
                    d.flex_none()
                        .h(px(sz.h()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(sz.gap()))
                        .rounded(px(r))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .text_size(px(if sz == ButtonSize::Xs { g.text_xs } else { g.text }))
                        .text_color(fg)
                        .whitespace_nowrap()
                        .when(square, |d| d.w(px(sz.h())))
                        .when(!square, |d| {
                            d.pl(px(if icon_l.is_some() { sz.px_icon() } else { sz.px() }))
                                .pr(px(if icon_r.is_some() { sz.px_icon() } else { sz.px() }))
                        })
                        .when(!disabled, |d| d.cursor_control())
                        .when(disabled, |d| d.opacity(0.5));
                let d = match v {
                    ButtonVariant::Primary => {
                        d.bg(color::primary()).when(!disabled, |d| d.hover(|s| s.bg(color::primary_hover())))
                    }
                    ButtonVariant::Outline => d
                        .border_color(if dark { color::input() } else { color::border() })
                        .bg(if selected {
                            color::muted()
                        } else if dark {
                            color::field()
                        } else {
                            color::background()
                        })
                        .shadow(shadow::xs())
                        .when(!disabled && !still, |d| {
                            d.hover(|s| s.bg(if dark { color::field_hover() } else { color::muted() }))
                        }),
                    ButtonVariant::Ghost => d
                        .when(selected, |d| d.bg(ghost_on))
                        .when(!disabled, |d| d.hover(move |s| s.bg(if selected { ghost_on } else { ghost_hover }))),
                    ButtonVariant::Destructive => d
                        .bg(color::destructive_soft())
                        .when(!disabled, |d| d.hover(|s| s.bg(color::destructive_hover()))),
                };
                // `active:not-aria-[haspopup]:translate-y-px` (shadcn style-vega's .cn-button): a menu's trigger never sinks,
                // open or not; `selected` only paints
                let d = d.when(!disabled && !has_popup && !placed, |d| d.relative().active(|s| s.top(px(1.))));
                // in the tab order with its ring; a disabled button leaves it (as `disabled` does in a browser)
                let d = if disabled { d } else { super::focus::control_tinted(d, r, true, tint, window, cx) };
                d.when_some(icon_l, |d, n| d.child(icon(&n, sz.icon(square), fg)))
                    .when_some(label_s, |d, s| d.child(if optical { label(s).optical() } else { label(s) }))
                    .when_some(icon_r, |d, n| d.child(icon(&n, sz.icon(square), fg)))
                    // `disabled:pointer-events-none`: a sheet over it takes the pointer, so its click, its
                    // tooltip and its hover never fire
                    .when(disabled, |d| d.when(!placed, |d| d.relative()).child(div().absolute().inset_0().occlude()))
            });
        // one that shows on hover only (a row's 「…」 and "+", faded by the caller) shows while it has the keys
        match id {
            Some(id) if !disabled && super::focus::showing(&id, window, cx) => out.opacity(1.),
            _ => out,
        }
    }
}
