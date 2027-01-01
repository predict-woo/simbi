//! quiet.md's design system: shadcn/ui (MIT),
//! **Nova's colours** — the Neutral theme, fields on a hairline, `accent` under the pointer, `muted`
//! for what is selected — on **Vega's geometry**: 36pt controls at `rounded-md`, `rounded-md` menus
//! over `rounded-sm` rows of 32, popovers padded 16, a 40pt table head over 8pt cell padding; all
//! corners hang off one base radius, `R` (12: controls 10, rows 8, cards 16). Popovers and cards take **affectUI's edge** (MIT, github.com/flohoeller/affectui;
//! `shadow::popover`, `shadow::frame`): one 0.5pt ring and a soft drop, not shadcn's 1px ring over a
//! shadow.
//!
//! Tokens live here, the components built from them in the submodules. Every token reads
//! `theme::dark()` when called. shadcn's colours are OKLCH; the hex here is their sRGB.

pub(crate) mod badge;
mod base;
pub(crate) mod button;
pub(crate) mod calendar;
pub(crate) mod control;
pub(crate) mod field;
pub(crate) mod focus;
pub(crate) mod kit;
pub(crate) mod layer;
pub(crate) mod menu;
pub(crate) mod motion;
pub(crate) mod scroll;
pub(crate) mod separator;
#[cfg(test)]
mod tests;
pub(crate) mod toast;
pub(crate) mod toolbar;
pub(crate) mod tooltip;
pub(crate) mod ui_text;

// The library's surface, whether or not every piece has a caller yet.
pub(crate) use crate::design::menu::grace::{sub_move, submenu_area};
pub(crate) use crate::design::menu::item::{MenuItem, MenuLabel, MenuSeparator};
pub(crate) use crate::design::menu::place::{beside, beside_in, hang};
pub(crate) use badge::{Badge, Kbd};
pub(crate) use base::icon;
pub(crate) use button::{Button, ButtonSize, ButtonVariant};
pub(crate) use calendar::Calendar;
pub(crate) use control::{Checkbox, Switch};
pub(crate) use field::{Field, FieldSize, Label, Textarea};
pub(crate) use menu::Popover;
pub(crate) use scroll::ScrollBar;
pub(crate) use separator::Separator;
pub(crate) use toast::{Toast, ToastTone};
pub(crate) use toolbar::{ButtonGroupSeparator, Toggle, Toolbar};
pub(crate) use tooltip::{TipExt, TipSide};
pub(crate) use ui_text::{ui_runs, ui_text};

/// The pointer over a control: a button, a select's trigger, a switch, a checkbox, a swatch takes the
/// pointing hand. Rows in a menu or a list keep the arrow (Radix's items are
/// `cursor-default`), as does anything disabled; text takes the I-beam, what drags `OpenHand`.
pub(crate) const CONTROL_CURSOR: gpui::CursorStyle = gpui::CursorStyle::PointingHand;
/// `cursor_control()` on anything styled: the pointer of a control (`CONTROL_CURSOR`).
pub(crate) trait Pointer: gpui::Styled + Sized {
    fn cursor_control(self) -> Self {
        self.cursor(CONTROL_CURSOR)
    }
}
impl<T: gpui::Styled> Pointer for T {}

use crate::theme::{dark, rgbaf};
use gpui::{BoxShadow, Hsla, point, px, rgb};

pub(crate) use crate::theme::neutral;

pub(crate) fn hex(v: u32) -> Hsla {
    rgb(v).into()
}
/// `light` in the light look, `dark` in the dark one.
fn pick(light: u32, dark_v: u32) -> Hsla {
    hex(if dark() { dark_v } else { light })
}
/// `c / a` in Tailwind: the colour at an opacity.
pub(crate) fn alpha(mut h: Hsla, a: f32) -> Hsla {
    h.a *= a;
    h
}

/// Semantic colours: shadcn's theme variables (Neutral).
///
/// One change for shadcn's dark look: its page is 0.145 and its popovers 0.205, but Quiet's dark
/// page is lighter (#1c1c1c), so popovers and cards go one step up (0.269) and `accent`, drawn on
/// them, with them (0.371, shadcn's own dark accent on its site).
pub(crate) mod color {
    use super::{alpha, hex, neutral::*, pick};
    use crate::theme::dark;
    use gpui::Hsla;

