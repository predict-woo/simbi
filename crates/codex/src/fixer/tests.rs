use std::fs;

use serde_json::{Value, json};
use simbi_core::instructions::fingerprint;
use simbi_core::note::FixerThread;
use simbi_core::{ModelChoice, NoteFolder, NoteState};
use tempfile::TempDir;
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

use super::review::CONTRACT_VERSION;
use super::*;
use crate::app_server::ServerEvent;
use crate::testing::FakeServer;

struct Fixture {
    server: AppServer,
    codex: FakeServer,
    note: NoteFolder,
    _folder: TempDir,
}

/// A fixer that is running.
struct Running {
    fixer: FixerHandle,
    status: watch::Receiver<FixerStatus>,
    passes: mpsc::Receiver<FixerPass>,
}

impl Fixture {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let note = NoteFolder::new(folder.path().join("Standup"));
        fs::create_dir(note.path()).unwrap();
        let (server, codex) = FakeServer::start();
        Self { server, codex, note, _folder: folder }
    }

    fn start_with(&self, instructions: &str) -> Running {
        let fixer =
            TranscriptFixer::new(self.server.clone(), self.note.clone(), ModelChoice::default(), instructions.into());
        let status = fixer.status();
        let (fixer, passes) = fixer.start();
        Running { fixer, status, passes }
    }

    /// Starts one and lets it read its instructions.
    async fn start(&self) -> Running {
        self.codex.end_next_turn(None);
        let mut running = self.start_with("fix it");
        running.is(FixerStatus::Waiting).await;
        running
    }

    fn saved_thread(&self) -> Option<String> {
        NoteState::current(&self.note).fixer.map(|fixer| fixer.id)
    }

    /// Edits the fixer's copy, as the agent would.
    fn edit(&self, transcript: &str) {
        fs::write(self.note.fixer_transcript_file(), transcript).unwrap();
    }
}

impl Running {
    async fn is(&mut self, status: FixerStatus) {
        self.status.wait_for(|current| *current == status).await.unwrap();
    }
}

#[tokio::test]
async fn a_new_thread_gets_its_instructions_and_later_recordings_go_on_in_it() {
    let fixture = Fixture::new();
    fixture.start().await;
    assert_eq!(fixture.codex.prompts(), ["fix it"]);
    assert_eq!(fixture.saved_thread().as_deref(), Some("thread-1"));
    let worktree = json!(fixture.note.fixer_worktree());
    assert_eq!(fixture.codex.requests("thread/start")[0]["cwd"], worktree);
    assert_eq!(fixture.codex.requests("turn/start")[0]["sandboxPolicy"]["writableRoots"], json!([worktree]));
    assert_eq!(fixture.codex.requests("thread/name/set")[0]["name"], "[simbi] fixer: Standup");

    fixture.start_with("fix it").is(FixerStatus::Waiting).await;
    assert_eq!(fixture.codex.requests("thread/start").len(), 1);
    assert_eq!(fixture.codex.requests("thread/resume"), [json!({"threadId": "thread-1"})]);
    assert_eq!(fixture.codex.prompts().len(), 1);

    // A thread only knows the instructions it was started with.
    fixture.start_with("fix it well").is(FixerStatus::Working).await;
    fixture.codex.asked("turn/start", 2).await;
    assert_eq!(fixture.codex.prompts()[1], "fix it well");
    assert_eq!(fixture.codex.requests("thread/start").len(), 2);
}

#[tokio::test]
async fn a_thread_that_codex_no_longer_has_is_replaced() {
    let fixture = Fixture::new();
    let gone = FixerThread {
        id: "gone".into(),
        instructions_version: CONTRACT_VERSION,
        instructions_hash: Some(fingerprint("fix it")),
    };
    NoteState::update(&fixture.note, |state| state.fixer = Some(gone)).unwrap();
    fixture.codex.refuse("thread/resume", 2);
    fixture.start().await;
    assert_eq!(fixture.codex.requests("thread/unarchive").len(), 1, "it might have been archived");
    assert_eq!(fixture.saved_thread().as_deref(), Some("thread-1"));
}

