use std::time::Duration;

use simbi_core::{AgentRole, NoteFolder};

use super::{JobError, Jobs, OneOff, is_written};
use crate::thread::Access;

const LIMIT: Duration = Duration::from_secs(600);

impl Jobs {
    /// Writes the AI notes. The agent writes `summary.md` itself, and updates one that is
    /// already there. Everything the user typed has to be saved before.
    pub async fn summarize(&self, note: &NoteFolder) -> Result<(), JobError> {
        let job = OneOff {
            role: AgentRole::Summary,
            name: format!("[simbi] summary: {}", note.name()),
            folder: note.path(),
            access: Access::Write(note.path()),
            instructions: &AgentRole::Summary.instructions().text(&self.home),
            limit: LIMIT,
        };
        self.run(job, |_| {}).await?;
        if is_written(&note.summary_file()) { Ok(()) } else { Err(JobError::NoResult) }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::super::tests::Fixture;
    use super::*;

    #[tokio::test]
    async fn the_agent_may_write_in_the_note_and_has_to_leave_a_summary() {
        let Fixture { jobs, server, note, .. } = &Fixture::new();
        server.end_next_turn(Some("DONE"));
        assert!(matches!(jobs.summarize(note).await, Err(JobError::NoResult)));

        fs::write(note.summary_file(), "# Standup").unwrap();
        server.end_next_turn(Some("DONE"));
        jobs.summarize(note).await.unwrap();

        assert_eq!(server.requests("thread/start")[0]["cwd"], json!(note.path()));
        assert_eq!(server.requests("thread/start")[0]["sandbox"], "workspace-write");
        assert_eq!(server.requests("turn/start")[0]["sandboxPolicy"]["writableRoots"], json!([note.path()]));
        assert_eq!(server.requests("thread/name/set")[0]["name"], "[simbi] summary: Standup");
    }

    #[tokio::test]
    async fn a_reported_failure_counts_even_when_there_is_a_summary() {
        let Fixture { jobs, server, note, .. } = &Fixture::new();
        fs::write(note.summary_file(), "# Standup").unwrap();
        server.end_next_turn(Some("FAILED: read-only"));
        let error = jobs.summarize(note).await.unwrap_err();
        assert!(matches!(&error, JobError::GaveUp(reason) if reason == "FAILED: read-only"), "{error}");
    }
}