    /// Body text, labels, header names.
    pub(crate) fn foreground() -> Hsla {
        pick(N950, N50)
    }
    /// The page under everything: the note's own ground.
    pub(crate) fn background() -> Hsla {
        crate::theme::Theme::bg_body()
    }
    pub(crate) fn popover() -> Hsla {
        pick(N0, N800)
    }
    pub(crate) fn primary() -> Hsla {
        pick(N900, N200)
    }
    pub(crate) fn primary_foreground() -> Hsla {
        pick(N50, N900)
    }
    pub(crate) fn secondary() -> Hsla {
        pick(N100, N800)
    }
    pub(crate) fn secondary_foreground() -> Hsla {
        pick(N900, N50)
    }
    /// What is selected.
    pub(crate) fn muted() -> Hsla {
        pick(N100, N800)
    }
    /// Captions, icons, row numbers.
    pub(crate) fn muted_foreground() -> Hsla {
        pick(N500, N400)
    }
    /// Placeholders: shadcn's `muted-foreground`.
    pub(crate) fn placeholder() -> Hsla {
        muted_foreground()
    }
    /// Under the pointer; a ghost button that is on.
    pub(crate) fn accent() -> Hsla {
        pick(N100, N700)
    }
    /// A ghost button under the pointer on a raised surface in the dark (white 6%, ours: there
    /// shadcn's `muted/50` would be the surface itself, and `accent`, #404040, is its "on"); `accent`
    /// in the light.
    pub(crate) fn accent_hover() -> Hsla {
        if dark() { alpha(hex(N0), 0.06) } else { accent() }
    }
    pub(crate) fn accent_foreground() -> Hsla {
        pick(N900, N50)
    }
    /// oklch(0.577 0.245 27.325) / oklch(0.704 0.191 22.216).
    pub(crate) fn destructive() -> Hsla {
        pick(0xe7000b, 0xff6467)
    }
    /// A destructive row or button: `destructive/10`, `/20` in the dark.
    pub(crate) fn destructive_soft() -> Hsla {
        alpha(destructive(), if dark() { 0.2 } else { 0.1 })
    }
    /// A destructive button under the pointer: `destructive/20`, `/30` in the dark.
    pub(crate) fn destructive_hover() -> Hsla {
        alpha(destructive(), if dark() { 0.3 } else { 0.2 })
    }
    pub(crate) fn border() -> Hsla {
        if dark() { alpha(hex(N0), 0.10) } else { hex(N200) }
    }
    pub(crate) fn input() -> Hsla {
        if dark() { alpha(hex(N0), 0.15) } else { hex(N200) }
    }
    /// The keyboard's and the selection's mark.
    pub(crate) fn ring() -> Hsla {
        pick(N400, N500)
    }

    /// A field's fill: `input/30` in the dark; in the light shadcn's is transparent over a white
    /// ground, drawn here as that white (GPUI paints a shadow under the box as well as round it,
    /// so a transparent field with shadow-xs would show it through).
    pub(crate) fn field() -> Hsla {
        if dark() { alpha(input(), 0.30) } else { hex(N0) }
    }
    /// A field under the pointer: `input/50` in the dark, nothing otherwise.
    pub(crate) fn field_hover() -> Hsla {
        if dark() { alpha(input(), 0.50) } else { field() }
    }
    /// `muted/50`: a table row under the pointer.
    pub(crate) fn muted_half() -> Hsla {
        alpha(muted(), 0.5)
    }
    /// `primary/80`: the primary button under the pointer.
    pub(crate) fn primary_hover() -> Hsla {
        alpha(primary(), 0.8)
    }
    /// `ring/50`: the focus halo round a field with the keyboard in it.
    pub(crate) fn focus_ring() -> Hsla {
        alpha(ring(), 0.5)
    }
    /// An off switch's track: `input`, `input/80` in the dark.
    pub(crate) fn switch_off() -> Hsla {
        if dark() { alpha(input(), 0.8) } else { input() }
    }
}

