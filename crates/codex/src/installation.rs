use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Where ChatGPT.app and its sign-in are.
///
/// It only holds the places. What is there is looked up on every use, because ChatGPT
/// can be installed, updated or signed in to while Simbi runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    app: PathBuf,
    codex_home: PathBuf,
}

/// What a request to ChatGPT's backend needs to carry. It has no `Debug`, so that the
/// token can't end up in a log.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Credentials {
    pub access_token: String,
    pub account_id: String,
}

/// The part of `auth.json` that matters here.
#[derive(Deserialize)]
struct AuthFile {
    auth_mode: Option<String>,
    tokens: Option<Tokens>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: Option<String>,
    account_id: Option<String>,
}

impl Installation {
    /// Where "Get ChatGPT" sends the user.
    pub const DOWNLOAD_URL: &str = "https://chatgpt.com/download";

    /// `/Applications/ChatGPT.app`, and `~/.codex` unless `CODEX_HOME` says otherwise, as
    /// Codex itself does it.
    pub fn standard() -> Self {
        let codex_home = env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| env::home_dir().expect("every macOS user has a home folder").join(".codex"));
        Self::new("/Applications/ChatGPT.app", codex_home)
    }

    pub fn new(app: impl Into<PathBuf>, codex_home: impl Into<PathBuf>) -> Self {
        Self { app: app.into(), codex_home: codex_home.into() }
    }

    /// ChatGPT.app itself, to open it for signing in.
    pub fn app(&self) -> &Path {
        &self.app
    }

    /// Codex keeps its sign-in, settings and threads here. The bundled binary has to
    /// be told with `CODEX_HOME`: by itself it uses a private folder, where ChatGPT
    /// neither signs in nor sees any threads.
    pub(crate) fn codex_home(&self) -> &Path {
        &self.codex_home
    }

    /// The `codex` binary that comes with ChatGPT.app, if it is installed.
    pub(crate) fn binary(&self) -> Option<PathBuf> {
        self.binary_places().into_iter().find(|path| is_executable(path))
    }

    /// Where versions of ChatGPT.app have the binary, the newest layout first.
    pub(crate) fn binary_places(&self) -> [PathBuf; 2] {
        let resources = self.app.join("Contents/Resources");
        [resources.join("codex-cli/CodexCLI.app/Contents/MacOS/codex"), resources.join("codex")]
    }

    /// The ChatGPT sign-in, or `None` when there is none. An API key doesn't count:
    /// transcription needs a ChatGPT account.
    pub(crate) fn credentials(&self) -> Option<Credentials> {
        let file: AuthFile = serde_json::from_slice(&fs::read(self.codex_home.join("auth.json")).ok()?).ok()?;
        let tokens = file.tokens.filter(|_| file.auth_mode.as_deref() == Some("chatgpt"))?;
        Some(Credentials { access_token: tokens.access_token?, account_id: tokens.account_id? })
    }
}

pub(crate) fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TemporaryInstallation;

    #[test]
    fn the_standard_installation_is_the_app_and_the_users_codex_folder() {
        let standard = Installation::standard();
        assert_eq!(standard.app(), Path::new("/Applications/ChatGPT.app"));
        assert!(standard.codex_home().ends_with(".codex"));
        assert!(standard.codex_home().is_absolute());
    }

    #[test]
    fn a_missing_installation_is_reported_not_fatal() {
        let missing = Installation::new("/nonexistent/ChatGPT.app", "/nonexistent/.codex");
        assert_eq!(missing.binary(), None);
        assert!(missing.credentials().is_none());
    }

    #[test]
    fn the_binary_is_found_in_both_layouts_even_when_the_app_updates_itself() {
        // One value throughout: ChatGPT can appear or update while Simbi runs.
        let installation = TemporaryInstallation::empty();
        let [nested, legacy] = installation.binary_places();
        assert_eq!(installation.binary(), None);

        installation.add_binary(&legacy, "");
        assert_eq!(installation.binary().as_ref(), Some(&legacy));
        installation.add_binary(&nested, "");
        assert_eq!(installation.binary().as_ref(), Some(&nested));
        fs::remove_file(legacy).unwrap();
        assert_eq!(installation.binary().as_ref(), Some(&nested));

        fs::set_permissions(&nested, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(installation.binary(), None, "it must be executable");
    }

    #[test]
    fn a_chatgpt_sign_in_gives_credentials() {
        let installation = TemporaryInstallation::empty();
        installation
            .write_auth(r#"{"auth_mode": "chatgpt", "tokens": {"access_token": "tok-123", "account_id": "acct-456"}}"#);
        let credentials = installation.credentials().unwrap();
        assert_eq!(credentials.access_token, "tok-123");
        assert_eq!(credentials.account_id, "acct-456");
    }

    #[test]
    fn other_sign_ins_and_broken_files_give_no_credentials() {
        let installation = TemporaryInstallation::empty();
        for auth in [
            r#"{"auth_mode": "apikey", "OPENAI_API_KEY": "sk-x"}"#,
            r#"{"auth_mode": "apikey", "tokens": {"access_token": "t", "account_id": "a"}}"#,
            r#"{"auth_mode": "chatgpt", "tokens": {}}"#,
            r#"{"auth_mode": "chatgpt", "tokens": null}"#,
            // Half written.
            r#"{"auth_mode": "chat"#,
            "",
        ] {
            installation.write_auth(auth);
            assert!(installation.credentials().is_none(), "{auth}");
        }
    }
}
