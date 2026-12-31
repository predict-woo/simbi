//! The app's log: a file to send along with a bug report, and the unified log for
//! Console and `log stream`.
//!
//! Anything in Simbi logs with the `tracing` macros, and the crate it is in names the
//! category. Dependencies are left out, so that they don't write to a file users pass on.
//! Tests log nowhere unless they install something: only the app calls [`init`].

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use jiff::Timestamp;
use oslog::OsLog;
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::fmt::FormatFields;
use tracing_subscriber::fmt::format::{DefaultFields, Writer};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::{Layer, Registry};

use crate::home::user_folder;

const SUBSYSTEM: &str = "app.getsimbi.mac";
const MAX_BYTES: u64 = 2_000_000;

/// Where the installed app keeps its log. Development builds use another file.
pub fn default_file() -> PathBuf {
    user_folder().join("Library/Logs/Simbi/Simbi.log")
}

/// Sends every message from here on to `file` and to the unified log. Call it once,
/// at launch.
pub fn init(file: &Path) {
    let layers = Registry::default().with(FileLog::new(file, MAX_BYTES)).with(UnifiedLog::default());
    tracing::subscriber::set_global_default(layers).expect("logging starts once");
}

/// The part of Simbi a message is from: `recording` for the crate `simbi-recording`, `app` for
/// `simbi` itself. `None` for a message that is not to be logged.
fn category<'a>(metadata: &Metadata<'a>) -> Option<&'a str> {
    let krate = metadata.target().split("::").next()?;
    let category = if krate == "simbi" { "app" } else { krate.strip_prefix("simbi_")? };
    (*metadata.level() <= Level::DEBUG).then_some(category)
}

/// The message, followed by any fields as `key=value`.
fn message(event: &Event<'_>) -> String {
    let mut message = String::new();
    // Writing to a string only fails if a value's own `Display` does. The rest of the
    // message is still worth keeping.
    _ = DefaultFields::new().format_fields(Writer::new(&mut message), event);
    message
}

/// Writes lines like `2025-08-17T03:06:40.000Z ERROR [recording] cut failed`.
struct FileLog(Mutex<RotatingFile>);

impl FileLog {
    fn new(path: &Path, max_bytes: u64) -> Self {
        Self(Mutex::new(RotatingFile { path: path.to_owned(), max_bytes, file: None }))
    }
}

impl<S: Subscriber> Layer<S> for FileLog {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let metadata = event.metadata();
        let Some(category) = category(metadata) else { return };
        let line = format!("{:.3} {} [{category}] {}\n", Timestamp::now(), metadata.level(), message(event));
        // A failing disk is nothing the log could report to itself.
        _ = self.0.lock().unwrap_or_else(PoisonError::into_inner).append(&line);
    }
}

/// A file that starts over before it grows past `max_bytes`. The full one is kept
/// as `<name>.1` until the next is full.
struct RotatingFile {
    path: PathBuf,
    max_bytes: u64,
    /// Opened by the first line, and again after a failure.
    file: Option<File>,
}

impl RotatingFile {
    fn append(&mut self, line: &str) -> io::Result<()> {
        let mut file = match self.file.take() {
            Some(file) => file,
            None => self.open()?,
        };
        if file.metadata()?.len() + line.len() as u64 > self.max_bytes {
            fs::rename(&self.path, self.path.with_added_extension("1"))?;
            file = self.open()?;
        }
        file.write_all(line.as_bytes())?;
        self.file = Some(file);
        Ok(())
    }

    fn open(&self) -> io::Result<File> {
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder)?;
        }
        OpenOptions::new().append(true).create(true).open(&self.path)
    }
}

/// One log per category, made for its first message.
#[derive(Default)]
struct UnifiedLog(Mutex<BTreeMap<String, OsLog>>);

impl<S: Subscriber> Layer<S> for UnifiedLog {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let metadata = event.metadata();
        let Some(category) = category(metadata) else { return };
        let level = match *metadata.level() {
            Level::ERROR | Level::WARN => oslog::Level::Error,
            Level::INFO => oslog::Level::Info,
            Level::DEBUG | Level::TRACE => oslog::Level::Debug,
        };
        let mut logs = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let log = logs.entry(category.to_owned()).or_insert_with(|| OsLog::new(SUBSYSTEM, category));
        log.with_level(level, &message(event));
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    /// Runs `body` with a log of its own and returns the folder it is in.
    fn logged(name: &str, max_bytes: u64, body: impl FnOnce()) -> TempDir {
        let folder = tempfile::tempdir().unwrap();
        log_to(&folder.path().join(name), max_bytes, body);
        folder
    }

