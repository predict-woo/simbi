//! Stand-ins for Codex in tests.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::value::to_raw_value;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use crate::app_server::{AppServer, AppServerError, Call, Command, Request, ServerEvent};

/// A scripted app-server. It answers every request, with a made-up id where a real one
/// returns one, remembers what it was asked, and lets turns end when a test says so.
///
/// Threads are called `thread-1`, `thread-2`... and turns `turn-1`, `turn-2`...
#[derive(Clone)]
pub struct FakeServer {
    script: Arc<Mutex<Script>>,
    /// Changes with every command that was handled.
    handled: watch::Receiver<()>,
}

#[derive(Default)]
struct Script {
    requests: Vec<(&'static str, Value)>,
    answers: HashMap<&'static str, Value>,
    actions: HashMap<&'static str, Box<dyn Fn() + Send>>,
    refusals: HashMap<&'static str, usize>,
    stalled: HashSet<&'static str>,
    turn_ends: VecDeque<TurnEnd>,
    subscribers: Vec<mpsc::UnboundedSender<ServerEvent>>,
    released: Vec<String>,
    threads: usize,
    turns: usize,
}

struct TurnEnd {
    reply: Option<String>,
    failure: Option<String>,
}

impl FakeServer {
    /// Where it claims to listen.
    pub const ADDRESS: &str = "ws://127.0.0.1:1";

    /// Has to be called on a tokio runtime.
    pub fn start() -> (AppServer, Self) {
        let (server, mut commands) = AppServer::unconnected();
        let (progress, handled) = watch::channel(());
        let fake = Self { script: Arc::default(), handled };
        let script = fake.clone();
        tokio::spawn(async move {
            while let Some(command) = commands.recv().await {
                script.script().handle(command);
                progress.send_replace(());
            }
        });
        (server, fake)
    }

    /// Answers every `method` with this.
    pub fn answer(&self, method: &'static str, answer: Value) {
        self.script().answers.insert(method, answer);
    }

    /// Does this before it answers a `method`.
    pub fn on(&self, method: &'static str, action: impl Fn() + Send + 'static) {
        self.script().actions.insert(method, Box::new(action));
    }

    /// Refuses the next requests for `method`, as many as `times`.
    pub fn refuse(&self, method: &'static str, times: usize) {
        self.script().refusals.insert(method, times);
    }

    /// Does what `method` asks from now on, but never answers.
    pub fn stall(&self, method: &'static str) {
        self.script().stalled.insert(method);
    }

    /// The next turn is over before the request for it is even answered.
    pub fn end_next_turn(&self, reply: Option<&str>) {
        self.script().turn_ends.push_back(TurnEnd { reply: reply.map(Into::into), failure: None });
    }

    /// Like [`FakeServer::end_next_turn`], for a turn that doesn't run to its end.
    pub fn fail_next_turn(&self, reason: &str) {
        self.script().turn_ends.push_back(TurnEnd { reply: None, failure: Some(reason.into()) });
    }

    /// Ends the newest turn, in the newest thread.
    pub fn end_turn(&self) {
        self.script().end_turn(TurnEnd { reply: None, failure: None });
    }

    /// Sends `event` to everyone who listens.
    pub fn send(&self, event: &ServerEvent) {
        self.script().send(event);
    }

    /// What `method` was called with, each time.
    pub fn requests(&self, method: &str) -> Vec<Value> {
        let script = self.script();
        script.requests.iter().filter(|(asked, _)| *asked == method).map(|(_, params)| params.clone()).collect()
    }

    /// What the agent was told, turn by turn.
    pub fn prompts(&self) -> Vec<String> {
        let text = |turn: &Value| turn["input"][0]["text"].as_str().unwrap_or_default().to_owned();
        self.requests("turn/start").iter().map(text).collect()
    }

    /// Threads that nobody holds any more. A real server would archive them.
    pub fn released(&self) -> Vec<String> {
        self.script().released.clone()
    }

    /// Waits until `method` was called this many times.
    pub async fn asked(&self, method: &str, times: usize) {
        self.until(|fake| fake.requests(method).len() >= times).await;
    }

