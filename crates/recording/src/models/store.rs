//! Models on disk: downloaded once, checked, and shared by all versions of Simbi.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tokio::io::AsyncWriteExt;
use tokio::task::spawn_blocking;
use tokio::time::sleep;

use super::bundle::{Bundle, ModelFile};

/// Written last into an install. Its date is that of the last use.
const MARKER: &str = ".simbi-verified";
const STAGING: &str = ".staging-";
const LOCK: &str = ".install.lock";

/// Other revisions are removed once nobody has used them for so long.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// A connection that delivers nothing for so long is dropped and made again.
const STALLED: Duration = Duration::from_secs(30);

/// Where models are kept.
#[derive(Clone, Debug)]
pub struct ModelStore {
    root: PathBuf,
    /// Folders in which another program may have put the same files.
    elsewhere: Vec<PathBuf>,
    /// Between attempts to download one file.
    pauses: [Duration; 2],
    client: reqwest::Client,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum StoreError {
    #[error("downloading {path} failed: {source}")]
    Download { path: String, source: reqwest::Error },
    #[error("{path} isn't the expected file")]
    WrongFile { path: String },
    #[error("saving a model failed: {0}")]
    Disk(#[from] io::Error),
}

impl ModelStore {
    /// `~/Library/Application Support/Simbi/Models`. The voice detector may also be
    /// where FluidAudio put it for older versions of Simbi.
    pub fn standard() -> Self {
        let support = std::env::home_dir().unwrap_or_default().join("Library/Application Support");
        let mut store = Self::new(support.join("Simbi/Models"));
        store.elsewhere.push(support.join("FluidAudio/Models/silero-vad"));
        store
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        let client = reqwest::Client::builder().connect_timeout(STALLED).read_timeout(STALLED).build();
        Self {
            root: root.into(),
            elsewhere: Vec::new(),
            pauses: [Duration::from_secs(1), Duration::from_secs(4)],
            client: client.expect("the settings of the client are valid"),
        }
    }

    /// The folder of an installed bundle, after downloading what is missing. `report`
    /// gets the number of bytes that are there.
    ///
    /// The folder appears only when it is complete and every file was checked. A
    /// download that was interrupted, even by a quit, goes on where it stopped.
    pub(super) async fn install(&self, bundle: &Bundle, report: impl Fn(u64)) -> Result<PathBuf, StoreError> {
        let folder = self.root.join(bundle.folder_name());
        if !is_installed(bundle, &folder) {
            fs::create_dir_all(&self.root)?;
            let _lock = self.lock().await?;
            // Another process may have installed it meanwhile.
            if !is_installed(bundle, &folder) {
                self.download(bundle, &folder, &report).await?;
            }
        }
        report(bundle.size());
        mark_used(&folder);
        self.remove_unused(bundle);
        Ok(folder)
    }

    /// Keeps other processes from installing at the same time. macOS releases the lock
    /// when its holder dies.
    async fn lock(&self) -> io::Result<File> {
        let file = File::options().create(true).truncate(false).write(true).open(self.root.join(LOCK))?;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) => sleep(self.pauses[0]).await,
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
    }

    async fn download(&self, bundle: &Bundle, folder: &Path, report: &impl Fn(u64)) -> Result<(), StoreError> {
        let staging = self.root.join(format!("{STAGING}{}", bundle.folder_name()));
        let mut done = 0;
        for file in &bundle.files {
            let path = staging.join(&file.path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            self.fetch(bundle, file, &path, &|bytes| report(done + bytes)).await?;
            done += file.size;
        }
        File::create(staging.join(MARKER))?;
        if folder.exists() {
            fs::remove_dir_all(folder)?;
        }
        fs::rename(staging, folder)?;
        Ok(())
    }

    async fn fetch(
        &self,
        bundle: &Bundle,
        file: &ModelFile,
        path: &Path,
        report: &impl Fn(u64),
    ) -> Result<(), StoreError> {
        for elsewhere in self.elsewhere.iter().map(|folder| folder.join(&file.path)) {
            if file.has_size(&elsewhere) && checked(file, &elsewhere).await? {
                fs::copy(&elsewhere, path)?;
            }
        }
        let url = format!("{}/{}", bundle.url, file.path);
        let mut pauses = self.pauses.iter();
        loop {
            let error = match self.fetch_rest(&url, file, path, report).await {
                Ok(()) => return Ok(()),
                // Trying again doesn't make room on the disk.
                Err(error @ StoreError::Disk(_)) => return Err(error),
                Err(error) => error,
            };
            tracing::warn!("getting a model failed: {error}");
            let Some(pause) = pauses.next() else { return Err(error) };
            sleep(*pause).await;
        }
    }

    /// Downloads what `path` doesn't hold yet and checks the result.
    async fn fetch_rest(
        &self,
        url: &str,
        file: &ModelFile,
        path: &Path,
        report: &impl Fn(u64),
    ) -> Result<(), StoreError> {
        let failed = |source| StoreError::Download { path: file.path.clone(), source };
        let mut output = tokio::fs::File::options().create(true).append(true).open(path).await?;
        let mut length = output.metadata().await?.len();
        if length < file.size {
            let mut request = self.client.get(url);
            if length > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={length}-"));
            }
            let mut response = request.send().await.and_then(reqwest::Response::error_for_status).map_err(failed)?;
            if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                // The server sends the file from its start.
                output.set_len(0).await?;
                length = 0;
            }
            while let Some(bytes) = response.chunk().await.map_err(failed)? {
                output.write_all(&bytes).await?;
                length += bytes.len() as u64;
                report(length.min(file.size));
            }
            output.flush().await?;
        }
        if !checked(file, path).await? {
            // Nothing of it can be trusted.
            fs::remove_file(path)?;
            return Err(StoreError::WrongFile { path: file.path.clone() });
        }
        Ok(())
    }

    fn remove_unused(&self, bundle: &Bundle) {
        let (family, current) = (format!("{}-", bundle.family), bundle.folder_name());
        for folder in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let name = folder.file_name().to_string_lossy().into_owned();
            let revision = name.strip_prefix(STAGING).unwrap_or(&name);
            if revision.starts_with(&family) && revision != current && is_unused(&folder.path()) {
                tracing::info!("removing {name}, a model that is no longer used");
                if let Err(error) = fs::remove_dir_all(folder.path()) {
                    tracing::warn!("removing {name} failed: {error}");
                }
            }
        }
    }
}

/// Reads the whole file, away from tokio's threads.
async fn checked(file: &ModelFile, path: &Path) -> io::Result<bool> {
    let (file, path) = (file.clone(), path.to_owned());
    spawn_blocking(move || file.matches(&path)).await.unwrap_or_else(|panic| Err(io::Error::other(panic)))
}

/// Looks at sizes only. The contents were checked before the folder got its name.
fn is_installed(bundle: &Bundle, folder: &Path) -> bool {
    folder.join(MARKER).exists() && bundle.files.iter().all(|file| file.has_size(&folder.join(&file.path)))
}

fn mark_used(folder: &Path) {
    let marker = File::options().write(true).open(folder.join(MARKER));
    if let Err(error) = marker.and_then(|marker| marker.set_modified(SystemTime::now())) {
        tracing::warn!("a model's last use can't be saved: {error}");
    }
}

fn is_unused(folder: &Path) -> bool {
    let date = |path: &Path| path.metadata().and_then(|metadata| metadata.modified()).ok();
    let last_use = date(&folder.join(MARKER)).or_else(|| date(folder));
    last_use.and_then(|last_use| last_use.elapsed().ok()).is_some_and(|age| age > UNUSED)
}

#[cfg(test)]
mod tests;
