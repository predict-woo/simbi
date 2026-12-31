//! Threads and turns: Codex's words for a conversation, and for one message to it with
//! all the work that follows.
//!
//! Simbi's threads never ask for approval, because nobody would be there to give it.

use std::mem;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use simbi_core::ModelChoice;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::app_server::{AppServer, AppServerError, ServerEvent, ThreadHold};
use crate::jobs::JobError;

/// How long a turn that was just asked for can take to show up.
const START_LIMIT: Duration = Duration::from_secs(2);

/// What the agent's commands may touch.
#[derive(Clone, Copy, Debug)]
pub enum Access<'a> {
    ReadOnly,
    /// It may write in this folder, and in the system's temporary ones.
    Write(&'a Path),
}

#[derive(Deserialize)]
struct Created {
    id: String,
}

impl AppServer {
    /// Starts a thread that works in `folder` and returns its id.
    pub(crate) async fn start_thread(
        &self,
        folder: &Path,
        access: Access<'_>,
        name: &str,
    ) -> Result<String, AppServerError> {
        #[derive(Deserialize)]
        struct Answer {
            thread: Created,
        }

        let sandbox = match access {
            Access::ReadOnly => "read-only",
            Access::Write(_) => "workspace-write",
        };
        let params = json!({"cwd": folder, "approvalPolicy": "never", "sandbox": sandbox});
        let Answer { thread } = self.request("thread/start", params).await?;
        // Codex only stores a thread once there is something in it. A name is enough.
        self.tell("thread/name/set", json!({"threadId": thread.id, "name": name})).await?;
        Ok(thread.id)
    }

    /// Loads an existing thread, archived or not.
    pub(crate) async fn resume_thread(&self, thread: &str) -> Result<(), AppServerError> {
        let params = json!({"threadId": thread});
        let Err(error) = self.tell("thread/resume", params.clone()).await else { return Ok(()) };
        tracing::info!("resuming thread {thread} failed, trying to unarchive it: {error}");
        // If it isn't archived this fails, and the second try says what is wrong.
        _ = self.unarchive_thread(thread).await;
        self.tell("thread/resume", params).await
    }

    pub(crate) async fn unarchive_thread(&self, thread: &str) -> Result<(), AppServerError> {
        self.tell("thread/unarchive", json!({"threadId": thread})).await
    }
}

/// A turn in one of Simbi's threads. Codex stops working on it when this is dropped.
#[derive(Debug)]
pub struct Turn {
    server: AppServer,
    thread: String,
    /// Known once Codex has accepted the turn.
    id: Option<String>,
    events: mpsc::UnboundedReceiver<ServerEvent>,
    /// The last thing the agent said.
    reply: Option<String>,
    /// From when it is asked for until it is over.
    is_running: bool,
    /// Keeps a one-off thread from being archived before the turn is over.
    hold: Option<ThreadHold>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnParams<'a> {
    thread_id: &'a str,
    input: [Input<'a>; 1],
    approval_policy: &'static str,
    /// Left out, the thread's own applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    sandbox_policy: Option<SandboxPolicy<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    /// Applies to the default model when there is no other.
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename = "text")]
struct Input<'a> {
    text: &'a str,
    /// Snake case, unlike everything else in the protocol.
    text_elements: [(); 0],
}

#[derive(Serialize)]
#[serde(tag = "type", rename = "workspaceWrite", rename_all = "camelCase")]
struct SandboxPolicy<'a> {
    writable_roots: [&'a Path; 1],
    network_access: bool,
    exclude_tmpdir_env_var: bool,
    exclude_slash_tmp: bool,
}

impl<'a> TurnParams<'a> {
    fn new(thread_id: &'a str, text: &'a str, access: Access<'a>, model: &'a ModelChoice) -> Self {
        let sandbox_policy = match access {
            Access::ReadOnly => None,
            Access::Write(folder) => Some(SandboxPolicy {
                writable_roots: [folder],
                network_access: false,
                exclude_tmpdir_env_var: false,
                exclude_slash_tmp: false,
            }),
        };
        Self {
            thread_id,
            input: [Input { text, text_elements: [] }],
            approval_policy: "never",
            sandbox_policy,
            model: model.model.as_deref(),
            effort: model.effort.as_deref(),
        }
    }
}

impl Turn {
    /// Gets ready for a turn in `thread`, which has to be loaded.
    pub fn new(server: &AppServer, thread: &str) -> Self {
        // Listening starts before the turn does, because a turn can be over before the
        // answer to its request arrives.
        Self {
            server: server.clone(),
            thread: thread.to_owned(),
            id: None,
            events: server.events(),
            reply: None,
            is_running: false,
            hold: None,
        }
    }

