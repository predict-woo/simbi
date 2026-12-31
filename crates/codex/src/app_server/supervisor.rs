use std::collections::HashMap;

use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use tokio::{pin, select};

use super::connection::Connection;
use super::{AppServerError, Call, Command, Request, ServerEvent};
use crate::Installation;

/// The task behind [`super::AppServer`]. It starts a server for the first call, and a
/// new one for the next call after a server died or another account signed in.
#[derive(Debug)]
pub struct Supervisor {
    installation: Installation,
    version: String,
    commands: mpsc::UnboundedReceiver<Command>,
    subscribers: Vec<mpsc::UnboundedSender<ServerEvent>>,
    /// How many hold each thread.
    holds: HashMap<String, usize>,
}

impl Supervisor {
    pub fn new(installation: Installation, version: String, commands: mpsc::UnboundedReceiver<Command>) -> Self {
        Self { installation, version, commands, subscribers: Vec::new(), holds: HashMap::new() }
    }

    /// Runs until nobody has a handle any more.
    pub async fn run(mut self) {
        while let Some(command) = self.commands.recv().await {
            let mut call = self.absorb(command);
            while let Some(first) = call {
                call = self.serve(first).await;
            }
        }
    }

    /// Runs one server, from its first call until it is gone. Returns a call that needs
    /// another server.
    async fn serve(&mut self, first: Call) -> Option<Call> {
        let mut calls = vec![first];
        let mut connection = match self.connect(&mut calls).await {
            Ok(connection) => connection,
            Err(error) => {
                tracing::warn!("starting the Codex server failed: {error}");
                calls.into_iter().for_each(|call| call.fail(error.clone()));
                return None;
            }
        };
        calls.into_iter().for_each(|call| make(call, &mut connection));
        loop {
            select! {
                command = self.commands.recv() => {
                    let Some(call) = self.absorb(command?) else { continue };
                    if !connection.is_current(&self.installation) {
                        self.publish(&ServerEvent::ConnectionLost);
                        return Some(call);
                    }
                    make(call, &mut connection);
                }
                event = connection.next_event() => {
                    let lost = event.is_none();
                    self.publish(&event.unwrap_or(ServerEvent::ConnectionLost));
                    if lost {
                        return None;
                    }
                }
            }
        }
    }

    /// Starts a server. Calls that arrive in the meantime join `calls` and share its
    /// fate, instead of each waiting for a start of its own.
    async fn connect(&mut self, calls: &mut Vec<Call>) -> Result<Connection, AppServerError> {
        let (installation, version) = (self.installation.clone(), self.version.clone());
        let connection = Connection::open(&installation, &version);
        pin!(connection);
        loop {
            select! {
                connection = &mut connection => return connection,
                Some(command) = self.commands.recv() => calls.extend(self.absorb(command)),
            }
        }
    }

    /// Does what needs no server and returns what does.
    fn absorb(&mut self, command: Command) -> Option<Call> {
        match command {
            Command::Call(call) => Some(call),
            Command::Subscribe(subscriber) => {
                self.subscribers.push(subscriber);
                None
            }
            Command::Hold(thread) => {
                *self.holds.entry(thread).or_default() += 1;
                None
            }
            Command::Release(thread) => {
                let holds = self.holds.get_mut(&thread)?;
                *holds -= 1;
                (*holds == 0).then(|| {
                    self.holds.remove(&thread);
                    archive(thread)
                })
            }
        }
    }

    fn publish(&mut self, event: &ServerEvent) {
        self.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }
}

fn make(call: Call, connection: &mut Connection) {
    match call {
        Call::Request(request) => connection.send(request),
        // Whoever asked may have lost interest.
        Call::Address(reply) => _ = reply.send(Ok(connection.address().to_owned())),
    }
}

fn archive(thread: String) -> Call {
    let (reply, answer) = oneshot::channel();
    let params = json!({"threadId": thread});
    tokio::spawn(async move {
        if let Ok(Err(error)) = answer.await {
            tracing::warn!("archiving thread {thread} failed: {error}");
        }
    });
    Call::Request(Request { method: "thread/archive", params, reply })
}
