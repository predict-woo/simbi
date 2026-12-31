//! How a terminal looks: its font and its colors.

use gpui_kit::{Font, FontFeatures, Pixels, Rgba, SharedString, font, px, rgb};

/// Whether a terminal is dark on light or light on dark. Programs can ask, to pick colors that read well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

/// The colors a terminal starts from. Programs can replace any of them for themselves while they run.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TerminalColors {
    pub appearance: Appearance,
    pub background: Rgba,
    pub foreground: Rgba,
    pub cursor: Rgba,
    /// Drawn behind selected text.
    pub selection: Rgba,
    /// The sixteen ANSI colors: black, red, green, yellow, blue, magenta, cyan and white, then their bright forms.
    pub ansi: [Rgba; 16],
}

impl TerminalColors {
    /// Dark text on white, with GitHub's light ANSI colors.
    pub fn light() -> Self {
        let ansi = [
            0x24292f, 0xcf222e, 0x116329, 0x7d4e00, 0x0969da, 0x8250df, 0x1b7c83, 0x6e7781, 0x57606a, 0xa40e26,
            0x1a7f37, 0x633c01, 0x218bff, 0xa475f9, 0x3192aa, 0x8c959f,
        ];
        Self {
            appearance: Appearance::Light,
            background: rgb(0xffffff),
            foreground: rgb(0x1f2328),
            cursor: rgb(0x1f2328),
            selection: rgb(0xb6d7ff),
            ansi: ansi.map(rgb),
        }
    }

    /// Light text on near-black, with GitHub's dark ANSI colors.
    pub fn dark() -> Self {
        let ansi = [
            0x484f58, 0xff7b72, 0x3fb950, 0xd29922, 0x58a6ff, 0xbc8cff, 0x39c5cf, 0xb1bac4, 0x6e7681, 0xffa198,
            0x56d364, 0xe3b341, 0x79c0ff, 0xd2a8ff, 0x56d4dd, 0xffffff,
        ];
        Self {
            appearance: Appearance::Dark,
            background: rgb(0x0d1117),
            foreground: rgb(0xe6edf3),
            cursor: rgb(0xe6edf3),
            selection: rgb(0x264f78),
            ansi: ansi.map(rgb),
        }
    }

    pub fn background(mut self, color: impl Into<Rgba>) -> Self {
        self.background = color.into();
        self
    }

    pub fn foreground(mut self, color: impl Into<Rgba>) -> Self {
        self.foreground = color.into();
        self
    }

    pub fn cursor(mut self, color: impl Into<Rgba>) -> Self {
        self.cursor = color.into();
        self
    }

    pub fn selection(mut self, color: impl Into<Rgba>) -> Self {
        self.selection = color.into();
        self
    }
}

/// A terminal's font and colors.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TerminalTheme {
    pub font: Font,
    pub font_size: Pixels,
    /// The height of a row as a multiple of the font's own line height.
    pub line_height: f32,
    pub colors: TerminalColors,
}

impl TerminalTheme {
    /// Menlo at 12 points, the font every Mac has.
    pub fn new(colors: TerminalColors) -> Self {
        Self { font: terminal_font("Menlo"), font_size: px(12.), line_height: 1., colors }
    }

    pub fn font_family(mut self, family: impl Into<SharedString>) -> Self {
        self.font = terminal_font(family);
        self
    }

    pub fn font_size(mut self, size: Pixels) -> Self {
        self.font_size = size;
        self
    }

    pub fn line_height(mut self, multiple: f32) -> Self {
        self.line_height = multiple;
        self
    }
}

/// Every cell is drawn on its own, so a ligature that spans cells could only be drawn wrong.
fn terminal_font(family: impl Into<SharedString>) -> Font {
    Font { features: FontFeatures::disable_ligatures(), ..font(family) }
}
