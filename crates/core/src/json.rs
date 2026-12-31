//! How Simbi stores JSON: indented and with sorted keys, so that files diff well.
//!
//! `null` and a missing key mean the same thing, "the default". Reading ignores
//! nulls, writing leaves them out. Unknown keys are ignored.

use std::path::Path;
use std::{fs, io};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::file::{FileError, write_atomically};

pub fn from_slice<T: DeserializeOwned>(json: &[u8]) -> serde_json::Result<T> {
    let mut value = serde_json::from_slice(json)?;
    drop_nulls(&mut value);
    serde_json::from_value(value)
}

pub fn to_vec(value: &impl Serialize) -> serde_json::Result<Vec<u8>> {
    let mut value = serde_json::to_value(value)?;
    drop_nulls(&mut value);
    // Sorted already, unless some dependency turned on serde_json's `preserve_order`.
    value.sort_all_objects();
    serde_json::to_vec_pretty(&value)
}

/// What the file at `path` holds, or `None` when there is no file.
pub fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, FileError> {
    match fs::read(path) {
        Ok(json) => from_slice(&json).map(Some).map_err(|source| FileError::invalid(path, source)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(FileError::io(path, error)),
    }
}

/// Replaces the file at `path` in one step.
pub fn write(path: &Path, value: &impl Serialize) -> Result<(), FileError> {
    let json = to_vec(value).map_err(|source| FileError::invalid(path, source))?;
    write_atomically(path, json).map_err(|source| FileError::io(path, source))
}

fn drop_nulls(value: &mut Value) {
    match value {
        Value::Object(members) => {
            members.retain(|_, member| !member.is_null());
            members.values_mut().for_each(drop_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::WallClock;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Sample {
        zebra: u32,
        when: WallClock,
        apple: Option<u32>,
        missing: Option<u32>,
    }

    impl Default for Sample {
        fn default() -> Self {
            Self { zebra: 7, when: "1970-01-01T00:00:00Z".parse().unwrap(), apple: None, missing: None }
        }
    }

    #[test]
    fn files_are_indented_sorted_and_use_iso_8601_dates() {
        let json = to_vec(&Sample { zebra: 1, apple: Some(2), ..Sample::default() }).unwrap();
        assert_eq!(
            String::from_utf8(json).unwrap(),
            "{\n  \"apple\": 2,\n  \"when\": \"1970-01-01T00:00:00Z\",\n  \"zebra\": 1\n}"
        );
    }

    #[test]
    fn null_reads_as_a_missing_key() {
        assert_eq!(from_slice::<Sample>(br#"{"zebra": null, "apple": null}"#).unwrap(), Sample::default());
    }

    #[test]
    fn a_missing_file_is_not_an_error_but_a_broken_one_is() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("sample.json");
        assert_eq!(read::<Sample>(&path).unwrap(), None);
        fs::write(&path, "{").unwrap();
        assert!(matches!(read::<Sample>(&path), Err(FileError::Invalid { .. })));
    }
}
