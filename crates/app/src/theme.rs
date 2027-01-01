//! Simbi's colors, in light and dark.
//!
//! They are chosen in OKLCH, where equal steps of lightness look equal. The neutrals carry
//! a trace of the moss green in the app's icon, and moss itself is the only accent. Red
//! belongs to recording and to what is broken.
//!
//! Views never name a color: they ask the theme for a role, such as `muted_foreground`.

use std::rc::Rc;

use gpui_kit::component::{Colorize as _, Theme, ThemeConfig, ThemeMode, oklch};
use gpui_kit::{App, Hsla, SharedString};

/// The hue of the app's icon.
const MOSS: f32 = 116.;

/// The colors everything else follows from.
struct Palette {
    mode: ThemeMode,
    /// The window itself: the sidebar and the transcript lie directly on it.
    desk: Hsla,
    /// What a note is written on.
    paper: Hsla,
    /// Menus, dialogs and other things above the paper.
    raised: Hsla,
    ink: Hsla,
    quiet_ink: Hsla,
    line: Hsla,
    /// Tints of the desk for rows and buttons, from resting to pressed.
    tint: Hsla,
    hover: Hsla,
    pressed: Hsla,
    /// The chosen one of several in a row. It stands out from `tint`.
    chosen: Hsla,
    accent: Hsla,
    accent_hover: Hsla,
    accent_pressed: Hsla,
    on_accent: Hsla,
    selection: Hsla,
    red: Hsla,
    amber: Hsla,
    green: Hsla,
    blue: Hsla,
    on_status: Hsla,
}

impl Palette {
    fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            desk: oklch(0.957, 0.007, MOSS),
            paper: oklch(0.995, 0.002, MOSS),
            raised: oklch(0.995, 0.002, MOSS),
            ink: oklch(0.25, 0.012, MOSS),
            quiet_ink: oklch(0.51, 0.016, MOSS),
            line: oklch(0.895, 0.009, MOSS),
            tint: oklch(0.93, 0.009, MOSS),
            hover: oklch(0.925, 0.011, MOSS),
            pressed: oklch(0.89, 0.014, MOSS),
            chosen: oklch(0.995, 0.002, MOSS),
            accent: oklch(0.47, 0.09, MOSS),
            accent_hover: oklch(0.43, 0.085, MOSS),
            accent_pressed: oklch(0.39, 0.078, MOSS),
            on_accent: oklch(0.99, 0.01, MOSS),
            selection: oklch(0.8, 0.13, MOSS).opacity(0.4),
            red: oklch(0.59, 0.21, 27.),
            amber: oklch(0.58, 0.125, 65.),
            green: oklch(0.58, 0.14, 148.),
            blue: oklch(0.55, 0.13, 250.),
            on_status: oklch(0.99, 0.005, MOSS),
        }
    }

    fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            desk: oklch(0.195, 0.006, MOSS),
            paper: oklch(0.232, 0.007, MOSS),
            raised: oklch(0.27, 0.008, MOSS),
            ink: oklch(0.93, 0.008, MOSS),
            quiet_ink: oklch(0.69, 0.014, MOSS),
            line: oklch(0.315, 0.009, MOSS),
            tint: oklch(0.275, 0.009, MOSS),
            hover: oklch(0.29, 0.011, MOSS),
            pressed: oklch(0.33, 0.014, MOSS),
            chosen: oklch(0.37, 0.014, MOSS),
            accent: oklch(0.79, 0.14, MOSS),
            accent_hover: oklch(0.83, 0.14, MOSS),
            accent_pressed: oklch(0.74, 0.13, MOSS),
            on_accent: oklch(0.21, 0.03, MOSS),
            selection: oklch(0.7, 0.13, MOSS).opacity(0.35),
            red: oklch(0.68, 0.19, 25.),
            amber: oklch(0.79, 0.13, 75.),
            green: oklch(0.74, 0.15, 148.),
            blue: oklch(0.72, 0.12, 250.),
            on_status: oklch(0.18, 0.01, MOSS),
        }
    }

    fn config(&self, name: &'static str) -> ThemeConfig {
        let hex = |color: Hsla| Some(SharedString::from(color.to_hex()));
        let mut theme = ThemeConfig::default();
        theme.name = name.into();
        theme.mode = self.mode;
        theme.font_size = Some(15.);
        theme.mono_font_size = Some(13.);
        theme.radius = Some(7);
        theme.radius_lg = Some(12);

        let colors = &mut theme.colors;
        colors.background = hex(self.paper);
        colors.foreground = hex(self.ink);
        colors.muted = hex(self.tint);
        colors.muted_foreground = hex(self.quiet_ink);
        colors.border = hex(self.line);
        colors.input = hex(self.line);
        colors.caret = hex(self.accent);
        colors.selection = hex(self.selection);
        colors.ring = hex(self.accent.opacity(0.55));
        colors.link = hex(self.accent);

        colors.primary = hex(self.accent);
        colors.primary_hover = hex(self.accent_hover);
        colors.primary_active = hex(self.accent_pressed);
        colors.primary_foreground = hex(self.on_accent);
        colors.secondary = hex(self.tint);
        colors.secondary_hover = hex(self.hover);
        colors.secondary_active = hex(self.pressed);
        colors.secondary_foreground = hex(self.ink);
        colors.accent = hex(self.hover);
        colors.accent_foreground = hex(self.ink);

        colors.danger = hex(self.red);
        colors.warning = hex(self.amber);
        colors.success = hex(self.green);
        colors.info = hex(self.blue);
        colors.danger_foreground = hex(self.on_status);
        colors.warning_foreground = hex(self.on_status);
        colors.success_foreground = hex(self.on_status);
        colors.info_foreground = hex(self.on_status);

        colors.popover = hex(self.raised);
        colors.sidebar = hex(self.desk);
        colors.sidebar_accent = hex(self.pressed);
        colors.sidebar_accent_foreground = hex(self.ink);
        colors.sidebar_border = hex(self.line);
        colors.title_bar = hex(self.desk);
        colors.title_bar_border = hex(self.line);
        colors.tab_bar_segmented = hex(self.tint);
        colors.tab_active = hex(self.chosen);
        colors.tab_active_foreground = hex(self.ink);
        colors.tab_foreground = hex(self.quiet_ink);
        colors.scrollbar = hex(self.paper.opacity(0.));
        colors.scrollbar_thumb = hex(self.quiet_ink.opacity(0.4));
        colors.scrollbar_thumb_hover = hex(self.quiet_ink.opacity(0.6));
        colors.slider_thumb = hex(self.raised);
        colors.switch = hex(self.pressed);
        colors.skeleton = hex(self.tint);
        theme
    }
}

