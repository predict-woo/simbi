//! Toolbars. shadcn has no `Toolbar`; ours is its parts put together: a popover's face holding
//! `Toggle`s (on / off: bold, italic …), ghost `Button`s (actions; a menu's trigger, `aria-expanded`
//! while it is open) and `ButtonGroupSeparator`s, with `ButtonGroup` joining a split button.
//!
//! ```ignore
//! Toolbar::new("tb")
//!     .child(Button::ghost("turn").sized(ButtonSize::Sm).icon("type").icon_end("chevron-down").selected(open))
//!     .child(ButtonGroupSeparator::new())
//!     .child(Toggle::tool("b").icon("bold").pressed(bold))
//!     .overlay(dropdown)
//! ```
//!
//! Nothing in a toolbar casts a shadow or turns into a pill: pressed, open and picked are the
//! `muted` fill (one step up on a raised surface in the dark), at the buttons' radius.

use super::base::{element, icon, label, under};
use super::{Pointer, color, geo};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// The toolbar's padding (the popover's `p-1`) and the room between its items (`ToggleGroup
/// spacing={1}`, shadcn's text-formatting example).
pub(crate) const TOOLBAR_PAD: f32 = 4.;
pub(crate) const TOOLBAR_GAP: f32 = 4.;
/// Its items are `sm` (h-8), so the bar is 40 tall.
pub(crate) const TOOLBAR_H: f32 = 32. + 2. * TOOLBAR_PAD;
/// Widths of what goes in a toolbar, for callers that place a dropdown under an item.
pub(crate) mod w {
    /// An icon-only `Toggle` at sm: px-2.5 either side of a 16pt glyph.
    pub(crate) const TOGGLE: f32 = 10. + 16. + 10.;
    /// A ghost `icon-sm` button.
    pub(crate) const BUTTON: f32 = 32.;
    /// A ghost sm button with a glyph and a chevron: pl-1.5 + 16 + gap-1 + 16 + pr-1.5.
    pub(crate) const DROPDOWN: f32 = 6. + 16. + 4. + 16. + 6.;
    pub(crate) const SEPARATOR: f32 = 1.;
}

/// Where each item starts (from the toolbar's left edge) and the toolbar's width, for items of
/// these widths.
pub(crate) fn toolbar_layout(widths: &[f32]) -> (Vec<f32>, f32) {
    let mut x = TOOLBAR_PAD;
    let mut at = Vec::with_capacity(widths.len());
    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            x += TOOLBAR_GAP
        }
        at.push(x);
        x += w;
    }
    (at, x + TOOLBAR_PAD)
}

/// A ghost's fills: (under the pointer, on). `muted` both (shadcn's Toggle; a ghost button is
/// `muted/50` under the pointer in the dark); on a raised surface in the dark, where `muted` is the
/// surface, a step up (DESIGN_SYSTEM.md, deviation C).
pub(crate) fn ghost_fills(toggle: bool) -> (Hsla, Hsla) {
    let dark = crate::theme::dark();
    if dark && super::base::raised() {
        (color::accent_hover(), color::accent())
    } else {
        (if dark && !toggle { color::muted_half() } else { color::muted() }, color::muted())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ToggleSize {
    /// h-9.
    Default,
    /// h-8: toolbars.
    Sm,
}

/// shadcn's `Toggle`: a two-state button. No fill until the pointer is over it or it is pressed
/// (`aria-pressed:bg-muted`). In the
/// tab order with its ring (`focus::control`); ↩ and space press it.
#[derive(IntoElement)]
pub(crate) struct Toggle {
    base: Stateful<Div>,
    size: ToggleSize,
    pressed: bool,
    disabled: bool,
    icon: Option<SharedString>,
    label: Option<SharedString>,
}
element!(Toggle, parent);

impl Toggle {
    /// shadcn's `Toggle`: `size="default"` (h-9).
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Toggle {
            base: div().id(id),
            size: ToggleSize::Default,
            pressed: false,
            disabled: false,
            icon: None,
            label: None,
        }
    }
    /// A toolbar's toggle: `size="sm"` (h-8), as the toolbars' buttons.
    pub(crate) fn tool(id: impl Into<ElementId>) -> Self {
        Self::new(id).sized(ToggleSize::Sm)
    }
    pub(crate) fn sized(mut self, s: ToggleSize) -> Self {
        self.size = s;
        self
    }
    pub(crate) fn pressed(mut self, on: bool) -> Self {
        self.pressed = on;
        self
    }
    pub(crate) fn disabled(mut self, on: bool) -> Self {
        self.disabled = on;
        self
    }
    pub(crate) fn icon(mut self, name: impl Into<SharedString>) -> Self {
        self.icon = Some(name.into());
        self
    }
    pub(crate) fn label(mut self, s: impl Into<SharedString>) -> Self {
        self.label = Some(s.into());
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let g = geo();
        let h = match self.size {
            ToggleSize::Default => 36.,
            ToggleSize::Sm => 32.,
        };
        let (hover, on) = ghost_fills(true);
        let (pressed, disabled, ic, lab) = (self.pressed, self.disabled, self.icon, self.label);
        // px-2.5; the glyph's side pl-2 (pl-1.5 at sm) beside a label
        let px_ = 10.;
        let pl = if ic.is_some() && lab.is_some() { if self.size == ToggleSize::Sm { 6. } else { 8. } } else { px_ };
        let fg = color::foreground();
        under(self.base, |d| {
            let d = d
                .flex_none()
                .h(px(h))
                .min_w(px(h))
                .pl(px(pl))
                .pr(px(px_))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .rounded(px(g.button_r))
                .text_size(px(g.text))
                .text_color(fg)
                .whitespace_nowrap()
                .when(pressed, |d| d.bg(on))
                .when(!disabled, |d| d.cursor_control().hover(move |s| s.bg(if pressed { on } else { hover })))
                .when(disabled, |d| d.opacity(0.5))
                .when_some(ic, |d, n| d.child(icon(&n, 16., fg)))
                .when_some(lab, |d, s| d.child(label(s)));
            // in the tab order with its ring; disabled, out of it (as Button)
            if disabled { d } else { super::focus::control(d, g.button_r, false, window, cx) }
        })
    }
}

/// shadcn's `ButtonGroupSeparator`: a 1px `input` rule as tall as the row, 1 short at each end.
#[derive(IntoElement)]
pub(crate) struct ButtonGroupSeparator {
    base: Div,
}
impl Styled for ButtonGroupSeparator {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}
impl ButtonGroupSeparator {
    pub fn new() -> Self {
        ButtonGroupSeparator { base: div() }
    }
}
impl RenderOnce for ButtonGroupSeparator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let mut d = d.flex_none().w(px(w::SEPARATOR)).self_stretch().my(px(1.)).bg(color::input());
        d.style().refine(&caller);
        d
    }
}

