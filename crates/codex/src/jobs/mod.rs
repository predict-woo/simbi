//! What Simbi has Codex do in the background.
//!
//! A one-off job is a thread of its own with a single turn, which is archived once the
//! job is over and nobody looks at it any more. The transcript fixer is different: its
//! thread stays, see [`crate::TranscriptFixer`].

mod convert;
mod summary;
mod title;

use std::path::Path;
use std::time::Duration;

use simbi_core::{AgentRole, FileError, Home, NoteFolder, Settings};

use crate::TranscriptFixer;
use crate::app_server::{AppServer, AppServerError};
use crate::thread::{Access, Turn};
pub use convert::{ConversionTurn, follow_conversion};

/// Starts Codex jobs for the notes in one notes folder.
///
/// Each job goes by the settings and the instruction files as they are when it starts.
/// Dropping a job's future ends the job.
#[derive(Clone, Debug)]
pub struct Jobs {
    server: AppServer,
    home: Home,
}

/// Why a job didn't do what it is for.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error(transparent)]
    Server(#[from] AppServerError),
    /// The turn didn't run to its end: a usage limit, no network, or the user stopped it
    /// in a viewer.
    #[error("the turn stopped: {0}")]
    TurnFailed(String),
    #[error("the turn took too long")]
    TimedOut,
    /// The agent says it couldn't do it, with this first line of its reply.
    #[error("the agent gave up: {0}")]
    GaveUp(String),
    /// The agent finished without the file or the reply it was asked for.
    #[error("the agent finished without a result")]
    NoResult,
    #[error(transparent)]
    File(#[from] FileError),
}

/// One thread with one turn.
struct OneOff<'a> {
    role: AgentRole,
    name: String,
    /// Where the agent works.
    folder: &'a Path,
    access: Access<'a>,
    instructions: &'a str,
    limit: Duration,
}

impl Jobs {
    pub fn new(server: AppServer, home: Home) -> Self {
        Self { server, home }
    }

    /// The transcript fixer for a recording or an import that is about to start, or
    /// `None` when the user turned it off.
    pub fn fixer(&self, note: &NoteFolder) -> Option<TranscriptFixer> {
        let settings = Settings::current(&self.home);
        let instructions = AgentRole::Fixer.instructions().text(&self.home);
        settings
            .transcript_fixer_enabled
            .then(|| TranscriptFixer::new(self.server.clone(), note.clone(), settings.models.fixer, instructions))
    }

    /// Returns the agent's reply. `on_start` gets the thread as soon as there is one.
    async fn run(&self, job: OneOff<'_>, on_start: impl FnOnce(&str)) -> Result<Option<String>, JobError> {
        let thread = self.server.start_thread(job.folder, job.access, &job.name).await?;
        // Archives the thread however this ends.
        let mut turn = Turn::new(&self.server, &thread).holding(self.server.hold(&thread));
        on_start(&thread);
        let model = &Settings::current(&self.home).models[job.role];
        turn.start(job.instructions, job.access, model).await?;
        let reply = turn.end(job.limit).await?;
        match reply.as_deref().and_then(reported_failure) {
            Some(reason) => Err(JobError::GaveUp(reason.to_owned())),
            None => Ok(reply),
        }
    }
}

/// All jobs are told to reply `FAILED: <reason>` when they can't do their work. Returns
/// the first line of such a reply.
fn reported_failure(reply: &str) -> Option<&str> {
    let line = reply.trim().lines().next()?;
    line.get(..6)?.eq_ignore_ascii_case("failed").then(|| line.trim_end())
}

