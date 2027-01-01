//! The note's look: colours, fonts and sizes, in light and dark.

use gpui::{Hsla, Rgba, rgb};

mod dark;
mod size;

#[cfg(test)]
pub(crate) use dark::with_dark;
pub(crate) use dark::{adapt, dark, generation, lift, on_mark, set_look};
pub(crate) use size::*;

/// Menus, controls and labels.
pub(crate) const UI_FONT: &str = ".SystemUIFont";
/// The note's text and headings.
pub(crate) const BODY_FONT: &str = UI_FONT;
/// Code blocks and inline code.
pub(crate) const CODE_FONT: &str = "Menlo";
/// Small labels in a fixed width.
pub(crate) const MONO_FONT: &str = ".AppleSystemUIFontMonospaced";
/// List numbers and bullets.
pub(crate) const NUMERAL_FONT: &str = "Helvetica Neue";

/// The neutral ramp (Tailwind's neutral, which shadcn's Neutral theme is built from).
pub(crate) mod neutral {
    pub(crate) const N0: u32 = 0xffffff;
    /// oklch(0.985 0 0)
    pub(crate) const N50: u32 = 0xfafafa;
    /// oklch(0.97 0 0)
    pub(crate) const N100: u32 = 0xf5f5f5;
    /// oklch(0.922 0 0)
    pub(crate) const N200: u32 = 0xe5e5e5;
    /// oklch(0.708 0 0)
    pub(crate) const N400: u32 = 0xa1a1a1;
    /// oklch(0.556 0 0)
    pub(crate) const N500: u32 = 0x737373;
    /// oklch(0.371 0 0)
    pub(crate) const N700: u32 = 0x404040;
    /// oklch(0.269 0 0)
    pub(crate) const N800: u32 = 0x262626;
    /// oklch(0.205 0 0)
    pub(crate) const N900: u32 = 0x171717;
    /// oklch(0.145 0 0)
    pub(crate) const N950: u32 = 0x0a0a0a;
}

/// The greys, blues and reds a page is drawn in.
mod ink {
    pub(super) const N0: u32 = 0xffffff;
    pub(super) const N50: u32 = 0xf5f6f7;
    pub(super) const N100: u32 = 0xf2f3f5;
    pub(super) const N200: u32 = 0xeff0f1;
    pub(super) const N300: u32 = 0xdee0e3;
    pub(super) const N400: u32 = 0xbbbfc4;
    pub(super) const N500: u32 = 0x8f959e;
    pub(super) const N600: u32 = 0x646a73;
    pub(super) const N800: u32 = 0x2b2f36;
    pub(super) const N900: u32 = 0x1f2329;
    pub(super) const B100: u32 = 0xe0e9ff;
    pub(super) const B200: u32 = 0xc2d4ff;
    pub(super) const B300: u32 = 0x94b4ff;
    pub(super) const B500: u32 = 0x336df4;
    pub(super) const B600: u32 = 0x1456f0;
    pub(super) const B700: u32 = 0x245bdb;
    pub(super) const R50: u32 = 0xfef0f0;
    pub(super) const R350: u32 = 0xff7570;
    pub(super) const R400: u32 = 0xf54a45;
    pub(super) const G500: u32 = 0x34c724;
}

/// `hex` as the look draws it.
pub(crate) fn c(hex: u32) -> Hsla {
    adapt(rgb(hex).into())
}

/// `hex` at opacity `a`, as the look draws it.
pub(crate) fn ca(hex: u32, a: f32) -> Hsla {
    ta((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, a)
}

/// A literal colour, the same in both looks (shadows, scrims, glyphs over images).
pub(crate) fn rgbaf(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a }.into()
}

/// `rgbaf` as the look draws it.
pub(crate) fn ta(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    adapt(rgbaf(r, g, b, a))
}

/// A surface above the page (menus, dialogs, buttons): `light` in the light look; in the dark one a
/// step lighter than the page, as raised surfaces are.
pub(crate) fn raised(light: Hsla) -> Hsla {
    if dark() { rgbaf(0x2c, 0x2c, 0x2e, 1.) } else { light }
}

/// What the page's colours are for.
pub(crate) struct Theme;

impl Theme {
    pub(crate) fn text() -> Hsla {
        c(ink::N900)
    }
    pub(crate) fn text_caption() -> Hsla {
        c(ink::N600)
    }
    pub(crate) fn text_placeholder() -> Hsla {
        c(ink::N500)
    }
    /// The hint in an empty block.
    pub(crate) fn block_placeholder() -> Hsla {
        c(ink::N400)
    }
    pub(crate) fn text_code() -> Hsla {
        c(ink::N800)
    }
    /// Captions under pictures and code.
    pub(crate) fn caption() -> Hsla {
        c(0x7e8287)
    }
    /// Done to-do text.
    pub(crate) fn todo_done() -> Hsla {
        ta(100, 106, 115, 0.7)
    }
    pub(crate) fn icon() -> Hsla {
        if dark() { Self::text_code() } else { rgb(0x191919).into() }
    }

    pub(crate) fn link() -> Hsla {
        lift(c(ink::B500), 4.5)
    }
    pub(crate) fn link_hover() -> Hsla {
        lift(c(ink::B700), 4.5)
    }
    pub(crate) fn primary() -> Hsla {
        c(ink::B600)
    }
    pub(crate) fn primary_500() -> Hsla {
        c(ink::B500)
    }
    /// Bullets and list numbers.
    pub(crate) fn list_marker() -> Hsla {
        lift(Self::primary(), 3.)
    }
    pub(crate) fn task_border() -> Hsla {
        lift(Self::text(), 3.)
    }

