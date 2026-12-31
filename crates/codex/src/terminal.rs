use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fs, io};

use simbi_core::{Home, Instructions, NoteFolder};
use toml_edit::Value;

use crate::app_server::{AppServer, AppServerError};
use crate::{Installation, trust};

/// What to run in a terminal to show Codex's own interface.
///
/// Codex is started directly, without a shell in between. It gets the environment Simbi
/// itself has, so not what the user's shell profile sets up. That is enough, because
/// Codex runs the agent's commands in the user's login shell anyway.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalLaunch {
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    /// Added to the environment Simbi has.
    pub environment: Vec<(OsString, OsString)>,
    pub directory: PathBuf,
}

impl TerminalLaunch {
    /// A new chat about `note`, or `None` when ChatGPT.app isn't installed. The agent
    /// may write anywhere in the notes folder and asks before it does more.
    ///
    /// This also tells Codex to trust the note's folder. It would ask the user
    /// otherwise, in every new note.
    pub fn chat(installation: &Installation, home: &Home, note: &NoteFolder) -> Option<Self> {
        let program = installation.binary()?;
        if let Err(error) = trust::trust(installation.codex_home(), note.path()) {
            tracing::error!("the chat will ask whether to trust the note's folder: {error}");
        }
        let arguments = [
            "-C".into(),
            note.path().into(),
            "--add-dir".into(),
            home.root().into(),
            "-c".into(),
            // Codex reads the value as TOML.
            format!("developer_instructions={}", Value::from(chat_context(home, note))).into(),
            "-s".into(),
            "workspace-write".into(),
            "-a".into(),
            "on-request".into(),
        ];
        Some(Self::new(installation, program, arguments, note.path()))
    }

    /// Shows `thread`, one of a job in `note`, as it goes on. The user can take part in
    /// it and stop its turns.
    ///
    /// Hold the thread of a one-off job for as long as the terminal is open, starting
    /// before this is called. See [`crate::ThreadHold`].
    pub async fn viewer(
        installation: &Installation,
        server: &AppServer,
        thread: &str,
        note: &NoteFolder,
    ) -> Result<Self, AppServerError> {
        // Codex refuses to show an archived thread. If it isn't archived this fails, and
        // any real problem shows in the terminal.
        _ = server.unarchive_thread(thread).await;
        let address = server.address().await?;
        let program = installation.binary().ok_or(AppServerError::NotInstalled)?;
        let arguments = ["--remote", &address, "resume", thread].map(OsString::from);
        Ok(Self::new(installation, program, arguments, note.path()))
    }

    fn new(
        installation: &Installation,
        program: PathBuf,
        arguments: impl IntoIterator<Item = OsString>,
        directory: &Path,
    ) -> Self {
        Self {
            program,
            arguments: arguments.into_iter().collect(),
            environment: vec![("CODEX_HOME".into(), installation.codex_home().into())],
            directory: directory.to_owned(),
        }
    }
}

/// What a chat is told about the note. It names the note's files but not what is in
/// them: the agent reads what it needs, and a long transcript doesn't fill up its
/// context before the first question.
fn chat_context(home: &Home, note: &NoteFolder) -> String {
    let path = note.path().strip_prefix(home.root()).unwrap_or(note.path());
    let files = files_in(note);
    let files = if files.is_empty() {
        "The note has no files yet.".to_owned()
    } else {
        format!("The note currently contains: `{}`.", files.join("`, `"))
    };
    Instructions::Chat.resolve(home, &[("note_path", &path.to_string_lossy()), ("files", &files)])
}

/// The files at the top of the note and in its `context/` and `files/`, sorted.
fn files_in(note: &NoteFolder) -> Vec<String> {
    let folders = [note.path().to_owned(), note.context_dir(), note.files_dir()];
    let mut files: Vec<String> = folders
        .iter()
        // A note without attachments has no such folders.
        .flat_map(|folder| visible_files(folder).unwrap_or_default())
        .map(|file| file.strip_prefix(note.path()).unwrap_or(&file).to_string_lossy().into_owned())
        .collect();
    files.sort();
    files
}