/// The option colours of Select / Multi-select (shadcn has none; ours), the twenty slots files store by number:
/// - 0–9, the design system's chips: Tailwind's 200 fill under its 800 text; in the dark its 950 at
///   60% under the 400 / 500.
/// - 10–19, Feishu Base's deeper row: its own fills and texts in the light; in the dark, as
///   Notion and Feishu do, a low, muted fill (Tailwind's 800 at 55%) under the 200 of the same hue. The
///   page's mirror (`theme::adapt`) keeps a vivid colour's lightness, which would leave a mid purple
///   under a mid purple.
///
/// Every slot reads at least 4.5:1 (WCAG AA) in both looks, on the page and on a menu
/// (`chips_read_in_both_looks`).
pub(crate) mod chip {
    use super::{alpha, dark, hex};
    use gpui::Hsla;

    /// (light fill, light text, dark fill, dark fill opacity, dark text)
    pub(crate) struct Chip(pub u32, pub u32, pub u32, pub f32, pub u32);
    pub(crate) const BLUE: Chip = Chip(0xbedbff, 0x193cb8, 0x162456, 0.6, 0x8ec5ff);
    pub(crate) const LIME: Chip = Chip(0xd8f999, 0x3c6300, 0x192e03, 0.6, 0x7ccf00);
    pub(crate) const YELLOW: Chip = Chip(0xfff085, 0x894b00, 0x432004, 0.6, 0xf0b100);
    pub(crate) const ORANGE: Chip = Chip(0xffd6a7, 0x9f2d00, 0x441306, 0.6, 0xff6900);
    // rose-400 in the dark, not the 500 (#ff2056 read 4.4:1 on its fill), the same hue
    pub(crate) const ROSE: Chip = Chip(0xffccd3, 0xa50036, 0x4d0218, 0.6, 0xff637e);
    pub(crate) const PINK: Chip = Chip(0xfccee8, 0xa3004c, 0x510424, 0.6, 0xfb64b6);
    pub(crate) const PURPLE: Chip = Chip(0xe9d4ff, 0x6e11b0, 0x3c0366, 0.6, 0xc27aff);
    pub(crate) const CYAN: Chip = Chip(0xa2f4fd, 0x005f78, 0x053345, 0.6, 0x00d3f2);
    pub(crate) const SKY: Chip = Chip(0xb8e6fe, 0x00598a, 0x052f4a, 0.6, 0x00bcff);
    pub(crate) const ALL: [&Chip; 9] = [&BLUE, &LIME, &YELLOW, &ORANGE, &ROSE, &PINK, &PURPLE, &CYAN, &SKY];

    fn of(c: &Chip) -> (Hsla, Hsla) {
        if dark() { (alpha(hex(c.2), c.3), hex(c.4)) } else { (hex(c.0), hex(c.1)) }
    }
    /// The `i`th colour (0–8), (fill, text).
    pub(crate) fn colors(i: usize) -> (Hsla, Hsla) {
        of(ALL[i])
    }
    /// The grey option: `secondary` under `muted-foreground`.
    /// In the light its text a step darker than `muted-foreground` (#737373 read 4.35:1 on `secondary`).
    pub(crate) fn neutral() -> (Hsla, Hsla) {
        (super::color::secondary(), if dark() { super::color::muted_foreground() } else { hex(0x6b6b6b) })
    }
}

/// A menu's width: one of three, as shadcn sets each DropdownMenuContent by hand (`w-56`, `w-64`,
/// `w-72`), never its content's, so a menu is as wide in every language. A label too long is cut
/// with an ellipsis; a description wraps to two lines.
pub(crate) mod menu_w {
    /// Row and context menus, submenus, short pickers.
    pub(crate) const SM: f32 = 224.;
    /// Menus whose rows carry a description or a shortcut, and the editor's block menus.
    pub(crate) const MD: f32 = 256.;
}

/// Corner radii past the `R` steps.
pub(crate) mod radius {
    /// Badges and switches (`rounded-4xl` / `rounded-full`).
    pub(crate) const PILL: f32 = 999.;
    /// What is dragged as a row (a block picked up in a page).
    pub(crate) const ROW: f32 = 9.;
}