    /// Lets go of the thread once the turn is over.
    pub fn holding(mut self, hold: ThreadHold) -> Self {
        self.hold = Some(hold);
        self
    }

    pub async fn start(&mut self, text: &str, access: Access<'_>, model: &ModelChoice) -> Result<(), AppServerError> {
        #[derive(Deserialize)]
        struct Answer {
            turn: Created,
        }

        let params = json!(TurnParams::new(&self.thread, text, access, model));
        self.is_running = true;
        let answer = self.server.request("turn/start", params).await;
        self.is_running = answer.as_ref().map_or_else(AppServerError::is_undecided, |_| true);
        let Answer { turn } = answer?;
        self.id = Some(turn.id);
        Ok(())
    }

    /// Waits for the turn's end and returns the agent's reply, if it gave one. A turn that
    /// takes longer than `limit` is stopped.
    pub async fn end(&mut self, limit: Duration) -> Result<Option<String>, JobError> {
        let Ok(ended) = timeout(limit, self.ended()).await else {
            self.stop().await;
            return Err(JobError::TimedOut);
        };
        self.is_running = false;
        ended?;
        Ok(self.reply.take())
    }

    async fn ended(&mut self) -> Result<(), JobError> {
        while let Some(event) = self.events.recv().await {
            match event {
                ServerEvent::AgentMessage { thread, text } if thread == self.thread => self.reply = Some(text),
                // The user can have turns of their own in the thread, from a viewer.
                ServerEvent::TurnEnded { thread, turn, failure }
                    if thread == self.thread && (turn.is_none() || turn == self.id) =>
                {
                    return failure.map_or(Ok(()), |reason| Err(JobError::TurnFailed(reason)));
                }
                ServerEvent::ConnectionLost => break,
                _ => {}
            }
        }
        Err(AppServerError::ConnectionLost.into())
    }

    /// Stops the turn, even when it was asked for but Codex didn't answer yet. Returns
    /// once it has stopped.
    pub async fn interrupt(mut self) {
        self.stop().await;
    }

    async fn stop(&mut self) {
        self.is_running = false;
        let id = match self.id.take() {
            Some(id) => id,
            None => match timeout(START_LIMIT, self.started()).await {
                Ok(Some(id)) => id,
                // It never started, or its server is gone.
                _ => return,
            },
        };
        let stopped = self.server.tell("turn/interrupt", json!({"threadId": self.thread, "turnId": id})).await;
        if let Err(error) = stopped {
            tracing::warn!("stopping a turn failed: {error}");
        }
    }

    async fn started(&mut self) -> Option<String> {
        loop {
            match self.events.recv().await? {
                ServerEvent::TurnStarted { thread, turn } if thread == self.thread => return turn,
                ServerEvent::ConnectionLost => return None,
                _ => {}
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if !self.is_running {
            return;
        }
        let abandoned = Self {
            server: self.server.clone(),
            thread: mem::take(&mut self.thread),
            id: self.id.take(),
            events: mem::replace(&mut self.events, mpsc::unbounded_channel().1),
            reply: None,
            is_running: false,
            hold: self.hold.take(),
        };
        self.server.runtime().spawn(abandoned.interrupt());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(model: Option<&str>, effort: Option<&str>) -> ModelChoice {
        ModelChoice { model: model.map(Into::into), effort: effort.map(Into::into) }
    }

    #[test]
    fn a_turn_that_writes_names_its_folder_and_never_asks() {
        let folder = Path::new("/tmp/note/.simbi/fixer-worktree");
        let model = choice(Some("gpt-5.4"), Some("high"));
        assert_eq!(
            json!(TurnParams::new("thr_1", "fix cues", Access::Write(folder), &model)),
            json!({
                "threadId": "thr_1",
                "input": [{"type": "text", "text": "fix cues", "text_elements": []}],
                "approvalPolicy": "never",
                "sandboxPolicy": {
                    "type": "workspaceWrite",
                    "writableRoots": ["/tmp/note/.simbi/fixer-worktree"],
                    "networkAccess": false,
                    "excludeTmpdirEnvVar": false,
                    "excludeSlashTmp": false,
                },
                "model": "gpt-5.4",
                "effort": "high",
            })
        );
    }

    #[test]
    fn what_is_not_chosen_is_left_to_the_thread_and_to_codex() {
        let params = |model: ModelChoice| json!(TurnParams::new("thr_1", "title it", Access::ReadOnly, &model));
        let plain = params(ModelChoice::default());
        for key in ["sandboxPolicy", "model", "effort"] {
            assert_eq!(plain.get(key), None, "{key}");
        }
        let effort_only = params(choice(None, Some("low")));
        assert_eq!(effort_only.get("model"), None);
        assert_eq!(effort_only["effort"], "low");
    }
}
