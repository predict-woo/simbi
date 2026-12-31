//! ChatGPT and its Codex server, as the app sees them.

use gpui_kit::{App, Context, Task};
use simbi_codex::{AppServer, Installation, Model, SetupState};
use simbi_core::{CodexPreview, running_version};

use crate::follow::follow;

/// The connection to Codex, and how far the user got with setting it up.
///
/// There is one for the app. It changes when ChatGPT is installed or signed in to, and nothing
/// that needs Codex has to look at more than [`Codex::is_connected`].
pub struct Codex {
    installation: Installation,
    server: AppServer,
    models: Models,
    setup: SetupState,
    _changes: Task<()>,
}

enum Models {
    Unknown,
    Loading {
        _task: Task<()>,
    },
    /// Empty when Codex didn't answer.
    Loaded(Vec<Model>),
}

impl Codex {
    pub fn new(installation: Installation, preview: Option<CodexPreview>, cx: &mut Context<Self>) -> Self {
        let server = AppServer::new(installation.clone(), running_version().unwrap_or_else(|| "development".into()));
        Self::with_server(installation, server, preview, cx)
    }

    pub fn with_server(
        installation: Installation,
        server: AppServer,
        preview: Option<CodexPreview>,
        cx: &mut Context<Self>,
    ) -> Self {
        let states = SetupState::watch(installation.clone(), preview);
        let setup = *states.borrow();
        let changes = follow(
            states,
            |this: &mut Self, setup, cx| {
                if this.setup != setup {
                    this.setup = setup;
                    // Another account may have other models.
                    this.models = Models::Unknown;
                    cx.notify();
                }
            },
            cx,
        );
        Self { installation, server, models: Models::Unknown, setup, _changes: changes }
    }

    pub fn installation(&self) -> &Installation {
        &self.installation
    }

    pub fn server(&self) -> &AppServer {
        &self.server
    }

    pub fn setup(&self) -> SetupState {
        self.setup
    }

    pub fn is_connected(&self) -> bool {
        self.setup == SetupState::Connected
    }

    /// The models to choose from, or `None` while they aren't known. Call
    /// [`Codex::load_models`] first.
    pub fn models(&self) -> Option<&[Model]> {
        match &self.models {
            Models::Loaded(models) => Some(models),
            Models::Unknown | Models::Loading { .. } => None,
        }
    }

    /// Asks Codex for its models, unless they are known already or it can't answer.
    pub fn load_models(&mut self, cx: &mut Context<Self>) {
        let is_wanted = match &self.models {
            Models::Unknown => true,
            Models::Loading { .. } => false,
            Models::Loaded(models) => models.is_empty(),
        };
        if !is_wanted || !self.is_connected() {
            return;
        }
        let server = self.server.clone();
        let loading = cx.spawn(async move |this, cx| {
            let models = server.models().await;
            // The app is quitting if this is gone.
            _ = this.update(cx, |this, cx| {
                this.models = Models::Loaded(models);
                cx.notify();
            });
        });
        self.models = Models::Loading { _task: loading };
    }

    /// Does the one thing that brings the user closer to being connected.
    pub fn continue_setup(&self, cx: &App) {
        match self.setup {
            SetupState::NotInstalled => cx.open_url(Installation::DOWNLOAD_URL),
            SetupState::SignedOut | SetupState::Connected => cx.open_with_system(self.installation.app()),
        }
    }
}
