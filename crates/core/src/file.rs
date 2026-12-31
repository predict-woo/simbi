use std::ffi::CString;
use std::fs::{self, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Why one of Simbi's own files could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    /// The file is there but is not what it should be, for example after a typo
    /// in a hand edit.
    #[error("{}: {source}", path.display())]
    Invalid { path: PathBuf, source: serde_json::Error },
}

impl FileError {
    pub(crate) fn io(path: &Path, source: io::Error) -> Self {
        Self::Io { path: path.to_owned(), source }
    }

    pub(crate) fn invalid(path: &Path, source: serde_json::Error) -> Self {
        Self::Invalid { path: path.to_owned(), source }
    }
}

/// Replaces the file at `path` in one step, so that nobody ever reads half of it.
/// A file that was there passes on its permissions. Its folder must exist.
pub fn write_atomically(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // What any new file gets: the process's umask takes away from it.
    let mut file = tempfile::Builder::new().permissions(Permissions::from_mode(0o666)).tempfile_in(folder)?;
    file.write_all(contents.as_ref())?;
    if let Ok(existing) = fs::metadata(path) {
        file.as_file().set_permissions(existing.permissions())?;
    }
    file.persist(path)?;
    Ok(())
}

/// Renames an item, unless there is something at `to` already
/// ([`AlreadyExists`](io::ErrorKind::AlreadyExists)).
pub(crate) fn rename_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    let [from_c, to_c] = [from, to].map(|path| CString::new(path.as_os_str().as_bytes()));
    // SAFETY: both are strings that end with a zero, and live until the call returns.
    let result = unsafe { libc::renamex_np(from_c?.as_ptr(), to_c?.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::ENOTSUP) {
        return Err(error);
    }
    // Some network and USB drives can't do it in one step.
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn an_atomic_write_replaces_the_contents_and_keeps_the_permissions() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.json");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();

        write_atomically(&path, "new").unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(mode(&path), 0o640);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1, "no temporary file is left");
    }

    #[test]
    fn a_rename_never_replaces_anything() {
        let folder = tempfile::tempdir().unwrap();
        let [from, taken, free] = ["from", "taken", "free"].map(|name| folder.path().join(name));
        fs::write(&from, "new").unwrap();
        fs::write(&taken, "old").unwrap();
        assert_eq!(rename_without_replacing(&from, &taken).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&taken).unwrap(), "old");
        rename_without_replacing(&from, &free).unwrap();
        assert_eq!(fs::read_to_string(&free).unwrap(), "new");
        assert!(!from.exists());
    }

    #[test]
    fn a_new_file_gets_the_same_permissions_as_any_other() {
        let folder = tempfile::tempdir().unwrap();
        let [ours, plain] = ["ours", "plain"].map(|name| folder.path().join(name));
        write_atomically(&ours, "").unwrap();
        fs::write(&plain, "").unwrap();
        assert_eq!(mode(&ours), mode(&plain));
    }

    #[test]
    fn a_missing_folder_is_not_brought_back() {
        let folder = tempfile::tempdir().unwrap();
        let gone = folder.path().join("Renamed note");
        assert!(write_atomically(&gone.join("note.md"), "text").is_err());
        assert!(!gone.exists());
    }
}
