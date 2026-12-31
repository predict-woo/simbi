use std::fs;
use std::time::Duration;

use gpui_kit::{Entity, TestAppContext};
use simbi_core::{NoteFolder, Transcript};

use super::*;
use crate::testing::TestApp;

const TRANSCRIPT: &str = "WEBVTT\n\n1\n00:00:00.000 --> 00:00:02.000\n<v Dana>Shall we start?\n";

impl TestApp {
    /// The jobs of a note in which something was said.
    fn recorded_note(&self, name: &str, cx: &mut TestAppContext) -> (NoteFolder, Entity<NoteJobs>) {
        let note = self.add_note(name, cx);
        fs::write(note.transcript_file(), TRANSCRIPT).unwrap();
        let jobs = self.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
        (note, jobs)
    }

    fn summary_state(&self, jobs: &Entity<NoteJobs>, cx: &mut TestAppContext) -> &'static str {
        jobs.read_with(cx, |jobs, cx| match jobs.summary().read(cx).state() {
            SummaryState::Idle => "idle",
            SummaryState::Writing { is_first: true, .. } => "writing the first",
            SummaryState::Writing { is_first: false, .. } => "updating",
            SummaryState::Failed => "failed",
        })
    }

    fn turns(&self) -> usize {
        self.server.requests("turn/start").len()
    }
}

#[gpui_kit::test]
fn a_transcribed_note_gets_ai_notes_and_then_its_title(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let (_, jobs) = app.recorded_note("New Note", cx);
    jobs.update(cx, NoteJobs::transcript_ended);
    app.settle(cx);
    assert_eq!(app.turns(), 2, "one for the AI notes and one for the title");
    assert_eq!(app.summary_state(&jobs, cx), "writing the first");
    assert!(app.path("New Note").exists(), "a note can't be renamed while its AI notes are being written");
}

#[gpui_kit::test]
fn a_note_without_speech_or_with_a_name_costs_nothing(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let empty = app.add_note("Standup", cx);
    let jobs = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&empty, cx));
    jobs.update(cx, NoteJobs::transcript_ended);
    app.settle(cx);
    assert_eq!(app.turns(), 0);

    let (_, jobs) = app.recorded_note("Weekly", cx);
    app.simbi.settings.update(cx, |settings, cx| settings.update(|settings| settings.ai_notes_enabled = false, cx));
    jobs.update(cx, NoteJobs::transcript_ended);
    app.settle(cx);
    assert_eq!(app.turns(), 0);
}

#[gpui_kit::test]
fn more_speech_during_a_run_brings_the_ai_notes_up_to_date_after_it(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let (_, jobs) = app.recorded_note("Standup", cx);
    jobs.update(cx, NoteJobs::transcript_ended);
    jobs.update(cx, NoteJobs::transcript_ended);
    app.settle(cx);
    assert_eq!(app.turns(), 1);
    app.server.end_turn();
    app.settle(cx);
    assert_eq!(app.turns(), 2);
}

#[gpui_kit::test]
fn a_failed_rewrite_brings_the_old_ai_notes_back(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let (note, jobs) = app.recorded_note("Standup", cx);
    fs::write(note.summary_file(), "old").unwrap();
    app.server.fail_next_turn("out of tokens");
    jobs.update(cx, |jobs, cx| jobs.write_summary(true, cx));
    assert_eq!(app.summary_state(&jobs, cx), "writing the first");
    app.settle(cx);
    assert_eq!(app.summary_state(&jobs, cx), "failed");
    assert_eq!(fs::read_to_string(note.summary_file()).unwrap(), "old");
}

#[gpui_kit::test]
fn an_attached_file_is_converted_once(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let (note, jobs) = app.recorded_note("Standup", cx);
    let elsewhere = app.path("plan.txt");
    fs::write(&elsewhere, "a plan").unwrap();
    let files = jobs.read_with(cx, |jobs, _| jobs.files().clone());

    files.update(cx, |files, cx| files.add(vec![elsewhere], cx));
    app.settle(cx);
    let state = |cx: &mut TestAppContext| {
        files.read_with(cx, |files, _| files.list().map(|file| file.state).collect::<Vec<_>>())
    };
    assert_eq!(state(cx), [FileState::Converting]);
    assert!(jobs.read_with(cx, |jobs, cx| jobs.reason_to_stay(cx)).is_some());

    fs::create_dir_all(note.context_dir()).unwrap();
    fs::write(note.context_file("plan.txt"), "a plan").unwrap();
    app.server.end_turn();
    app.settle(cx);
    assert_eq!(state(cx), [FileState::Done]);
    app.disk_changed(cx);
    assert_eq!(app.turns(), 1);
}

#[gpui_kit::test]
fn a_recording_becomes_a_transcript_and_then_ai_notes(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    let jobs = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
    let recorder = jobs.read_with(cx, |jobs, _| jobs.recorder().clone());
    let is_saving = |cx: &mut TestAppContext| app.simbi.jobs.read_with(cx, |jobs, cx| jobs.is_saving_sound(cx));

    recorder.update(cx, Recorder::start);
    let speaker = |cx: &mut TestAppContext| recorder.read_with(cx, |recorder, _| recorder.status().unwrap().speaker);
    app.wait(Duration::from_secs(3), cx);
    assert!(recorder.read_with(cx, |recorder, _| matches!(recorder.state(), RecorderState::Recording(_))));
    assert_eq!(speaker(cx), Some(0));
    app.wait(Duration::from_secs(5), cx);
    assert_eq!(speaker(cx), None);
    assert!(is_saving(cx), "the app may not be updated now");
    assert!(jobs.read_with(cx, |jobs, cx| jobs.reason_to_stay(cx)).is_some());

    recorder.update(cx, Recorder::stop);
    app.wait(Duration::from_secs(5), cx);
    assert!(recorder.read_with(cx, |recorder, _| matches!(recorder.state(), RecorderState::Idle)));
    assert!(!is_saving(cx));
    let transcript = Transcript::load(&note.transcript_file()).unwrap();
    assert_eq!(transcript.cues().map(|cue| &*cue.text).collect::<Vec<_>>(), ["Hello"]);
    assert_eq!(app.summary_state(&jobs, cx), "writing the first");
}

#[gpui_kit::test]
fn a_recording_that_is_called_off_leaves_nothing(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    let jobs = app.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
    let recorder = jobs.read_with(cx, |jobs, _| jobs.recorder().clone());
    recorder.update(cx, |recorder, cx| {
        recorder.start(cx);
        recorder.stop(cx);
    });
    app.wait(Duration::from_secs(1), cx);
    assert!(!recorder.read_with(cx, |recorder, _| recorder.is_active()));
    assert!(!note.audio_file().exists());
    assert_eq!(app.turns(), 0);
}
