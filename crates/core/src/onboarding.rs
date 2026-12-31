//! What the first-run setup leaves behind.

use std::path::PathBuf;

use crate::{Defaults, FileError, Home, ModelChoices, Settings};

/// Raise it to show the setup again after a change that needs it.
const VERSION: i64 = 1;
const COMPLETED_VERSION_KEY: &str = "onboardingCompletedVersion";

pub fn is_needed(defaults: &Defaults) -> bool {
    defaults.integer(COMPLETED_VERSION_KEY) < VERSION
}

pub fn mark_completed(defaults: &Defaults) {
    defaults.set_integer(COMPLETED_VERSION_KEY, VERSION);
}

/// What the user picked so far. Nothing is stored before [`Draft::apply`], so
/// quitting halfway leaves no trace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub root: PathBuf,
    pub models: ModelChoices,
}

impl Draft {
    /// Sets the folder up, adds the models to its settings and stores the choice of folder.
    /// Call [`mark_completed`] once this has worked.
    pub fn apply(&self, defaults: &Defaults) -> Result<Home, FileError> {
        let home = Home::new(&self.root);
        home.bootstrap()?;
        Settings::update(&home, |settings| settings.models = self.models.clone())?;
        Home::choose_root(&self.root, defaults);
        Ok(home)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::testing::TemporaryDefaults;

    #[test]
    fn setup_is_needed_until_it_is_completed() {
        let defaults = TemporaryDefaults::new();
        assert!(is_needed(&defaults));
        mark_completed(&defaults);
        assert!(!is_needed(&defaults));
        assert_eq!(defaults.integer("onboardingCompletedVersion"), VERSION);
    }

    #[test]
    fn a_setup_from_an_older_version_does_not_count() {
        let defaults = TemporaryDefaults::new();
        defaults.set_integer(COMPLETED_VERSION_KEY, VERSION - 1);
        assert!(is_needed(&defaults));
    }

    #[test]
    fn applying_sets_up_the_chosen_folder_and_its_models() {
        let defaults = TemporaryDefaults::new();
        let folder = tempfile::tempdir().unwrap();
        let mut draft = Draft { root: folder.path().join("Notes"), models: ModelChoices::default() };
        draft.models.fixer.model = Some("gpt-5.2-codex".into());
        draft.models.summary.effort = Some("high".into());

        let home = draft.apply(&defaults).unwrap();

        assert_eq!(Home::custom_root(&defaults), Some(draft.root.clone()));
        let saved = Settings::load(&home).unwrap();
        assert_eq!(saved, Some(Settings { models: draft.models, ..Settings::default() }));
    }
    #[test]
    fn settings_that_cannot_be_read_are_left_alone() {
        let defaults = TemporaryDefaults::new();
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path());
        home.bootstrap().unwrap();
        fs::write(home.settings_file(), "{ \"fixerModel\": \"mine\", }").unwrap();
        let draft = Draft { root: folder.path().into(), models: ModelChoices::default() };

        draft.apply(&defaults).unwrap_err();

        assert!(fs::read_to_string(home.settings_file()).unwrap().contains("mine"));
        assert_eq!(Home::custom_root(&defaults), None);
    }
}
