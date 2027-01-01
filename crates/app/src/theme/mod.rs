//! The colors of the app, in light and dark.
//!
//! The user picks a [`ColorTheme`]. Its grays carry a trace of one hue, and it has one accent. Red
//! belongs to recording and to what is broken.
//!
//! Views never name a color: they ask the theme for a role, such as `muted_foreground`.

mod palette;

use std::rc::Rc;

use gpui_kit::component::{Colorize as _, Theme, ThemeConfig, ThemeMode, oklch};
use gpui_kit::{App, Entity, Hsla, SharedString};
use simbi_core::ColorTheme;

use crate::settings::SettingsStore;
pub use palette::Palette;

/// Installs the default theme. It follows the system between light and dark, and keeps doing so.
pub fn init(cx: &mut App) {
    install(ColorTheme::default(), cx);
    Theme::sync_system_appearance(None, cx);
    Theme::sync_scrollbar_appearance(cx);
}

/// From now on the app has the colors that the settings say.
pub fn follow_settings(settings: &Entity<SettingsStore>, cx: &mut App) {
    let mut shown = settings.read(cx).current().color_theme;
    install(shown, cx);
    cx.observe(settings, move |settings, cx| {
        let chosen = settings.read(cx).current().color_theme;
        if chosen != shown {
            shown = chosen;
            install(chosen, cx);
        }
    })
    .detach();
}

fn install(theme: ColorTheme, cx: &mut App) {
    let [light, dark] = [false, true].map(|is_dark| Rc::new(Palette::new(theme, is_dark).config(theme)));
    let mode = Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
        theme.mode
    });
    // Takes the colors over, also when the mode stays.
    Theme::change(mode, None, cx);
}

impl Palette {
    /// Gives every role of the theme its color.
    fn config(&self, theme: ColorTheme) -> ThemeConfig {
        let (mode, look) = if self.is_dark { (ThemeMode::Dark, "Dark") } else { (ThemeMode::Light, "Light") };
        let hex = |color: Hsla| Some(SharedString::from(color.to_hex()));
        let mut config = ThemeConfig::default();
        config.name = format!("{} {look}", theme.title()).into();
        config.mode = mode;
        config.font_size = Some(15.);
        config.mono_font_size = Some(13.);
        config.radius = Some(7);
        config.radius_lg = Some(12);

        let colors = &mut config.colors;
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
        config
    }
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