/// Type sizes (Tailwind's text-sm / text-xs).
pub(crate) mod text {
    pub(crate) const SM: f32 = 14.;
    pub(crate) const SM_LINE: f32 = 20.;
    pub(crate) const XS: f32 = 12.;
    pub(crate) const XS_LINE: f32 = 16.;
}

/// The geometry every component sizes itself by.
pub(crate) struct Geo {
    /// Body text and its small size.
    pub(crate) text: f32,
    pub(crate) text_xs: f32,
    /// Buttons: height, corners, side padding; the small (h-8) one.
    pub(crate) button_h: f32,
    pub(crate) button_r: f32,
    pub(crate) button_px: f32,
    pub(crate) button_sm_h: f32,
    /// Form fields and select triggers; the small ones (search boxes, panel values).
    pub(crate) field_h: f32,
    pub(crate) field_r: f32,
    pub(crate) field_sm_h: f32,
    pub(crate) field_sm_r: f32,
    pub(crate) field_px: f32,
    /// Multi-line boxes: corners, side and top / bottom padding (`.cn-textarea` px-2.5 py-2).
    pub(crate) area_r: f32,
    pub(crate) area_px: f32,
    pub(crate) area_py: f32,
    /// Menus: corners, padding; rows: height, corners, side padding, icon gap; a rule's inset.
    pub(crate) menu_r: f32,
    pub(crate) menu_pad: f32,
    pub(crate) menu_row_h: f32,
    pub(crate) menu_row_r: f32,
    pub(crate) menu_row_px: f32,
    pub(crate) menu_gap: f32,
    pub(crate) rule_inset: f32,
    /// Popovers holding a form: padding, gap between fields (a nested `FieldGroup`'s gap-4).
    pub(crate) popover_pad: f32,
    pub(crate) popover_gap: f32,
    /// Badges (option tags).
    pub(crate) badge_h: f32,
    pub(crate) badge_r: f32,
    pub(crate) badge_px: f32,
    pub(crate) checkbox: f32,
    pub(crate) checkbox_r: f32,
    pub(crate) switch_w: f32,
    pub(crate) switch_h: f32,
    pub(crate) thumb: f32,
    /// Toolbar buttons and icon buttons; their corners.
    pub(crate) tool_h: f32,
    pub(crate) tool_r: f32,
    /// Toasts: corners and padding; tooltips: corners and padding.
    pub(crate) toast_r: f32,
    pub(crate) toast_px: f32,
    pub(crate) toast_py: f32,
    pub(crate) tip_r: f32,
    pub(crate) tip_px: f32,
    pub(crate) tip_py: f32,
}

/// The base radius (`--radius`, 0.625rem). Our corners all hang off it by steps of 2 — `rounded-sm`
/// R−4, `rounded-md` R−2, `rounded-lg` R, `rounded-xl` R+4, `rounded-2xl` R+8 — where shadcn's
/// globals.css multiplies (×0.6 / 0.8 / 1 / 1.4 / 1.8: the same at its R of 10, not at 12). To round
/// the look, move a component up a step, as Maia does (`R - 2.` → `R + 2.`), and what nests in it with it (a menu
/// `rounded-md` round `rounded-sm` rows, 4 apart: shadcn steps them, it doesn't take off the
/// padding); raising `R` only scales every corner alike.
pub(crate) const R: f32 = 12.;