#[tokio::test]
async fn a_thread_of_an_older_version_is_replaced() {
    let fixture = Fixture::new();
    let old = FixerThread {
        id: "old".into(),
        instructions_version: CONTRACT_VERSION - 1,
        instructions_hash: Some(fingerprint("fix it")),
    };
    NoteState::update(&fixture.note, |state| state.fixer = Some(old)).unwrap();
    fixture.start().await;
    assert!(fixture.codex.requests("thread/resume").is_empty());
    assert_eq!(fixture.saved_thread().as_deref(), Some("thread-1"));
}

#[tokio::test]
async fn cues_that_arrive_during_a_pass_are_reviewed_together_in_the_next() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    for cue in [2, 4, 3] {
        running.fixer.cue_written(cue);
    }
    fixture.codex.end_turn();
    fixture.codex.asked("turn/start", 3).await;
    assert_eq!(fixture.codex.prompts()[1..], ["Cue 1 is new: review and fix.", "Cues 2..4 are new: review and fix."]);
    fixture.codex.end_turn();
    running.is(FixerStatus::Waiting).await;
}

#[tokio::test]
async fn a_passes_edits_are_merged_before_the_next_copy_is_made() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    fs::write(fixture.note.transcript_file(), "one").unwrap();
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    running.fixer.cue_written(2);
    assert_eq!(fs::read_to_string(fixture.note.fixer_transcript_file()).unwrap(), "one");
    fixture.edit("One.");
    fixture.codex.end_turn();

    let pass = running.passes.recv().await.unwrap();
    assert_eq!((pass.before.as_str(), pass.after.as_str()), ("one", "One."));
    // A cue was added while the pass ran.
    fs::write(fixture.note.transcript_file(), "One. two").unwrap();
    assert_eq!(fixture.codex.prompts().len(), 2, "the next pass waits for the merge");
    drop(pass);

    fixture.codex.asked("turn/start", 3).await;
    assert_eq!(fs::read_to_string(fixture.note.fixer_transcript_file()).unwrap(), "One. two");
}

#[tokio::test]
async fn before_the_first_cue_the_copy_is_an_empty_transcript() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    let copy = fs::read_to_string(fixture.note.fixer_transcript_file()).unwrap();
    assert_eq!(copy, simbi_core::transcript::header("Standup"));
    assert!(running.passes.try_recv().is_err(), "there was nothing to merge");
}

#[tokio::test]
async fn the_edits_and_the_cues_of_a_failed_pass_are_not_lost() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    fixture.edit("half done");
    let failed = ServerEvent::TurnEnded {
        thread: "thread-1".into(),
        turn: Some("turn-2".into()),
        failure: Some("usage limit".into()),
    };
    fixture.codex.send(&failed);
    assert_eq!(running.passes.recv().await.unwrap().after, "half done");
    running.is(FixerStatus::Waiting).await;
    assert_eq!(fixture.codex.prompts().len(), 2, "it isn't repeated right away");

    running.fixer.cue_written(2);
    fixture.codex.asked("turn/start", 3).await;
    assert_eq!(fixture.codex.prompts()[2], "Cues 1..2 are new: review and fix.");
}

#[tokio::test]
async fn a_pass_ends_when_the_server_goes_away_and_the_next_one_loads_the_thread_again() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    fixture.codex.send(&ServerEvent::ConnectionLost);
    running.is(FixerStatus::Waiting).await;

    // The new server doesn't know the thread yet.
    fixture.codex.refuse("turn/start", 1);
    running.fixer.cue_written(2);
    fixture.codex.asked("turn/start", 4).await;
    assert_eq!(fixture.codex.requests("thread/resume").len(), 1);
    assert_eq!(fixture.codex.prompts()[3], "Cues 1..2 are new: review and fix.");
}

#[tokio::test(start_paused = true)]
async fn a_pass_that_hangs_times_out() {
    let fixture = Fixture::new();
    let mut running = fixture.start_with("fix it");
    running.is(FixerStatus::Working).await;
    running.is(FixerStatus::Waiting).await;
}

#[tokio::test]
async fn a_turn_the_user_takes_in_the_thread_does_not_end_the_pass() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    let users_turn = ServerEvent::TurnEnded { thread: "thread-1".into(), turn: Some("user-1".into()), failure: None };
    fixture.codex.send(&users_turn);
    fixture.edit("fixed");
    fixture.codex.end_turn();
    assert_eq!(running.passes.recv().await.unwrap().after, "fixed");
    running.is(FixerStatus::Waiting).await;
}

