//! The note's look: colours, fonts and sizes, in light and dark.

use gpui::{Hsla, Rgba, rgb};

mod dark;
mod look;
mod size;

pub(crate) use dark::{adapt, lift, on_mark};
pub use look::Look;
#[cfg(test)]
pub(crate) use look::with_dark;
pub(crate) use look::{dark, generation, look, set_look};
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

/// What the page's colours are for. They all follow from the `Look` of the app around.
pub(crate) struct Theme;

impl Theme {
    pub(crate) fn text() -> Hsla {
        look().ink
    }
    /// Captions, icons, bullets, what is done.
    pub(crate) fn quiet() -> Hsla {
        look().quiet_ink
    }
    /// The hint in an empty block or field.
    pub(crate) fn placeholder() -> Hsla {
        look().quiet_ink.opacity(0.7)
    }

    pub(crate) fn link() -> Hsla {
        look().accent
    }
    pub(crate) fn link_hover() -> Hsla {
        look().accent_hover
    }
    /// What is chosen or turned on, and where something will land.
    pub(crate) fn primary() -> Hsla {
        look().accent
    }

    /// The page itself.
    pub(crate) fn bg_body() -> Hsla {
        look().paper
    }
    /// What lies above the page: menus, cards that are dragged.
    pub(crate) fn raised() -> Hsla {
        look().raised
    }
    /// Inline code and other small things on the page.
    pub(crate) fn tint() -> Hsla {
        look().tint
    }
    /// Code blocks, diagrams and table headers. They are larger than what has a `tint`, so softer.
    /// Opaque, as a diagram's own colours are worked out against it.
    pub(crate) fn card() -> Hsla {
        Self::on_paper(look().tint, 0.6)
    }
    /// Borders, dividers, the bar of a quote, the lines of a table.
    pub(crate) fn line() -> Hsla {
        look().line
    }

    pub(crate) fn fill_hover() -> Hsla {
        look().ink.opacity(0.07)
    }
    pub(crate) fn fill_hover_strong() -> Hsla {
        look().ink.opacity(0.10)
    }
    pub(crate) fn fill_pressed() -> Hsla {
        look().ink.opacity(0.14)
    }
    pub(crate) fn caret() -> Hsla {
        look().accent
    }
    pub(crate) fn selection() -> Hsla {
        look().selection
    }
    /// A block whose handle menu is open, a selected table's cells.
    pub(crate) fn block_hover() -> Hsla {
        look().selection.opacity(0.3)
    }
    /// Over a selected block or cell, and its text.
    pub(crate) fn block_selected() -> Hsla {
        look().selection.opacity(0.5)
    }
    /// Ring of a code block or callout whose handle menu is open.
    pub(crate) fn block_ring() -> Hsla {
        look().accent.opacity(0.4)
    }
    /// The space a dragged block would drop into.
    pub(crate) fn drop_slot() -> Hsla {
        look().ink.opacity(0.08)
    }

    /// The squares a new table's size is picked with.
    pub(crate) fn size_cell_picked() -> Hsla {
        Self::on_paper(look().accent, 0.55)
    }

    /// The bars along a table's rows and columns: under the pointer, and with the whole table selected.
    pub(crate) fn table_bar_hover() -> Hsla {
        look().strong_tint
    }
    pub(crate) fn table_bar_selected() -> Hsla {
        Self::on_paper(look().accent, 0.35)
    }

    /// What is wrong, and what a click would delete.
    pub(crate) fn danger() -> Hsla {
        look().danger
    }
    pub(crate) fn danger_cell() -> Hsla {
        Self::on_paper(look().danger, 0.1)
    }

    /// The wavy lines under a misspelled word and a grammar issue.
    pub(crate) fn spelling() -> Hsla {
        look().danger
    }
    pub(crate) fn grammar() -> Hsla {
        look().advice
    }

    /// `color` at that opacity over the page, opaque.
    fn on_paper(color: Hsla, opacity: f32) -> Hsla {
        look().paper.blend(color.opacity(opacity))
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