/// Installs the theme. It follows the system between light and dark, and keeps doing so.
pub fn init(cx: &mut App) {
    let (light, dark) =
        (Rc::new(Palette::light().config("Simbi Light")), Rc::new(Palette::dark().config("Simbi Dark")));
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
    });
    Theme::sync_system_appearance(None, cx);
    Theme::sync_scrollbar_appearance(cx);
}

/// A speaker's color, by their place on the wheel.
///
/// Each place is a golden angle further round, which keeps any number of speakers as far
/// apart as it can.
pub fn speaker_color(slot: usize, cx: &App) -> Hsla {
    const GOLDEN_ANGLE: f32 = 137.507_77;
    const FIRST_HUE: f32 = 265.;
    let hue = (FIRST_HUE + slot as f32 * GOLDEN_ANGLE) % 360.;
    if Theme::global(cx).is_dark() { oklch(0.75, 0.13, hue) } else { oklch(0.54, 0.15, hue) }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, Rgba};

    use super::Palette;

    fn luminance(color: Hsla) -> f32 {
        let color = Rgba::from(color);
        let linear = |c: f32| if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    /// The contrast ratio of the Web Content Accessibility Guidelines.
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_reads_well_on_every_surface() {
        for palette in [Palette::light(), Palette::dark()] {
            for surface in [palette.desk, palette.paper, palette.raised] {
                for ink in [palette.ink, palette.quiet_ink, palette.accent] {
                    let ratio = contrast(ink, surface);
                    assert!(ratio >= 4.5, "{:?}: {ratio}", palette.mode);
                }
                for status in [palette.red, palette.amber] {
                    let ratio = contrast(status, surface);
                    assert!(ratio >= 3.9, "{:?}: {ratio}", palette.mode);
                }
            }
            assert!(contrast(palette.on_accent, palette.accent) >= 4.5);
        }
    }
}
