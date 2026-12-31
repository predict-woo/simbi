//! Codex asks "Do you trust the contents of this directory?" for every folder it is
//! started in for the first time. A note is a folder the user just made in Simbi, so
//! Simbi answers for them.

use std::path::{Path, PathBuf};
use std::{fs, io};

use simbi_core::write_atomically;
use toml_edit::{DocumentMut, Item, Table, value};

#[derive(Debug, thiserror::Error)]
pub enum TrustError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Invalid(#[from] toml_edit::TomlError),
    #[error("`projects` is not a table")]
    NoTable,
}

/// Writes the answer Codex itself would write to its `config.toml`. Trust doesn't
/// extend to folders inside a trusted one, so every note needs an entry of its own.
///
/// An existing entry is left as it is, even one that says "untrusted", and so is a file
/// that can't be read.
pub fn trust(codex_home: &Path, folder: &Path) -> Result<(), TrustError> {
    if !codex_home.is_dir() {
        // Codex was never used here.
        return Ok(());
    }
    let config = real_path(codex_home.join("config.toml"))?;
    let mut document: DocumentMut = match fs::read_to_string(&config) {
        Ok(text) => text.parse()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => DocumentMut::new(),
        Err(error) => return Err(error.into()),
    };

    let mut projects = Table::new();
    projects.set_implicit(true);
    let projects = document.entry("projects").or_insert(Item::Table(projects));
    let projects = projects.as_table_like_mut().ok_or(TrustError::NoTable)?;
    let folder = folder.to_string_lossy();
    if projects.contains_key(&folder) {
        return Ok(());
    }
    projects.insert(&folder, Item::Table(Table::from_iter([("trust_level", value("trusted"))])));
    Ok(write_atomically(&config, document.to_string())?)
}

/// Some keep their config elsewhere and link to it. Replacing the link would cut it off
/// from the real file.
fn real_path(path: PathBuf) -> io::Result<PathBuf> {
    if path.is_symlink() { fs::canonicalize(path) } else { Ok(path) }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use tempfile::TempDir;

    use super::*;

    const NOTE: &str = "/tmp/Simbi/My Note";

    /// A Codex folder, with this `config.toml` if any.
    fn codex_home(config: Option<&str>) -> (TempDir, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("config.toml");
        if let Some(config) = config {
            fs::write(&path, config).unwrap();
        }
        (home, path)
    }

    fn trust_level(config: &Path, folder: &str) -> Option<String> {
        let document: DocumentMut = fs::read_to_string(config).unwrap().parse().unwrap();
        Some(document.get("projects")?.get(folder)?.get("trust_level")?.as_str()?.to_owned())
    }

    #[test]
    fn a_folder_is_added_the_way_codex_writes_it() {
        let (home, config) = codex_home(None);
        trust(home.path(), Path::new(NOTE)).unwrap();
        assert_eq!(
            fs::read_to_string(config).unwrap(),
            "[projects.\"/tmp/Simbi/My Note\"]\ntrust_level = \"trusted\"\n"
        );
    }

    #[test]
    fn everything_else_in_the_file_stays_as_it_is() {
        let existing =
            "# mine\nmodel   =  'gpt-5' # fast\n\n[projects.\"/other\"]\ntrust_level = \"trusted\"\n\n[tools]\nx = 1\n";
        let (home, config) = codex_home(Some(existing));
        trust(home.path(), Path::new(NOTE)).unwrap();
        assert_eq!(trust_level(&config, NOTE).as_deref(), Some("trusted"));
        let added = "\n[projects.\"/tmp/Simbi/My Note\"]\ntrust_level = \"trusted\"\n";
        assert_eq!(fs::read_to_string(config).unwrap().replace(added, ""), existing);
    }

    #[test]
    fn a_file_without_a_final_line_break_is_fine() {
        let (home, config) = codex_home(Some("model = \"gpt-5\""));
        trust(home.path(), Path::new(NOTE)).unwrap();
        assert!(fs::read_to_string(&config).unwrap().starts_with("model = \"gpt-5\"\n"));
        assert_eq!(trust_level(&config, NOTE).as_deref(), Some("trusted"));
    }

    #[test]
    fn a_second_call_changes_nothing() {
        let (home, config) = codex_home(None);
        trust(home.path(), Path::new(NOTE)).unwrap();
        let first = fs::read_to_string(&config).unwrap();
        trust(home.path(), Path::new(NOTE)).unwrap();
        assert_eq!(fs::read_to_string(config).unwrap(), first);
    }

    #[test]
    fn a_folder_the_user_does_not_trust_stays_untrusted_however_it_is_written() {
        for existing in [
            "[projects.\"/tmp/Simbi/My Note\"]\ntrust_level = \"untrusted\"\n",
            "[projects]\n'/tmp/Simbi/My Note' = { trust_level = 'untrusted' }\n",
            "projects = { \"/tmp/Simbi/My Note\" = { trust_level = \"untrusted\" } }\n",
        ] {
            let (home, config) = codex_home(Some(existing));
            trust(home.path(), Path::new(NOTE)).unwrap();
            assert_eq!(fs::read_to_string(config).unwrap(), existing);
        }
    }

    #[test]
    fn a_path_that_is_only_mentioned_does_not_count_as_an_entry() {
        let (home, config) = codex_home(Some("writable_roots = [\"/tmp/Simbi/My Note\"]\n"));
        trust(home.path(), Path::new(NOTE)).unwrap();
        assert_eq!(trust_level(&config, NOTE).as_deref(), Some("trusted"));
    }

    #[test]
    fn a_note_name_can_hold_quotes_and_backslashes() {
        let (home, config) = codex_home(None);
        let names = [r#"/tmp/Simbi/My "cool" Note"#, r"/tmp/Simbi/a\b", r#"/tmp/Simbi/it's "it"\"#, "/tmp/회의 é"];
        for name in names {
            trust(home.path(), Path::new(name)).unwrap();
        }
        for name in names {
            assert_eq!(trust_level(&config, name).as_deref(), Some("trusted"), "{name}");
        }
    }

    #[test]
    fn a_linked_config_stays_a_link_and_the_file_behind_it_gets_the_entry() {
        let (home, config) = codex_home(None);
        let dotfiles = home.path().join("dotfiles.toml");
        fs::write(&dotfiles, "model = \"gpt-5\"\n").unwrap();
        symlink(&dotfiles, &config).unwrap();
        trust(home.path(), Path::new(NOTE)).unwrap();
        assert_eq!(fs::read_link(&config).unwrap(), dotfiles);
        assert!(fs::read_to_string(&dotfiles).unwrap().starts_with("model = \"gpt-5\"\n"));
        assert_eq!(trust_level(&dotfiles, NOTE).as_deref(), Some("trusted"));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_alone() {
        for broken in [&b"# \xE9\n"[..], b"model = ", b"a = 1\na = 2\n", b"projects = 1\n"] {
            let (home, config) = codex_home(None);
            fs::write(&config, broken).unwrap();
            assert!(trust(home.path(), Path::new(NOTE)).is_err());
            assert_eq!(fs::read(config).unwrap(), broken);
        }
        let (home, config) = codex_home(None);
        symlink(home.path().join("gone.toml"), &config).unwrap();
        assert!(trust(home.path(), Path::new(NOTE)).is_err());
        assert!(config.is_symlink());
    }

    #[test]
    fn without_a_codex_folder_nothing_is_written() {
        let parent = tempfile::tempdir().unwrap();
        let home = parent.path().join(".codex");
        trust(&home, Path::new(NOTE)).unwrap();
        assert!(!home.exists());
    }
}