    fn log_to(path: &Path, max_bytes: u64, body: impl FnOnce()) {
        tracing::subscriber::with_default(Registry::default().with(FileLog::new(path, max_bytes)), body);
    }

    fn read(folder: &TempDir, name: &str) -> String {
        fs::read_to_string(folder.path().join(name)).unwrap()
    }

    #[test]
    fn a_line_has_time_level_category_and_message() {
        let before = Timestamp::now();
        let folder =
            logged("Simbi.log", MAX_BYTES, || tracing::error!(target: "simbi_recording::cut", "saving failed"));
        let log = read(&folder, "Simbi.log");
        let (time, rest) = log.split_once(' ').unwrap();
        assert_eq!(rest, "ERROR [recording] saving failed\n");
        assert_eq!(time.len(), "2025-08-17T03:06:40.000Z".len());
        let time: Timestamp = time.parse().unwrap();
        assert!(before.as_millisecond() <= time.as_millisecond() && time <= Timestamp::now());
    }

    #[test]
    fn fields_follow_the_message() {
        let folder = logged("Simbi.log", MAX_BYTES, || {
            tracing::warn!(target: "simbi_core", cue = 7, error = %"disk full", "saving failed");
        });
        assert!(read(&folder, "Simbi.log").ends_with("WARN [core] saving failed cue=7 error=disk full\n"));
    }

    #[test]
    fn a_new_launch_goes_on_in_the_same_file() {
        let folder = logged("Simbi.log", MAX_BYTES, || tracing::info!(target: "simbi", "first launch"));
        log_to(&folder.path().join("Simbi.log"), MAX_BYTES, || tracing::info!(target: "simbi", "second launch"));
        let log = read(&folder, "Simbi.log");
        assert!(log.contains("first launch") && log.contains("second launch"));
    }

    #[test]
    fn missing_folders_are_created() {
        let folder = logged("nested/deeper/Simbi.log", MAX_BYTES, || tracing::warn!(target: "simbi_core", "hello"));
        assert!(read(&folder, "nested/deeper/Simbi.log").contains("WARN [core] hello"));
    }

    #[test]
    fn a_full_log_moves_aside_without_losing_a_line() {
        // Lines of about 65 bytes and room for 400: it fills up exactly once.
        let folder = logged("Simbi.log", 400, || {
            for n in 1..=10 {
                tracing::info!(target: "simbi", "line {n} padded to some length");
            }
        });
        let (old, current) = (read(&folder, "Simbi.log.1"), read(&folder, "Simbi.log"));
        let all = old + &current;
        assert_eq!(all.lines().count(), 10);
        assert!(all.lines().last().unwrap().contains("line 10"));
        assert!(current.len() < 400);
    }

    #[test]
    fn only_one_full_log_is_kept() {
        let folder = logged("Simbi.log", 120, || {
            for n in 1..=30 {
                tracing::info!(target: "simbi", "message number {n}");
            }
        });
        assert!(!read(&folder, "Simbi.log.1").contains("message number 1\n"));
        assert!(read(&folder, "Simbi.log").contains("message number 30"));
        let mut names: Vec<_> = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["Simbi.log", "Simbi.log.1"]);
    }

    #[test]
    fn only_simbis_own_crates_are_logged() {
        let folder = logged("Simbi.log", MAX_BYTES, || {
            tracing::error!(target: "simbi_recording", "cut failed");
            tracing::warn!(target: "simbi_codex::thread", "thread naming failed");
            tracing::error!(target: "hyper::client", "Authorization: secret");
            tracing::error!(target: "simbiosis", "also not ours");
            tracing::trace!(target: "simbi", "too much detail");
        });
        let log = read(&folder, "Simbi.log");
        assert!(log.contains("ERROR [recording] cut failed"));
        assert!(log.contains("WARN [codex] thread naming failed"));
        assert_eq!(log.lines().count(), 2);
    }

    #[test]
    fn the_installed_apps_log_is_where_console_looks() {
        assert!(default_file().ends_with("Library/Logs/Simbi/Simbi.log"));
    }
}
