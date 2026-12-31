//! ChatGPT and its Codex server, as the app sees them.

use gpui_kit::{App, Context, Task};
use simbi_codex::{AppServer, Installation, Jobs, SetupState};
use simbi_core::{CodexPreview, Home};

/// The connection to Codex, and how far the user got with setting it up.
///
/// There is one for the app. It changes when ChatGPT is installed or signed in to, and nothing
/// that needs Codex has to look at more than [`Codex::is_connected`].
pub struct Codex {
    installation: Installation,
    server: AppServer,
    jobs: Jobs,
    setup: SetupState,
    _changes: Task<()>,
}

impl Codex {
    pub fn new(installation: Installation, home: Home, preview: Option<CodexPreview>, cx: &mut Context<Self>) -> Self {
        let server = AppServer::new(installation.clone(), env!("CARGO_PKG_VERSION"));
        Self::with_server(installation, server, home, preview, cx)
    }

    pub fn with_server(
        installation: Installation,
        server: AppServer,
        home: Home,
        preview: Option<CodexPreview>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut states = SetupState::watch(installation.clone(), preview);
        let setup = *states.borrow_and_update();
        let changes = cx.spawn(async move |this, cx| {
            while states.changed().await.is_ok() {
                let setup = *states.borrow_and_update();
                let shown = this.update(cx, |this, cx| {
                    this.setup = setup;
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        });
        let jobs = Jobs::new(server.clone(), home);
        Self { installation, server, jobs, setup, _changes: changes }
    }

    pub fn installation(&self) -> &Installation {
        &self.installation
    }

    pub fn server(&self) -> &AppServer {
        &self.server
    }

    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    pub fn setup(&self) -> SetupState {
        self.setup
    }

    pub fn is_connected(&self) -> bool {
        self.setup == SetupState::Connected
    }

    /// Does the one thing that brings the user closer to being connected.
    pub fn continue_setup(&self, cx: &App) {
        match self.setup {
            SetupState::NotInstalled => cx.open_url(Installation::DOWNLOAD_URL),
            SetupState::SignedOut | SetupState::Connected => cx.open_with_system(self.installation.app()),
        }
    }
}
