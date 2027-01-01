//! What the text editor gets from the app around it: its pictures, the colors of the window, and how
//! the user likes to write.

use std::borrow::Cow;

use gpui_kit::assets::AllAssets;
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{App, AssetSource, Entity, Result, SharedString};
use simbi_core::{Settings, WritingSettings, cache_folder};
use simbi_editor::{Look, Preferences};

use crate::settings::SettingsStore;

/// Every picture in the app: the editor's own, and everyone else's.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match simbi_editor::Assets.load(path)? {
            Some(asset) => Ok(Some(asset)),
            None => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut assets = AllAssets.list(path)?;
        assets.extend(simbi_editor::Assets.list(path)?);
        Ok(assets)
    }
}

/// Call after the theme is installed.
pub fn init(cx: &mut App) {
    simbi_editor::init(cache_folder("Simbi"), cx);
    follow_theme(cx);
    cx.observe_global::<Theme>(follow_theme).detach();
}

fn follow_theme(cx: &mut App) {
    let theme = cx.theme();
    simbi_editor::set_look(Look {
        is_dark: theme.is_dark(),
        paper: theme.background,
        raised: theme.popover,
        ink: theme.foreground,
        quiet_ink: theme.muted_foreground,
        line: theme.border,
        tint: theme.muted,
        strong_tint: theme.secondary_active,
        accent: theme.primary,
        accent_hover: theme.primary_hover,
        on_accent: theme.primary_foreground,
        selection: theme.selection,
        danger: theme.danger,
        advice: theme.success,
    });
}

/// From now on the editors do what the settings say.
pub fn follow_settings(settings: &Entity<SettingsStore>, cx: &mut App) {
    simbi_editor::set_preferences(preferences(settings.read(cx).current()));
    cx.observe(settings, |settings, cx| {
        simbi_editor::set_preferences(preferences(settings.read(cx).current()));
        cx.refresh_windows();
    })
    .detach();
}

fn preferences(settings: &Settings) -> Preferences {
    let WritingSettings {
        grammar_check,
        markdown_shortcuts,
        auto_pair,
        smart_punctuation,
        calculate,
        paste_url_as_link,
        typewriter,
        paragraph_focus,
        smooth_caret,
        vim,
        remote_pictures,
    } = settings.writing;
    Preferences {
        spell_check: settings.spell_check_enabled,
        grammar_check,
        markdown_shortcuts,
        auto_pair,
        smart_punctuation,
        calculate,
        paste_url_as_link,
        typewriter,
        paragraph_focus,
        smooth_caret,
        vim,
        remote_pictures,
        properties: true,
    }
}
