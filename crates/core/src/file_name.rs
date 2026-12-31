use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

/// The name of a file or folder, for comparing, storing and showing.
///
/// `é` and `한` each have two encodings, composed and decomposed. The disk treats
/// both as the same name but hands back whichever one an item was created with,
/// and macOS apps create decomposed ones. Comparing the raw text of a listing with
/// a stored name would miss such items, so a `FileName` is always composed.
///
/// It is not for opening files: paths keep the disk's own spelling.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct FileName(String);

impl FileName {
    pub fn new(name: &str) -> Self {
        Self(name.nfc().collect())
    }

    /// The last component of `path`; empty for `/`.
    pub fn of(path: &Path) -> Self {
        Self::new(&path.file_name().unwrap_or_default().to_string_lossy())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for FileName {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

impl From<String> for FileName {
    fn from(name: String) -> Self {
        Self::new(&name)
    }
}

impl AsRef<str> for FileName {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq<str> for FileName {
    fn eq(&self, other: &str) -> bool {
        self.0.chars().eq(other.nfc())
    }
}

impl PartialEq<&str> for FileName {
    fn eq(&self, other: &&str) -> bool {
        *self == **other
    }
}

impl fmt::Display for FileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPOSED: &str = "회의 é";
    const DECOMPOSED: &str = "\u{1112}\u{116c}\u{110b}\u{1174} e\u{301}";

    #[test]
    fn both_encodings_of_a_name_are_equal() {
        assert_ne!(COMPOSED, DECOMPOSED);
        assert_eq!(FileName::new(COMPOSED), FileName::new(DECOMPOSED));
        assert_eq!(FileName::new(COMPOSED), DECOMPOSED);
        assert_eq!(FileName::of(&Path::new("/Notes").join(DECOMPOSED)), COMPOSED);
    }

    #[test]
    fn stored_names_are_composed_when_read() {
        let json = serde_json::to_string(DECOMPOSED).unwrap();
        assert_eq!(serde_json::from_str::<FileName>(&json).unwrap().as_str(), COMPOSED);
    }
}