fn visible_files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = fs::read_dir(folder)?.filter_map(Result::ok);
    let files = entries.filter(|entry| {
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        !is_folder && !entry.file_name().to_string_lossy().starts_with('.')
    });
    Ok(files.map(|entry| entry.path()).collect())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;
    use toml_edit::DocumentMut;

    use super::*;
    use crate::testing::{FakeServer, TemporaryInstallation};

    /// `Work/Standup` in a notes folder, with these files.
    fn note_with(files: &[&str]) -> (TempDir, Home, NoteFolder) {
        let folder = tempfile::tempdir().unwrap();
        let note = NoteFolder::new(folder.path().join("Work/Standup"));
        fs::create_dir_all(note.path()).unwrap();
        for file in files {
            let path = note.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "text").unwrap();
        }
        let home = Home::new(folder.path());
        (folder, home, note)
    }

    #[test]
    fn a_chat_runs_codex_in_the_note_with_the_whole_notes_folder_writable() {
        let installation = TemporaryInstallation::empty();
        let (_folder, home, note) = note_with(&["note.md"]);
        assert_eq!(TerminalLaunch::chat(&installation, &home, &note), None, "ChatGPT.app isn't installed");

        installation.install("");
        let launch = TerminalLaunch::chat(&installation, &home, &note).unwrap();
        assert_eq!(launch.program, installation.binary().unwrap());
        assert_eq!(launch.directory, note.path());
        assert_eq!(launch.environment, [("CODEX_HOME".into(), installation.codex_home().into())]);
        let mut arguments = launch.arguments;
        let context = arguments.remove(5);
        assert_eq!(
            arguments,
            [
                OsString::from("-C"),
                note.path().into(),
                "--add-dir".into(),
                home.root().into(),
                "-c".into(),
                "-s".into(),
                "workspace-write".into(),
                "-a".into(),
                "on-request".into(),
            ]
        );
        let config: DocumentMut = context.to_str().unwrap().parse().unwrap();
        assert_eq!(config["developer_instructions"].as_str(), Some(chat_context(&home, &note).as_str()));
    }

    #[test]
    fn a_chat_does_not_ask_whether_to_trust_the_note() {
        let installation = TemporaryInstallation::empty();
        installation.install("");
        let (_folder, home, note) = note_with(&["note.md"]);
        TerminalLaunch::chat(&installation, &home, &note).unwrap();
        let config = fs::read_to_string(installation.codex_home().join("config.toml")).unwrap();
        assert!(config.contains(&format!("[projects.\"{}\"]", note.path().display())), "{config}");
    }

    #[test]
    fn instructions_reach_codex_exactly_as_the_user_wrote_them() {
        let installation = TemporaryInstallation::empty();
        installation.install("");
        let (_folder, home, note) = note_with(&[]);
        for text in ["42", "\"quoted\"", "two\nlines with 'quotes', \"\"\" and \\ é", "a = { b = 1 }"] {
            fs::write(Instructions::Chat.path(&home), text).unwrap();
            let launch = TerminalLaunch::chat(&installation, &home, &note).unwrap();
            let config: DocumentMut = launch.arguments[5].to_str().unwrap().parse().unwrap();
            assert_eq!(config["developer_instructions"].as_str(), Some(text));
        }
    }

    #[tokio::test]
    async fn a_viewer_attaches_to_the_thread_on_the_running_server() {
        let installation = TemporaryInstallation::empty();
        installation.install("");
        let note = NoteFolder::new("/tmp/Simbi/Note");
        let (server, fake) = FakeServer::start();
        // It wasn't archived.
        fake.refuse("thread/unarchive", 1);
        let launch = TerminalLaunch::viewer(&installation, &server, "019f0000-aaaa", &note).await.unwrap();
        assert_eq!(launch.program, installation.binary().unwrap());
        assert_eq!(launch.arguments, ["--remote", FakeServer::ADDRESS, "resume", "019f0000-aaaa"]);
        assert_eq!(launch.environment, [("CODEX_HOME".into(), installation.codex_home().into())]);
        assert_eq!(launch.directory, note.path());
        assert_eq!(fake.requests("thread/unarchive")[0]["threadId"], "019f0000-aaaa");
    }

    #[test]
    fn the_context_lists_the_notes_files_but_no_hidden_ones() {
        let (_folder, home, note) = note_with(&[
            "note.md",
            "transcript.vtt",
            ".DS_Store",
            ".simbi/state.json",
            "files/deck.pdf",
            "files/.DS_Store",
            "context/deck.pdf.md",
        ]);
        let context = chat_context(&home, &note);
        assert!(context.contains("Work/Standup"));
        assert!(
            context.contains(
                "The note currently contains: `context/deck.pdf.md`, `files/deck.pdf`, `note.md`, `transcript.vtt`."
            ),
            "{context}"
        );
    }

    #[test]
    fn the_users_own_chat_instructions_are_used() {
        let (_folder, home, note) = note_with(&["note.md"]);
        fs::write(Instructions::Chat.path(&home), "You are helping with `{{ note_path }}`. {{ files }}").unwrap();
        assert_eq!(
            chat_context(&home, &note),
            "You are helping with `Work/Standup`. The note currently contains: `note.md`."
        );
    }

    #[test]
    fn an_empty_note_says_so() {
        let (_folder, home, note) = note_with(&[]);
        let context = chat_context(&home, &note);
        assert!(context.contains("The note has no files yet."));
        assert!(!context.contains("currently contains"));
    }

    #[test]
    fn a_note_outside_the_notes_folder_is_named_by_its_full_path() {
        let (_folder, home, _) = note_with(&[]);
        assert!(chat_context(&home, &NoteFolder::new("/tmp/Elsewhere")).contains("/tmp/Elsewhere"));
    }
}