    /// The page itself.
    pub(crate) fn bg_body() -> Hsla {
        dark::paper().unwrap_or_else(|| c(ink::N0))
    }
    /// Code blocks, inline code and quiet cards.
    pub(crate) fn bg_overlay() -> Hsla {
        c(ink::N50)
    }
    pub(crate) fn code_bg() -> Hsla {
        c(0xfbfbfb)
    }
    pub(crate) fn line_divider() -> Hsla {
        ta(31, 35, 41, 0.15)
    }
    pub(crate) fn line_border() -> Hsla {
        c(ink::N300)
    }
    pub(crate) fn quote_bar() -> Hsla {
        c(ink::N400)
    }
    pub(crate) fn shadow() -> Hsla {
        ta(31, 35, 41, 0.10)
    }

    pub(crate) fn fill_hover() -> Hsla {
        ta(31, 35, 41, 0.08)
    }
    pub(crate) fn fill_hover_strong() -> Hsla {
        ta(31, 35, 41, 0.10)
    }
    pub(crate) fn fill_pressed() -> Hsla {
        ta(31, 35, 41, 0.12)
    }
    pub(crate) fn caret() -> Hsla {
        c(ink::N900)
    }
    pub(crate) fn selection() -> Hsla {
        ta(20, 86, 240, 0.18)
    }
    /// A block whose handle menu is open, a selected table's cells.
    pub(crate) fn block_hover() -> Hsla {
        ta(20, 86, 240, 0.10)
    }
    pub(crate) fn block_selected() -> Hsla {
        ta(20, 86, 240, 0.18)
    }
    /// Ring of a code block or callout whose handle menu is open.
    pub(crate) fn code_hover_ring() -> Hsla {
        c(ink::B200)
    }
    /// The block handle under the pointer or with its menu open.
    pub(crate) fn handle_active() -> Hsla {
        c(ink::N200)
    }
    /// The space a dragged block would drop into.
    pub(crate) fn drop_slot() -> Hsla {
        ca(0, 0.08)
    }

    /// The squares a new table's size is picked with: plain, their frame, picked, and the default size.
    pub(crate) fn size_cell() -> Hsla {
        c(ink::N100)
    }
    pub(crate) fn size_cell_border() -> Hsla {
        c(ink::N200)
    }
    pub(crate) fn size_cell_active() -> Hsla {
        c(ink::B300)
    }
    pub(crate) fn size_cell_disabled() -> Hsla {
        c(ink::B100)
    }

    pub(crate) fn table_header() -> Hsla {
        c(ink::N100)
    }
    pub(crate) fn table_line() -> Hsla {
        ca(0, 0.09)
    }
    /// The bars along a table's rows and columns, under the pointer and selected.
    pub(crate) fn table_bar_hover() -> Hsla {
        c(ink::N300)
    }
    pub(crate) fn table_bar_selected() -> Hsla {
        c(0xc5d3fb)
    }

    /// What a click would delete: its bar, its cells, its label.
    pub(crate) fn danger_bar() -> Hsla {
        c(ink::R350)
    }
    pub(crate) fn danger_cell() -> Hsla {
        c(ink::R50)
    }
    pub(crate) fn danger() -> Hsla {
        c(ink::R400)
    }

    /// The wavy lines under a misspelled word and a grammar issue, as macOS draws them.
    pub(crate) fn spelling() -> Hsla {
        c(ink::R400)
    }
    pub(crate) fn grammar() -> Hsla {
        c(ink::G500)
    }
}

fn of_palette(c: crate::palette::Rgba) -> Hsla {
    ta(c.r, c.g, c.b, c.a)
}

/// The text colour of that name.
pub(crate) fn text_color(name: &str) -> Option<Hsla> {
    crate::palette::text_color(name).map(|c| lift(of_palette(c), 4.5))
}

/// The highlight of that name, behind text.
pub(crate) fn bg_color(name: &str) -> Option<Hsla> {
    let light = crate::palette::bg_color(name)?;
    if !dark() {
        return Some(rgbaf(light.r, light.g, light.b, light.a));
    }
    let (hue, strong) = match name {
        "light-gray" => ("gray-faint", false),
        "medium-gray" => ("gray", false),
        n => n.strip_prefix("light-").map(|h| (h, false)).unwrap_or((n.strip_prefix("medium-").unwrap_or(n), true)),
    };
    dark::dark_mark(hue, strong)
}

pub(crate) fn block_bg(name: &str) -> Option<Hsla> {
    crate::palette::block_bg(name).map(of_palette)
}
pub(crate) fn callout_bg(name: &str) -> Option<Hsla> {
    crate::palette::callout_bg(name).map(of_palette)
}
pub(crate) fn callout_border(name: &str) -> Option<Hsla> {
    crate::palette::callout_border(name).map(of_palette)
}

/// The vivid colour of that hue, for lines and points that its pale border would lose.
pub(crate) fn hue(name: &str) -> Option<Hsla> {
    let hex = match name {
        "gray" => 0x9ea4aa,
        "red" => 0xef052a,
        "orange" => 0xff9200,
        "yellow" => 0xf9bd00,
        "green" => 0x009e68,
        "blue" => 0x004abd,
        "purple" => 0x5700ff,
        _ => return None,
    };
    Some(c(hex))
}