/// Whether a job wrote what it was asked for. An empty file doesn't count.
fn is_written(file: &Path) -> bool {
    file.metadata().is_ok_and(|file| file.len() > 0)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use simbi_core::{Instructions, ModelChoice};
    use tempfile::TempDir;

    use super::*;
    use crate::app_server::ServerEvent;
    use crate::testing::FakeServer;

    /// A notes folder with one note.
    pub struct Fixture {
        pub jobs: Jobs,
        pub server: FakeServer,
        pub note: NoteFolder,
        pub home: Home,
        _folder: TempDir,
    }

    impl Fixture {
        pub fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let home = Home::new(folder.path());
            home.bootstrap().unwrap();
            let note = NoteFolder::new(folder.path().join("Standup"));
            fs::create_dir(note.path()).unwrap();
            let (server, fake) = FakeServer::start();
            Self { jobs: Jobs::new(server, home.clone()), server: fake, note, home, _folder: folder }
        }

        async fn run(&self) -> Result<Option<String>, JobError> {
            let job = OneOff {
                role: AgentRole::Title,
                name: "[simbi] test".into(),
                folder: self.note.path(),
                access: Access::ReadOnly,
                instructions: "name it",
                limit: Duration::from_secs(180),
            };
            self.jobs.run(job, |_| {}).await
        }
    }

    #[tokio::test]
    async fn a_job_returns_the_agents_last_message_even_if_the_turn_ends_right_away() {
        let fixture = Fixture::new();
        fixture.server.end_next_turn(Some("Weekly Sync"));
        assert_eq!(fixture.run().await.unwrap().as_deref(), Some("Weekly Sync"));
    }

    #[tokio::test]
    async fn a_jobs_thread_is_named_and_given_back_at_the_end() {
        let fixture = Fixture::new();
        fixture.server.end_next_turn(None);
        assert_eq!(fixture.run().await.unwrap(), None);
        let names = fixture.server.requests("thread/name/set");
        assert_eq!(names, [serde_json::json!({"threadId": "thread-1", "name": "[simbi] test"})]);
        fixture.server.until(|server| server.released() == ["thread-1"]).await;
    }

    #[tokio::test]
    async fn a_failed_turn_is_reported_at_once_with_the_reason_codex_gave() {
        let fixture = Fixture::new();
        fixture.server.fail_next_turn("usage limit reached");
        let error = fixture.run().await.unwrap_err();
        assert!(matches!(&error, JobError::TurnFailed(reason) if reason == "usage limit reached"), "{error}");
        fixture.server.until(|server| server.released() == ["thread-1"]).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_job_ends_when_the_server_goes_away_instead_of_waiting_for_its_limit() {
        let fixture = Fixture::new();
        let (result, ()) = tokio::join!(fixture.run(), async {
            fixture.server.asked("turn/start", 1).await;
            fixture.server.send(&ServerEvent::ConnectionLost);
        });
        assert!(matches!(result, Err(JobError::Server(AppServerError::ConnectionLost))));
    }

    #[tokio::test(start_paused = true)]
    async fn a_turn_that_hangs_times_out() {
        let fixture = Fixture::new();
        assert!(matches!(fixture.run().await, Err(JobError::TimedOut)));
        assert_eq!(fixture.server.requests("turn/interrupt").len(), 1);
    }

    #[tokio::test]
    async fn a_dropped_job_stops_its_turn_before_it_gives_the_thread_back() {
        for unanswered in ["turn/start", "turn/interrupt"] {
            let fixture = Fixture::new();
            fixture.server.stall(unanswered);
            tokio::select! {
                _ = fixture.run() => panic!("the turn never ends"),
                () = fixture.server.asked("turn/start", 1) => {}
            }
            fixture.server.asked("turn/interrupt", 1).await;
            let stopped = serde_json::json!({"threadId": "thread-1", "turnId": "turn-1"});
            assert_eq!(fixture.server.requests("turn/interrupt"), [stopped]);
            if unanswered == "turn/interrupt" {
                tokio::task::yield_now().await;
                assert!(fixture.server.released().is_empty());
            } else {
                fixture.server.until(|server| server.released() == ["thread-1"]).await;
            }
        }
    }

    #[tokio::test]
    async fn a_turn_that_is_over_is_not_stopped() {
        let fixture = Fixture::new();
        fixture.server.end_next_turn(None);
        fixture.run().await.unwrap();
        fixture.server.refuse("turn/start", 1);
        fixture.run().await.unwrap_err();
        fixture.server.until(|server| server.released().len() == 2).await;
        assert!(fixture.server.requests("turn/interrupt").is_empty());
    }

    #[tokio::test]
    async fn other_threads_and_other_turns_do_not_end_a_job() {
        let fixture = Fixture::new();
        let (result, ()) = tokio::join!(fixture.run(), async {
            fixture.server.asked("turn/start", 1).await;
            let ended = |thread: &str, turn: &str| ServerEvent::TurnEnded {
                thread: thread.into(),
                turn: Some(turn.into()),
                failure: Some("not this one".into()),
            };
            fixture.server.send(&ended("thread-9", "turn-1"));
            fixture.server.send(&ended("thread-1", "turn-9"));
            fixture.server.end_turn();
        });
        result.unwrap();
    }

    #[tokio::test]
    async fn a_job_goes_by_the_settings_at_its_start() {
        let fixture = Fixture::new();
        for model in ["gpt-a", "gpt-b"] {
            Settings::update(&fixture.home, |settings| {
                settings.models.title = ModelChoice { model: Some(model.into()), effort: None };
            })
            .unwrap();
            fixture.server.end_next_turn(None);
            fixture.run().await.unwrap();
        }
        let turns = fixture.server.requests("turn/start");
        assert_eq!([&turns[0]["model"], &turns[1]["model"]], ["gpt-a", "gpt-b"]);
    }

    #[tokio::test]
    async fn the_fixer_can_be_turned_off() {
        let fixture = Fixture::new();
        fs::write(Instructions::Fixer.path(&fixture.home), "fix it").unwrap();
        assert!(fixture.jobs.fixer(&fixture.note).is_some());
        Settings::update(&fixture.home, |settings| settings.transcript_fixer_enabled = false).unwrap();
        assert!(fixture.jobs.fixer(&fixture.note).is_none());
    }

    #[test]
    fn a_reply_that_starts_with_failed_is_a_failure_with_its_first_line_as_the_reason() {
        let reason = "FAILED: workspace is read-only, so summary.md could not be updated.";
        for reply in [reason, &format!("\n  {reason}  \n"), &format!("{reason}\nIt seems to be locked.\nSorry.")] {
            assert_eq!(reported_failure(reply), Some(reason));
        }
        assert_eq!(reported_failure("failed: x"), Some("failed: x"));
        for reply in ["DONE", "All good, summary written.", "", "완료했습니다"] {
            assert_eq!(reported_failure(reply), None, "{reply}");
        }
    }

    #[test]
    fn an_empty_file_is_no_result() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("summary.md");
        assert!(!is_written(&file));
        fs::write(&file, "").unwrap();
        assert!(!is_written(&file));
        fs::write(&file, "content").unwrap();
        assert!(is_written(&file));
    }
}
