//! The client of `codex app-server`, which speaks JSON-RPC over a local websocket.

mod connection;
mod event;
mod message;
mod orphans;
mod process;
mod supervisor;
#[cfg(test)]
mod tests;

use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};

use crate::Installation;
pub use event::ServerEvent;
use supervisor::Supervisor;

/// The one `codex app-server` that all of Simbi's jobs share. Clones are cheap and
/// talk to the same server.
///
/// It is started by the first request, and again by the next request after it died or
/// the user switched accounts.
#[derive(Clone, Debug)]
pub struct AppServer {
    commands: mpsc::UnboundedSender<Command>,
    runtime: Handle,
}

/// Why Codex didn't do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AppServerError {
    #[error("ChatGPT.app isn't installed")]
    NotInstalled,
    #[error("ChatGPT.app isn't signed in")]
    SignedOut,
    #[error("the Codex server didn't start: {0}")]
    NotStarted(String),
    /// The server went away before it answered. The next request starts a new one.
    #[error("the Codex server quit")]
    ConnectionLost,
    #[error("Codex refused {method}: {message}")]
    Refused { method: &'static str, message: String },
    #[error("Codex didn't answer {method}")]
    TimedOut { method: &'static str },
    #[error("Codex gave an unexpected answer to {method}")]
    UnexpectedAnswer { method: &'static str },
}

impl AppServerError {
    /// Whether Codex may be doing what it was asked all the same.
    pub(crate) fn is_undecided(&self) -> bool {
        matches!(self, Self::TimedOut { .. } | Self::UnexpectedAnswer { .. })
    }
}

/// Keeps a one-off thread from being archived while a job works in it or a viewer
/// terminal shows it. It is archived when its last hold is dropped.
///
/// A thread that is to stay open, like a note's fixer, is never held.
#[must_use = "the thread is archived as soon as this is dropped"]
#[derive(Debug)]
pub struct ThreadHold {
    server: AppServer,
    thread: String,
}

/// What an [`AppServer`] asks of the task behind it.
#[derive(Debug)]
pub(crate) enum Command {
    Call(Call),
    Subscribe(mpsc::UnboundedSender<ServerEvent>),
    Hold(String),
    Release(String),
}

/// What needs a running server.
#[derive(Debug)]
pub(crate) enum Call {
    Request(Request),
    Address(oneshot::Sender<Result<String, AppServerError>>),
}

#[derive(Debug)]
pub(crate) struct Request {
    pub method: &'static str,
    pub params: Value,
    pub reply: oneshot::Sender<Result<Box<RawValue>, AppServerError>>,
}

impl AppServer {
    /// `version` is Simbi's own, for introducing itself. Has to be called on a tokio
    /// runtime.
    pub fn new(installation: Installation, version: impl Into<String>) -> Self {
        orphans::end_servers_at_exit(&installation);
        let (server, commands) = Self::unconnected();
        tokio::spawn(Supervisor::new(installation, version.into(), commands).run());
        server
    }

    /// A handle, and what it asks for. Has to be called on a tokio runtime.
    pub(crate) fn unconnected() -> (Self, mpsc::UnboundedReceiver<Command>) {
        let (commands, receiver) = mpsc::unbounded_channel();
        (Self { commands, runtime: Handle::current() }, receiver)
    }

    /// For what has to be finished after its owner is gone, on whatever thread that was.
    pub(crate) fn runtime(&self) -> &Handle {
        &self.runtime
    }

    /// Everything that happens from now on, in the order it happens. It doesn't start
    /// the server.
    pub fn events(&self) -> mpsc::UnboundedReceiver<ServerEvent> {
        let (subscriber, events) = mpsc::unbounded_channel();
        self.command(Command::Subscribe(subscriber));
        events
    }

    /// See [`ThreadHold`].
    pub fn hold(&self, thread: impl Into<String>) -> ThreadHold {
        let thread = thread.into();
        self.command(Command::Hold(thread.clone()));
        ThreadHold { server: self.clone(), thread }
    }

    /// Has Codex renew the access token in `auth.json`. The file and the refresh token
    /// in it are Codex's own, and nothing else may write them.
    pub(crate) async fn refresh_credentials(&self) -> Result<(), AppServerError> {
        self.tell("account/read", json!({"refreshToken": true})).await
    }

    /// Where other clients can connect to the same server.
    pub(crate) async fn address(&self) -> Result<String, AppServerError> {
        let (reply, answer) = oneshot::channel();
        self.command(Command::Call(Call::Address(reply)));
        answer.await.unwrap_or(Err(AppServerError::ConnectionLost))
    }

    pub(crate) async fn request<T: DeserializeOwned>(
        &self,
        method: &'static str,
        params: Value,
    ) -> Result<T, AppServerError> {
        let (reply, answer) = oneshot::channel();
        self.command(Command::Call(Call::Request(Request { method, params, reply })));
        // An unanswered request is dropped together with its connection.
        decode(method, &answer.await.unwrap_or(Err(AppServerError::ConnectionLost))?)
    }

    /// A request whose answer says nothing more than that it worked.
    pub(crate) async fn tell(&self, method: &'static str, params: Value) -> Result<(), AppServerError> {
        self.request::<IgnoredAny>(method, params).await.map(drop)
    }

    fn command(&self, command: Command) {
        // The task runs for as long as there is a handle. Only when the runtime shuts
        // down it is gone earlier, and then nobody waits for an answer.
        _ = self.commands.send(command);
    }
}

impl Drop for ThreadHold {
    fn drop(&mut self) {
        self.server.command(Command::Release(std::mem::take(&mut self.thread)));
    }
}

impl Call {
    fn fail(self, error: AppServerError) {
        // Whoever asked may have lost interest.
        match self {
            Self::Request(request) => _ = request.reply.send(Err(error)),
            Self::Address(reply) => _ = reply.send(Err(error)),
        }
    }
}

fn decode<T: DeserializeOwned>(method: &'static str, answer: &RawValue) -> Result<T, AppServerError> {
    serde_json::from_str(answer.get()).map_err(|error| {
        tracing::warn!("the answer to {method} can't be read: {error}");
        AppServerError::UnexpectedAnswer { method }
    })
}
