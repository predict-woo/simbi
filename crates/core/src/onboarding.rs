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
    /// Stores the choice of folder, sets the folder up and adds the models to its
    /// settings. Call [`mark_completed`] once this has worked.
    pub fn apply(&self, defaults: &Defaults) -> Result<Home, FileError> {
        Home::choose_root(&self.root, defaults);
        let home = Home::new(&self.root);
        home.bootstrap()?;
        Settings { models: self.models.clone(), ..Settings::current(&home) }.save(&home)?;
        Ok(home)
    }
}

#[cfg(test)]
mod tests {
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
}
