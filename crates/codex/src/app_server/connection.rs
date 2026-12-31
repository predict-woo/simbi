use std::collections::BTreeMap;
use std::future::pending;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until, timeout};
use tokio::{select, task};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

use super::message::Message;
use super::process::{STARTUP_LIMIT, ServerProcess};
use super::{AppServerError, Request, ServerEvent, decode, orphans};
use crate::Installation;

/// Every request is answered right away, also the one that starts a turn: the turn then
/// reports by events. So a longer silence means that the server hangs.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(60);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A server that is running and signed in, and our connection to it. Dropping it ends
/// the server and fails every open request with [`AppServerError::ConnectionLost`].
#[derive(Debug)]
pub struct Connection {
    address: String,
    /// The account the server was started for.
    account: Option<String>,
    outgoing: mpsc::UnboundedSender<Frame>,
    incoming: SplitStream<Socket>,
    /// Ordered by id, which is also the order in which they time out.
    open_requests: BTreeMap<u64, OpenRequest>,
    next_id: u64,
    _process: ServerProcess,
}

#[derive(Debug)]
struct OpenRequest {
    method: &'static str,
    reply: oneshot::Sender<Result<Box<RawValue>, AppServerError>>,
    deadline: Instant,
}

impl Connection {
    /// Starts a server and introduces Simbi to it.
    pub async fn open(installation: &Installation, version: &str) -> Result<Self, AppServerError> {
        let binary = installation.binary().ok_or(AppServerError::NotInstalled)?;
        // Before the server reads the sign-in itself. If it changes in between, the
        // next request notices a difference and starts over.
        let account = account(installation);
        let earlier = installation.clone();
        // It only fails when the runtime shuts down.
        _ = task::spawn_blocking(move || orphans::end_orphans(&earlier)).await;
        let (process, address) = ServerProcess::start(&binary, installation.codex_home()).await?;

        // Resuming a long thread sends messages of several megabytes.
        let config = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
        let (socket, _) = timeout(STARTUP_LIMIT, connect_async_with_config(&address, Some(config), true))
            .await
            .map_err(|_| AppServerError::NotStarted("it doesn't answer".into()))?
            .map_err(|error| AppServerError::NotStarted(error.to_string()))?;
        let (sink, incoming) = socket.split();
        let (outgoing, queue) = mpsc::unbounded_channel();
        tokio::spawn(write(queue, sink));

        let mut connection = Self {
            address,
            account,
            outgoing,
            incoming,
            open_requests: BTreeMap::new(),
            next_id: 1,
            _process: process,
        };
        connection.introduce(version).await?;
        Ok(connection)
    }

    async fn introduce(&mut self, version: &str) -> Result<(), AppServerError> {
        #[derive(Deserialize)]
        struct Answer {
            account: Option<IgnoredAny>,
        }

        let client = json!({"clientInfo": {"name": "simbi", "title": "Simbi", "version": version}});
        self.call("initialize", client).await?;
        self.write(&json!({"jsonrpc": "2.0", "method": "initialized"}));
        // A server that starts while signed out never notices a later sign-in, so it
        // must not be kept.
        let answer = self.call("account/read", json!({"refreshToken": false})).await?;
        let Answer { account } = decode("account/read", &answer)?;
        account.map(|_| ()).ok_or(AppServerError::SignedOut)
    }

    /// Where other clients of the same server connect to.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Whether the server still works for the account that is signed in. Codex reads
    /// the sign-in once, so another account needs another server.
    pub fn is_current(&self, installation: &Installation) -> bool {
        // The file can't be read for a moment whenever Codex rewrites it. That is no
        // reason to end the turns that are running.
        account(installation).is_none_or(|current| self.account == Some(current))
    }

    pub fn send(&mut self, Request { method, params, reply }: Request) {
        let id = self.next_id;
        self.next_id += 1;
        self.open_requests.insert(id, OpenRequest { method, reply, deadline: Instant::now() + ANSWER_LIMIT });
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    async fn call(&mut self, method: &'static str, params: Value) -> Result<Box<RawValue>, AppServerError> {
        let (reply, mut answer) = oneshot::channel();
        self.send(Request { method, params, reply });
        loop {
            select! {
                biased;
                answer = &mut answer => return answer.unwrap_or(Err(AppServerError::ConnectionLost)),
                event = self.next_event() => if event.is_none() { return Err(AppServerError::ConnectionLost) },
            }
        }
    }

    /// Passes answers on to whoever asked until something happens that others may want
    /// to know. `None` means that the server is gone. Nothing gets lost when this is
    /// dropped early.
    pub async fn next_event(&mut self) -> Option<ServerEvent> {
        loop {
            let deadline = self.open_requests.first_key_value().map(|(_, request)| request.deadline);
            let frame = select! {
                frame = self.incoming.next() => frame?,
                () = at(deadline) => {
                    if let Some((_, OpenRequest { method, reply, .. })) = self.open_requests.pop_first() {
                        _ = reply.send(Err(AppServerError::TimedOut { method }));
                    }
                    continue;
                }
            };
            // The end of the connection is an error or the end of the stream, whatever
            // frame came before it.
            if let Frame::Text(text) = frame.ok()?
                && let Some(event) = self.receive(&text)
            {
                return Some(event);
            }
        }
    }

    fn receive(&mut self, json: &str) -> Option<ServerEvent> {
        match Message::parse(json)? {
            Message::Response { id, result } => {
                // One that timed out is no longer there.
                let OpenRequest { method, reply, .. } = self.open_requests.remove(&id)?;
                // Whoever asked may have lost interest.
                _ = reply.send(
                    result
                        .map(ToOwned::to_owned)
                        .map_err(|error| AppServerError::Refused { method, message: error.message }),
                );
                None
            }
            Message::Request { id, method } => {
                // The server asks for approval, which no thread of ours ever needs. It
                // is blocked until it gets an answer.
                let error = json!({"code": -32601, "message": format!("unhandled server request: {method}")});
                self.write(&json!({"jsonrpc": "2.0", "id": id, "error": error}));
                None
            }
            Message::Notification { method, params } => ServerEvent::parse(&method, params),
        }
    }

    fn write(&self, message: &Value) {
        // When the writer is gone, so is the server, which `next_event` reports.
        _ = self.outgoing.send(Frame::text(message.to_string()));
    }
}

/// Writes in a task of its own: a server that is busy sending must not be able to block
/// the reading.
async fn write(mut queue: mpsc::UnboundedReceiver<Frame>, mut socket: SplitSink<Socket, Frame>) {
    while let Some(frame) = queue.recv().await {
        if let Err(error) = socket.send(frame).await {
            tracing::warn!("writing to the Codex server failed: {error}");
            return;
        }
    }
    // The server may be gone already.
    _ = socket.close().await;
}

fn account(installation: &Installation) -> Option<String> {
    installation.credentials().map(|credentials| credentials.account_id)
}

async fn at(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => pending().await,
    }
}
