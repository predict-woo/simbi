//! Helpers for this crate's tests. Everything lives in temporary folders.

use std::ops::Deref;

use tempfile::TempDir;

use crate::{Defaults, NoteFolder};

/// Defaults that vanish with the test. A suite with a plain name would leave a file
/// in `~/Library/Preferences` for good, so this one is named by a path.
pub struct TemporaryDefaults {
    defaults: Defaults,
    _folder: TempDir,
}

impl TemporaryDefaults {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let defaults = Defaults::suite(folder.path().join("defaults").to_str().unwrap()).unwrap();
        Self { defaults, _folder: folder }
    }
}

impl Deref for TemporaryDefaults {
    type Target = Defaults;

    fn deref(&self) -> &Defaults {
        &self.defaults
    }
}

/// An empty note in a temporary folder.
pub fn temporary_note() -> (TempDir, NoteFolder) {
    let folder = tempfile::tempdir().unwrap();
    let note = NoteFolder::new(folder.path());
    (folder, note)
}
