//! The app-wide settings, and the controls for them that several windows have.

mod models;
mod sources;

use gpui_kit::{Context, Entity, Subscription};
use simbi_core::{Changes, Home, Settings};

use crate::disk::Disk;

pub use models::ModelPicker;
pub use sources::{SourcesButton, change, microphone_items, microphone_name};

/// `settings.json`, as every part of the app sees it.
///
/// The file may be edited by hand, or by an agent, at any time. So a change is always made to
/// what the file holds right then, and it is the file that counts afterwards.
pub struct SettingsStore {
    home: Home,
    current: Settings,
    /// The file is there but makes no sense. Settings can't be changed until it does.
    is_unreadable: bool,
    _changes: Subscription,
}

impl SettingsStore {
    pub fn new(home: Home, disk: &Entity<Disk>, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(disk, |this, _, changes: &Changes, cx| {
            if changes.affect(&this.home.settings_file()) {
                this.read(cx);
            }
        });
        let mut store = Self { home, current: Settings::default(), is_unreadable: false, _changes: changes };
        store.read(cx);
        store
    }

    pub fn current(&self) -> &Settings {
        &self.current
    }

    pub fn is_unreadable(&self) -> bool {
        self.is_unreadable
    }

    pub fn update(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        if let Err(error) = Settings::update(&self.home, change) {
            tracing::error!("saving the settings failed: {error}");
        }
        self.read(cx);
    }

    /// The file is small and rarely changes, so it is read right here.
    fn read(&mut self, cx: &mut Context<Self>) {
        let (current, is_unreadable) = match Settings::load(&self.home) {
            Ok(settings) => (settings.unwrap_or_default(), false),
            Err(error) => {
                tracing::warn!("the settings can't be read: {error}");
                // What worked until now is a better guess than the defaults.
                (self.current.clone(), true)
            }
        };
        if (&self.current, self.is_unreadable) != (&current, is_unreadable) {
            (self.current, self.is_unreadable) = (current, is_unreadable);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui_kit::{AppContext as _, TestAppContext};

    use super::*;

    #[gpui_kit::test]
    fn a_change_is_made_to_what_the_file_holds_right_now(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path());
        home.bootstrap().unwrap();
        let disk = cx.new(|_| Disk::default());
        let store = cx.new(|cx| SettingsStore::new(home.clone(), &disk, cx));

        // Edited by hand, and not noticed yet.
        Settings::update(&home, |settings| settings.ai_notes_enabled = false).unwrap();
        store.update(cx, |store, cx| store.update(|settings| settings.mic_enabled = false, cx));

        store.read_with(cx, |store, _| {
            assert!(!store.current().ai_notes_enabled && !store.current().mic_enabled);
        });
    }

    #[gpui_kit::test]
    fn a_file_with_a_typo_keeps_the_last_settings_and_is_not_written_over(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path());
        home.bootstrap().unwrap();
        Settings::update(&home, |settings| settings.ai_notes_enabled = false).unwrap();
        let disk = cx.new(|_| Disk::default());
        let store = cx.new(|cx| SettingsStore::new(home.clone(), &disk, cx));

        fs::write(home.settings_file(), "{ typo").unwrap();
        disk.update(cx, |_, cx| cx.emit(Changes::Everything));
        cx.run_until_parked();
        store.update(cx, |store, cx| {
            assert!(store.is_unreadable() && !store.current().ai_notes_enabled);
            store.update(|settings| settings.ai_notes_enabled = true, cx);
        });
        assert_eq!(fs::read_to_string(home.settings_file()).unwrap(), "{ typo");
    }
}