#[tokio::test]
async fn it_is_done_after_the_last_pass() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    running.fixer.cue_written(2);
    running.fixer.finish();
    fixture.codex.end_turn();
    fixture.codex.asked("turn/start", 3).await;
    assert_ne!(*running.status.borrow(), FixerStatus::Done);
    fixture.codex.end_turn();
    running.is(FixerStatus::Done).await;
}

#[tokio::test]
async fn cues_that_were_still_being_transcribed_are_reviewed_after_the_end() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    running.fixer.finish();
    running.is(FixerStatus::Done).await;
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    running.is(FixerStatus::Working).await;
    fixture.codex.end_turn();
    running.is(FixerStatus::Done).await;
}

#[tokio::test]
async fn it_is_done_after_a_last_pass_that_fails_too() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    fixture.codex.fail_next_turn("usage limit");
    fixture.codex.fail_next_turn("usage limit");
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    running.is(FixerStatus::Waiting).await;
    running.fixer.finish();
    running.is(FixerStatus::Done).await;
    assert_eq!(fixture.codex.prompts().len(), 3, "finishing tries once more");
}

#[tokio::test]
async fn it_is_done_when_codex_was_never_there() {
    let fixture = Fixture::new();
    fixture.codex.refuse("thread/start", 1);
    let mut running = fixture.start_with("fix it");
    running.fixer.cue_written(1);
    running.fixer.finish();
    running.is(FixerStatus::Done).await;
    assert!(fixture.codex.prompts().is_empty());
}

#[tokio::test]
async fn it_finishes_after_the_last_handle_is_gone() {
    let fixture = Fixture::new();
    let Running { fixer, mut status, passes: _passes } = fixture.start().await;
    fixer.cue_written(1);
    fixer.finish();
    drop(fixer);
    fixture.codex.asked("turn/start", 2).await;
    fixture.codex.end_turn();
    status.wait_for(|status| *status == FixerStatus::Done).await.unwrap();
}

#[tokio::test]
async fn cancelling_stops_the_running_turn_and_merges_nothing() {
    let fixture = Fixture::new();
    let mut running = fixture.start().await;
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    fixture.edit("half done");
    running.fixer.cancel().await;
    assert_eq!(interrupted(&fixture), [json!({"threadId": "thread-1", "turnId": "turn-2"})]);

    running.fixer.cue_written(2);
    running.fixer.finish();
    assert!(running.passes.recv().await.is_none());
    assert_eq!(fixture.codex.prompts().len(), 2);
    assert_eq!(*running.status.borrow(), FixerStatus::Off);
}

#[tokio::test(start_paused = true)]
async fn cancelling_stops_a_turn_that_codex_has_not_confirmed_yet() {
    let fixture = Fixture::new();
    let running = fixture.start().await;
    fixture.codex.stall("turn/start");
    running.fixer.cue_written(1);
    fixture.codex.asked("turn/start", 2).await;
    running.fixer.cancel().await;
    assert_eq!(interrupted(&fixture), [json!({"threadId": "thread-1", "turnId": "turn-2"})]);
}

#[tokio::test(start_paused = true)]
async fn cancelling_does_not_wait_for_a_server_that_hangs() {
    let fixture = Fixture::new();
    fixture.codex.stall("thread/start");
    let running = fixture.start_with("fix it");
    fixture.codex.asked("thread/start", 1).await;
    timeout(std::time::Duration::from_secs(1), running.fixer.cancel()).await.unwrap();
    assert!(interrupted(&fixture).is_empty());
}

#[tokio::test]
async fn a_note_that_was_moved_away_is_not_brought_back() {
    let fixture = Fixture::new();
    fs::remove_dir(fixture.note.path()).unwrap();
    let mut running = fixture.start_with("fix it");
    running.fixer.finish();
    running.is(FixerStatus::Done).await;
    assert!(!fixture.note.path().exists());
}

fn interrupted(fixture: &Fixture) -> Vec<Value> {
    fixture.codex.requests("turn/interrupt")
}
