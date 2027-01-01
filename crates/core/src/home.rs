use std::path::{Path, PathBuf};
use std::{env, fs};

use crate::{Defaults, FileError, Instructions, Settings, write_atomically};

/// The notes folder: `~/Simbi`, unless the user picked another one.
///
/// The app looks it up once, at launch, and hands it to everything that needs it.
/// Picking another folder takes effect at the next launch, because recordings and
/// watchers can't change folders on the way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Home {
    root: PathBuf,
}

impl Home {
    /// Outside the notes folder on purpose: it has to outlive the folder it names.
    const ROOT_KEY: &str = "homeRootPath";

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The home the user chose, as stored right now.
    pub fn chosen(defaults: &Defaults) -> Self {
        Self::new(Self::custom_root(defaults).unwrap_or_else(Self::default_root))
    }

    /// `~/Simbi`.
    pub fn default_root() -> PathBuf {
        user_folder().join("Simbi")
    }

    /// The folder the user picked, or `None` for the default one.
    pub fn custom_root(defaults: &Defaults) -> Option<PathBuf> {
        defaults.string(Self::ROOT_KEY).map(PathBuf::from)
    }

    /// Stores the user's pick. Picking the default folder means having none.
    pub fn choose_root(root: &Path, defaults: &Defaults) {
        if root == Self::default_root() {
            defaults.remove(Self::ROOT_KEY);
        } else {
            // Nothing is lost here: macOS only has UTF-8 paths.
            defaults.set_string(Self::ROOT_KEY, &root.to_string_lossy());
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn settings_dir(&self) -> PathBuf {
        self.root.join(".simbi")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.settings_dir().join("settings.json")
    }

    /// Creates whatever is missing: the folder, its settings and the instruction
    /// files. What is there belongs to the user and is never overwritten.
    pub fn bootstrap(&self) -> Result<(), FileError> {
        let settings_dir = self.settings_dir();
        fs::create_dir_all(&settings_dir).map_err(|error| FileError::io(&settings_dir, error))?;
        if !self.settings_file().exists() {
            Settings::default().save(self)?;
        }
        for file in Instructions::ALL {
            let path = file.path(self);
            if !path.exists() {
                write_atomically(&path, file.default_text()).map_err(|error| FileError::io(&path, error))?;
            }
        }
        Ok(())
    }
}

/// Where the app with this name keeps what it can get or make again.
pub fn cache_folder(app_name: &str) -> PathBuf {
    user_folder().join("Library/Caches").join(app_name)
}

/// The user's own folder, `~`.
pub(crate) fn user_folder() -> PathBuf {
    env::home_dir().expect("every macOS user has a home folder")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TemporaryDefaults;

    const CUSTOM: &str = "/Users/someone/Notes/Simbi";

    #[test]
    fn a_new_home_gets_settings_and_instructions() {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path().join("Simbi"));
        home.bootstrap().unwrap();
        for file in Instructions::ALL {
            assert_eq!(fs::read_to_string(file.path(&home)).unwrap(), file.default_text());
        }
        assert_eq!(Settings::load(&home).unwrap(), Some(Settings::default()));
    }

    #[test]
    fn what_the_user_edited_is_never_overwritten() {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path());
        home.bootstrap().unwrap();
        fs::write(Instructions::Agents.path(&home), "user edits").unwrap();
        let mut settings = Settings {
            transcript_fixer_enabled: false,
            ai_notes_enabled: false,
            note_title_enabled: false,
            ..Settings::default()
        };
        settings.models.fixer.model = Some("gpt-5.4".into());
        settings.save(&home).unwrap();

        home.bootstrap().unwrap();

        assert_eq!(fs::read_to_string(Instructions::Agents.path(&home)).unwrap(), "user edits");
        assert_eq!(Settings::load(&home).unwrap(), Some(settings));
    }

    #[test]
    fn without_a_choice_the_default_folder_is_used() {
        let defaults = TemporaryDefaults::new();
        assert_eq!(Home::custom_root(&defaults), None);
        assert_eq!(Home::chosen(&defaults).root(), Home::default_root());
    }

    #[test]
    fn a_chosen_folder_wins_over_the_default_one() {
        let defaults = TemporaryDefaults::new();
        Home::choose_root(Path::new(CUSTOM), &defaults);
        assert_eq!(Home::custom_root(&defaults), Some(CUSTOM.into()));
        assert_eq!(Home::chosen(&defaults), Home::new(CUSTOM));
    }

    #[test]
    fn choosing_the_default_folder_clears_the_choice_however_it_is_spelled() {
        let defaults = TemporaryDefaults::new();
        for spelling in [Home::default_root(), Home::default_root().join("")] {
            Home::choose_root(Path::new(CUSTOM), &defaults);
            Home::choose_root(&spelling, &defaults);
            assert_eq!(Home::custom_root(&defaults), None);
        }
    }

    #[test]
    fn a_running_app_keeps_its_home_when_another_is_chosen() {
        let defaults = TemporaryDefaults::new();
        Home::choose_root(Path::new("/Users/someone/First"), &defaults);
        let running = Home::chosen(&defaults);
        Home::choose_root(Path::new("/Users/someone/Second"), &defaults);
        assert_eq!(running.root(), Path::new("/Users/someone/First"));
        assert_eq!(Home::chosen(&defaults).root(), Path::new("/Users/someone/Second"), "the next launch");
    }
}