/// A floating toolbar: the popover's face and edge (`shadow::popover()`), p-1, its items 4 apart
/// in one row. `overlay` hangs dropdowns off it (absolutely placed, from its top-left corner).
#[derive(IntoElement)]
pub(crate) struct Toolbar {
    pop: super::Popover,
    items: Vec<AnyElement>,
    over: Vec<AnyElement>,
}

impl Toolbar {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Toolbar { pop: super::Popover::new(id).still(), items: vec![], over: vec![] }
    }
    pub(crate) fn overlays(mut self, e: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.over.extend(e.into_iter().map(|e| e.into_any_element()));
        self
    }
}
impl ParentElement for Toolbar {
    fn extend(&mut self, e: impl IntoIterator<Item = AnyElement>) {
        self.items.extend(e)
    }
}
impl Styled for Toolbar {
    fn style(&mut self) -> &mut StyleRefinement {
        self.pop.style()
    }
}
impl InteractiveElement for Toolbar {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.pop.interactivity()
    }
}
impl StatefulInteractiveElement for Toolbar {}

impl RenderOnce for Toolbar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let row = px(TOOLBAR_H - 2. * TOOLBAR_PAD);
        self.pop
            .relative()
            .p(px(TOOLBAR_PAD))
            .child(div().h(row).flex().items_center().gap(px(TOOLBAR_GAP)).children(self.items))
            .children(self.over)
    }
}

/// The editor's block handle: one outline `xs` button holding the block's type glyph (`glyph`, its
/// tint is content) and the ⋮⋮ grip in `muted-foreground`, with no rule between them (it is one
/// control, not a `ButtonGroup`); with no glyph, the empty line's + alone. `open` while its menu is: `aria-expanded`, `muted`. 26 tall and
/// `w` (42 / 28) wide rather than icon-xs's 24 square: the editor places the handle by those sizes.
/// It keeps its face under the pointer (`Button::still`): white,
/// as the card a drag lifts beside it. `HANDLE_NARROW_W` wide (a column after the first, whose gap has no
/// room for 42) it drops the glyph and keeps the grip, as Feishu's `.narrow-margin` handle.
pub(crate) fn block_handle(key: u64, glyph: Option<Svg>, w: f32, open: bool) -> Stateful<Div> {
    let add = glyph.is_none();
    let seg = |k: u64, w: f32| {
        super::Button::outline(("handle-seg", key * 2 + k))
            .px(px(0.))
            .gap(px(0.))
            .sized(super::ButtonSize::Xs)
            .selected(open)
            .w(px(w))
            .h(px(HANDLE_H))
            // still when pressed (it is dragged from): a set top inset turns the press nudge off
            .top(px(0.))
            .cursor(if add { super::CONTROL_CURSOR } else { CursorStyle::OpenHand })
            .still()
    };
    let d = div().id(("handle", key)).occlude().flex();
    // Narrow (`w` < 24, Feishu's `.narrow-margin`): no type glyph, the grip alone.
    if w < HANDLE_GLYPH_W && glyph.is_some() {
        return d.child(seg(0, w).child(icon("grip-vertical", 12., color::muted_foreground())));
    }
    match glyph {
        None => d.child(seg(0, w).child(icon("plus", 12., color::foreground()))),
        Some(g) => d.child(
            seg(0, w)
                .child(div().flex_none().w(px(HANDLE_GLYPH_W)).h_full().flex().items_center().justify_center().child(g))
                .child(div().flex_1().h_full().flex().items_center().justify_center().child(icon(
                    "grip-vertical",
                    12.,
                    color::muted_foreground(),
                ))),
        ),
    }
}
/// The handle's height and its type glyph's half (the grip's half is the rest of its 42).
pub(crate) const HANDLE_H: f32 = 26.;
const HANDLE_GLYPH_W: f32 = 24.;
