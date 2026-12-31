use std::fs;
use std::path::Path;
use std::time::Duration;

use gpui_kit::{Entity, TestAppContext};
use simbi_audio::webm::AudioFile;
use simbi_audio::{SAMPLE_RATE, duration_of};
use simbi_codex::ServerEvent;
use simbi_core::{NoteFolder, NoteState, Transcript};
use simbi_recording::import::ImportStage;

use super::*;
use crate::library::Library;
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

    fn jobs_of(&self, note: &str, cx: &mut TestAppContext) -> Entity<NoteJobs> {
        let note = NoteFolder::new(self.path(note));
        self.simbi.jobs.update(cx, |jobs, cx| jobs.of(&note, cx))
    }

    /// Opens a note and records it for a few seconds.
    fn record(&self, name: &str, cx: &mut TestAppContext) -> Entity<Recorder> {
        let note = self.add_note(name, cx);
        self.simbi.library.update(cx, |library, cx| library.open(note.path(), cx));
        let recorder = self.jobs_of(name, cx).read_with(cx, |jobs, _| jobs.recorder().clone());
        recorder.update(cx, Recorder::start);
        self.wait(Duration::from_secs(8), cx);
        assert!(is_recording(&recorder, cx));
        recorder
    }

    fn turns(&self) -> usize {
        self.server.requests("turn/start").len()
    }
}

fn is_recording(recorder: &Entity<Recorder>, cx: &mut TestAppContext) -> bool {
    recorder.read_with(cx, |recorder, _| matches!(recorder.state(), RecorderState::Recording(_)))
}

fn texts(note: &NoteFolder) -> Vec<String> {
    Transcript::load(&note.transcript_file()).unwrap().cues().map(|cue| cue.text.clone()).collect()
}