    /// Waits until this holds.
    pub async fn until(&self, condition: impl Fn(&Self) -> bool) {
        let mut handled = self.handled.clone();
        while !condition(self) {
            handled.changed().await.expect("somebody still uses the server");
        }
    }

    fn script(&self) -> MutexGuard<'_, Script> {
        self.script.lock().expect("no test panicked while holding it")
    }
}

impl Script {
    fn handle(&mut self, command: Command) {
        match command {
            Command::Call(Call::Request(request)) => self.handle_request(request),
            Command::Call(Call::Address(reply)) => _ = reply.send(Ok(FakeServer::ADDRESS.into())),
            Command::Subscribe(subscriber) => self.subscribers.push(subscriber),
            Command::Hold(_) => {}
            Command::Release(thread) => self.released.push(thread),
        }
    }

    fn handle_request(&mut self, Request { method, params, reply }: Request) {
        self.requests.push((method, params.clone()));
        if let Some(left @ 1..) = self.refusals.get_mut(method) {
            *left -= 1;
            _ = reply.send(Err(AppServerError::Refused { method, message: "as scripted".into() }));
            return;
        }
        if let Some(action) = self.actions.get(method) {
            action();
        }
        let answer = match method {
            "thread/start" => {
                self.threads += 1;
                json!({"thread": {"id": self.thread()}})
            }
            "turn/start" => {
                self.turns += 1;
                let turn = self.turn();
                self.send(&ServerEvent::TurnStarted { thread: self.thread(), turn: Some(turn.clone()) });
                if let Some(end) = self.turn_ends.pop_front() {
                    self.end_turn(end);
                }
                json!({"turn": {"id": turn}})
            }
            _ => self.answers.get(method).cloned().unwrap_or_else(|| json!({})),
        };
        if self.stalled.contains(method) {
            // Dropping it would look like a lost connection.
            std::mem::forget(reply);
        } else {
            _ = reply.send(Ok(to_raw_value(&answer).expect("it is JSON already")));
        }
    }

    fn end_turn(&mut self, TurnEnd { reply, failure }: TurnEnd) {
        let thread = self.thread();
        if let Some(text) = reply {
            self.send(&ServerEvent::AgentMessage { thread: thread.clone(), text });
        }
        self.send(&ServerEvent::TurnEnded { thread, turn: Some(self.turn()), failure });
    }

    fn send(&mut self, event: &ServerEvent) {
        self.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }

    fn thread(&self) -> String {
        format!("thread-{}", self.threads)
    }

    fn turn(&self) -> String {
        format!("turn-{}", self.turns)
    }
}

#[cfg(test)]
pub(crate) use installation::TemporaryInstallation;

#[cfg(test)]
mod installation {
    use std::fs::{self, Permissions};
    use std::ops::Deref;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use tempfile::TempDir;

    use crate::Installation;

    /// A ChatGPT.app and a Codex folder that vanish with the test.
    #[derive(Debug)]
    pub struct TemporaryInstallation {
        installation: Installation,
        _folder: TempDir,
    }

    impl TemporaryInstallation {
        /// Codex was used here, but the app is gone and nobody is signed in.
        pub fn empty() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let codex_home = folder.path().join(".codex");
            fs::create_dir(&codex_home).unwrap();
            Self { installation: Installation::new(folder.path().join("ChatGPT.app"), codex_home), _folder: folder }
        }

        /// Adds the app, with a shell script in place of `codex`.
        pub fn install(&self, script: &str) {
            let [binary, _] = self.binary_places();
            self.add_binary(&binary, script);
        }

        pub fn add_binary(&self, path: &Path, script: &str) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
        }

        pub fn sign_in(&self, token: &str, account: &str) {
            let tokens = serde_json::json!({"access_token": token, "account_id": account});
            self.write_auth(&serde_json::json!({"auth_mode": "chatgpt", "tokens": tokens}).to_string());
        }

        pub fn write_auth(&self, json: &str) {
            fs::write(self.codex_home().join("auth.json"), json).unwrap();
        }
    }

    impl Deref for TemporaryInstallation {
        type Target = Installation;

        fn deref(&self) -> &Installation {
            &self.installation
        }
    }
}