/// Vega's sizes (style-vega.css, measured on ui.shadcn.com/create): 36pt controls at `rounded-md`,
/// px-2.5; menus `rounded-md` p-1 over `rounded-sm` rows of px-2 py-1.5; popovers p-4 gap-4; dialogs
/// `rounded-xl` p-6 gap-6; tables h-10 heads over p-2 cells; cards `rounded-xl`.
pub(crate) const G: Geo = Geo {
    text: text::SM,
    text_xs: text::XS,
    button_h: 36.,
    button_r: R - 2.,
    button_px: 10.,
    button_sm_h: 32.,
    field_h: 36.,
    field_r: R - 2.,
    field_sm_h: 32.,
    field_sm_r: R - 2.,
    field_px: 10.,
    area_r: R - 2.,
    area_px: 10.,
    area_py: 8.,
    menu_r: R - 2.,
    menu_pad: 4.,
    menu_row_h: 32.,
    menu_row_r: R - 4.,
    menu_row_px: 8.,
    menu_gap: 8.,
    rule_inset: 12.,
    popover_pad: 16.,
    popover_gap: 16.,

    badge_h: 20.,
    badge_r: radius::PILL,
    badge_px: 8.,
    checkbox: 16.,
    checkbox_r: 4.,
    switch_w: 32.,
    switch_h: 18.4,
    thumb: 16.,
    tool_h: 28.,
    tool_r: R - 2.,

    toast_r: R + 8.,
    toast_px: 16.,
    toast_py: 16.,
    tip_r: R - 2.,
    tip_px: 12.,
    tip_py: 6.,
};

pub(crate) const fn geo() -> &'static Geo {
    &G
}

/// Shadows (Tailwind's, and affectUI's for floating things), each heavier in the dark look so it
/// still reads. One ladder of elevation: 0 flat (`plane`'s
/// edge only), 1 resting (`xs`, `sm`, `rest`, `frame`, `sheet`), 2 lifted for a moment (`toast`),
/// 3 floating (`popover`), 4 modal (`dialog`); `sticky` apart.
pub(crate) mod shadow {
    use super::*;

    fn drop(a: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
        let a = if dark() { (a * 3.).min(0.6) } else { a };
        BoxShadow {
            color: rgbaf(0, 0, 0, a),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
            inset: false,
        }
    }
    fn s(c: Hsla, y: f32, blur: f32, spread: f32) -> BoxShadow {
        BoxShadow {
            color: c,
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(spread),
            inset: false,
        }
    }
    /// affectUI's edge: a ring of `c`, `w` wide, drawn by the shadow.
    pub(crate) fn ring(c: Hsla, w: f32) -> BoxShadow {
        s(c, 0., 0., w)
    }
    /// shadow-xs: fields and outline buttons. None in the dark look, where those are translucent
    /// (`input/30`) and GPUI would paint the shadow through them.
    pub(crate) fn xs() -> Vec<BoxShadow> {
        if dark() { vec![] } else { rest() }
    }
    /// Level 1 on an opaque face, so kept in the dark look: shadow-xs (file cards, the inline
    /// button at rest).
    pub(crate) fn rest() -> Vec<BoxShadow> {
        vec![drop(0.05, 1., 2., 0.)]
    }
    /// Level 2, lifted for a moment (a toast, a card or row being dragged, the inline button under
    /// the pointer): the popover's ring over a drop about half as deep and wide.
    pub(crate) fn toast() -> Vec<BoxShadow> {
        if dark() {
            return vec![
                ring(rgbaf(255, 255, 255, 0.14), 0.5),
                s(rgbaf(0, 0, 0, 0.42), 4., 12., -2.),
                s(rgbaf(0, 0, 0, 0.25), 1., 3., 0.),
            ];
        }
        vec![
            ring(rgbaf(0, 0, 0, 0.08), 0.5),
            s(rgbaf(0, 0, 0, 0.10), 4., 12., -2.),
            s(rgbaf(0, 0, 0, 0.06), 1., 3., 0.),
        ]
    }
    /// Level 3, affectUI's `--aui-shadow-popover` (menus, popovers, floating panels): a 0.5pt ring and a soft drop
    /// read as one crisp edge, where Nova's `ring-foreground/10` border over shadow-md read as two.
    pub(crate) fn popover() -> Vec<BoxShadow> {
        if dark() {
            return vec![ring(rgbaf(255, 255, 255, 0.14), 0.5), s(rgbaf(0, 0, 0, 0.6), 12., 32., -8.)];
        }
        vec![
            ring(rgbaf(0, 0, 0, 0.08), 0.5),
            s(rgbaf(0, 0, 0, 0.14), 8., 24., -6.),
            s(rgbaf(0, 0, 0, 0.06), 2., 6., -2.),
        ]
    }
}