/// How long the note's recording is. The audio file and the note's records have to agree.
fn recorded(note: &NoteFolder) -> Duration {
    let file = duration_of(AudioFile::open(&note.audio_file()).unwrap().end());
    let records = duration_of(NoteState::load(note).unwrap().recording.total_samples);
    // The file ends with a whole packet.
    assert!(file.abs_diff(records) < Duration::from_millis(20), "{file:?} and {records:?}");
    records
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
fn a_file_is_not_converted_over_and_over_when_the_note_cannot_be_written(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    fs::create_dir_all(note.state_file()).unwrap();
    fs::create_dir(note.files_dir()).unwrap();
    fs::write(note.files_dir().join("plan.txt"), "a plan").unwrap();
    let files = app.jobs_of("Standup", cx).read_with(cx, |jobs, _| jobs.files().clone());
    app.settle(cx);
    app.disk_changed(cx);
    let states: Vec<_> = files.read_with(cx, |files, _| files.list().map(|file| file.state).collect());
    assert_eq!(states, [FileState::Failed]);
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
    assert!(is_recording(&recorder, cx));
    assert_eq!(speaker(cx), Some(0));
    app.wait(Duration::from_secs(5), cx);
    assert_eq!(speaker(cx), None);
    assert!(is_saving(cx), "the app may not be updated now");
    assert!(jobs.read_with(cx, |jobs, cx| jobs.reason_to_stay(cx)).is_some());

    recorder.update(cx, Recorder::stop);
    app.wait(Duration::from_secs(5), cx);
    assert!(recorder.read_with(cx, |recorder, _| matches!(recorder.state(), RecorderState::Idle)));
    assert!(!is_saving(cx));
    assert_eq!(texts(&note), ["Hello"]);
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

#[gpui_kit::test]
fn quitting_right_after_stopping_waits_until_everything_is_saved(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let recorder = app.record("Standup", cx);
    recorder.update(cx, Recorder::stop);
    app.simbi.library.update(cx, |library, _| library.set_typed_name(&app.path("Standup"), Some("Daily".into())));
    let finished = app.simbi.library.update(cx, Library::finish);
    app.block_on(finished);

    assert!(recorded(&NoteFolder::new(app.path("Daily"))) > Duration::from_secs(7));
}

#[gpui_kit::test]
fn a_recording_goes_on_when_someone_else_renames_its_note(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.record("Standup", cx);
    fs::rename(app.path("Standup"), app.path("Daily")).unwrap();
    app.disk_changed(cx);
    app.wait(Duration::from_secs(4), cx);

    let recorder = app.jobs_of("Daily", cx).read_with(cx, |jobs, _| jobs.recorder().clone());
    assert!(is_recording(&recorder, cx));
    recorder.update(cx, Recorder::stop);
    app.wait(Duration::from_secs(4), cx);
    let note = NoteFolder::new(app.path("Daily"));
    assert!(recorded(&note) > Duration::from_secs(10));
    assert_eq!(texts(&note)[0], "Hello");
    assert!(!app.path("Standup").exists());
}

#[gpui_kit::test]
fn a_recording_ends_when_its_note_is_deleted(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let recorder = app.record("Standup", cx);
    let failures = app.failures(cx);
    fs::remove_dir_all(app.path("Standup")).unwrap();
    app.disk_changed(cx);
    app.wait(Duration::from_secs(4), cx);
    assert_eq!(failures.borrow()[0].title, "The recording of “Standup” has ended");
    assert!(!recorder.read_with(cx, |recorder, _| recorder.is_active()));
    assert!(!app.path("Standup").exists());
}

#[gpui_kit::test]
fn a_note_gets_its_title_only_once_its_transcript_is_corrected(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    app.simbi.settings.update(cx, |settings, cx| settings.update(|settings| settings.ai_notes_enabled = false, cx));
    let recorder = app.record("New Note", cx);
    assert_eq!(app.turns(), 1, "the fixer reads its instructions");
    app.server.end_next_turn(Some("Weekly Sync"));
    recorder.update(cx, Recorder::stop);
    app.wait(Duration::from_secs(4), cx);
    assert_eq!(app.turns(), 2, "there is a title");
    assert!(app.path("New Note").exists());

    // It can't check the cue that came meanwhile, not even at the second try.
    app.server.refuse("turn/start", 2);
    let thread = "thread-1".into();
    app.server.send(&ServerEvent::TurnEnded { thread, turn: Some("turn-1".into()), failure: None });
    app.wait(Duration::from_secs(1), cx);
    assert!(app.path("Weekly Sync").exists());
}

/// Eight seconds of silence, in which the scripted models hear someone talk.
fn write_wav(path: &Path) {
    const SAMPLES: u32 = 8 * SAMPLE_RATE;
    let mut file = Vec::new();
    file.extend(b"RIFF");
    file.extend((36 + 2 * SAMPLES).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    // Whole numbers, one channel.
    file.extend([1_u16, 1].map(u16::to_le_bytes).concat());
    file.extend([SAMPLE_RATE, 2 * SAMPLE_RATE].map(u32::to_le_bytes).concat());
    file.extend([2_u16, 16].map(u16::to_le_bytes).concat());
    file.extend(b"data");
    file.extend((2 * SAMPLES).to_le_bytes());
    file.resize(file.len() + 2 * SAMPLES as usize, 0);
    fs::write(path, file).unwrap();
}

#[gpui_kit::test]
fn an_imported_file_waits_for_the_recording_and_follows_it(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    // The fixer has nothing to correct, neither in the recording nor in the file.
    (0..8).for_each(|_| app.server.end_next_turn(None));
    let recorder = app.record("Standup", cx);
    let (note, jobs) = (NoteFolder::new(app.path("Standup")), app.jobs_of("Standup", cx));
    let importer = jobs.read_with(cx, |jobs, _| jobs.importer().clone());
    let file = app.path("call.wav");
    write_wav(&file);

    importer.update(cx, |importer, cx| importer.start(&file, cx));
    app.wait(Duration::from_secs(1), cx);
    let is_waiting = |importer: &Importer| matches!(importer.current().unwrap().stage, ImportStage::Waiting);
    assert!(importer.read_with(cx, |importer, _| is_waiting(importer)));
    assert!(is_recording(&recorder, cx));

    recorder.update(cx, Recorder::stop);
    app.wait(Duration::from_secs(10), cx);
    assert!(!importer.read_with(cx, |importer, _| importer.is_active()));
    assert_eq!(texts(&note), ["Hello", "Hello"]);
    assert!(recorded(&note) > Duration::from_secs(15));
}

#[gpui_kit::test]
fn a_file_without_sound_is_not_imported_and_says_so(cx: &mut TestAppContext) {
    let app = TestApp::start(cx);
    let note = app.add_note("Standup", cx);
    let importer = app.jobs_of("Standup", cx).read_with(cx, |jobs, _| jobs.importer().clone());
    let file = app.path("call.mp3");
    fs::write(&file, "not a recording").unwrap();
    importer.update(cx, |importer, cx| importer.start(&file, cx));
    app.wait(Duration::from_secs(1), cx);
    assert!(importer.read_with(cx, |importer, _| !importer.is_active() && importer.failure().is_some()));
    assert!(!note.audio_file().exists());
}
