use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use simbi_audio::webm::AudioFile;
use simbi_audio::{Clip, ClipDevices, MediaError, Microphone, Pace, Sources};
use simbi_codex::TranscriptionError;
use simbi_codex::testing::FakeServer;
use simbi_core::note::{ImportStatus, MediaImport};
use simbi_core::{ModelChoice, NoteFolder, NoteState, Transcript};
use tempfile::TempDir;
use tokio::sync::mpsc;

use super::*;
use crate::grid::{FRAME_SAMPLES, SAMPLE_RATE};
use crate::recording::{Recording, StartError};
use crate::speech::scripted::Script;
use crate::testing::{FakeTranscriber, add_audio, copy, files_in, sound, temporary_note, transcript};
use crate::transcription::Busy;

/// 18.4 seconds: someone talks, there is a long pause, and then someone else talks.
const FRAMES: usize = 230;
const SAMPLES: usize = FRAMES * FRAME_SAMPLES;
const TWO_SPEAKERS: Script = Script::new(
    |frame| match frame {
        0..100 => Some(0),
        130.. => Some(1),
        _ => None,
    },
    |chunk| !(32..40).contains(&chunk),
);
const LINES: [&str; 5] = ["start 1", "1 Speaker 1: text", "gap", "2 Speaker 2: text", "end 1"];

/// 4 seconds of speech and 2 of silence, over and over, one cue each.
const MANY_CUES: Script = Script::new(|_| Some(0), |chunk| chunk % 24 < 16);
const SAMPLES_PER_CUE: usize = 24 * 4_096;

type Blocks = mpsc::Sender<Result<Vec<f32>, MediaError>>;

struct Fixture {
    _folder: TempDir,
    note: NoteFolder,
    transcription: Transcription,
}

impl Fixture {
    fn new(transcriber: FakeTranscriber) -> Self {
        let (folder, note) = temporary_note();
        let transcription = Transcription::open(note.clone(), Arc::new(transcriber));
        Self { _folder: folder, note, transcription }
    }

    /// Imports a file whose blocks the test sends.
    fn import(&self, file: &str, script: Script) -> (Import, Blocks) {
        let (blocks, received) = mpsc::channel(100);
        let models = async move { Ok(script.detectors()) };
        (Import::run(&self.transcription, file.into(), || received.into(), models, None), blocks)
    }

    fn import_whole(&self, file: &str, script: Script) -> Import {
        let (import, blocks) = self.import(file, script);
        send(&blocks, SAMPLES);
        import
    }

    fn state(&self) -> NoteState {
        NoteState::load(&self.note).unwrap()
    }

    fn status_of(&self, file: &str) -> Option<ImportStatus> {
        status_of(&self.note, file)
    }

    fn audio_end(&self) -> u64 {
        AudioFile::open(&self.note.audio_file()).unwrap().end()
    }
}

fn status_of(note: &NoteFolder, file: &str) -> Option<ImportStatus> {
    NoteState::load(note).unwrap().imports.get(&file.into()).map(|MediaImport { status }| *status)
}

fn send(blocks: &Blocks, samples: usize) {
    for block in sound(samples).chunks(SAMPLE_RATE) {
        blocks.try_send(Ok(block.to_vec())).unwrap();
    }
}

fn is_transcribing(stage: &ImportStage) -> bool {
    matches!(stage, ImportStage::Transcribing { .. })
}

#[tokio::test(start_paused = true)]
async fn a_file_becomes_a_session() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    fixture.import_whole("meeting.m4a", TWO_SPEAKERS).finished().await.unwrap();
    assert_eq!(transcript(&fixture.note), LINES);
    assert_eq!(fixture.audio_end(), SAMPLES as u64);
    let state = fixture.state();
    assert_eq!((state.recording.next_cue_index, state.recording.session_count), (3, 1));
    assert_eq!((state.recording.total_samples, state.active_import), (SAMPLES as u64, None));
    assert_eq!(fixture.status_of("meeting.m4a"), Some(ImportStatus::Done));
    assert!(files_in(&fixture.note.pending_dir()).is_empty());

    // The next one goes on behind it, and may end anywhere.
    let (import, blocks) = fixture.import("more.mp4", TWO_SPEAKERS);
    send(&blocks, SAMPLES - 700);
    drop(blocks);
    import.finished().await.unwrap();
    assert_eq!(transcript(&fixture.note).len(), 10);
    let transcript = Transcript::load(&fixture.note.transcript_file()).unwrap();
    let times: Vec<_> = transcript.cues().map(|cue| (cue.start.as_millis(), cue.end.as_millis())).collect();
    let end = (2 * SAMPLES as u128 - 700) / 16;
    assert_eq!(times, [(0, 9_120), (9_280, 18_400), (18_400, 27_520), (27_680, end)]);
}

#[tokio::test(start_paused = true)]
async fn every_stage_is_shown() {
    let fixture = Fixture::new(FakeTranscriber::new(|_, before| match before {
        0 => Err(TranscriptionError::SignedOut),
        _ => Ok("hello".into()),
    }));
    let (import, blocks) = fixture.import("meeting.m4a", TWO_SPEAKERS);
    let mut stage = import.stage();
    assert!(matches!(*stage.borrow(), ImportStage::Waiting));
    send(&blocks, SAMPLE_RATE);
    let one_second =
        |stage: &ImportStage| matches!(stage, ImportStage::Analyzing { decoded } if decoded.as_secs() == 1);
    stage.wait_for(one_second).await.unwrap();
    assert_eq!(fixture.status_of("meeting.m4a"), Some(ImportStatus::Analyzing));
    send(&blocks, SAMPLES - SAMPLE_RATE);
    drop(blocks);
    let held =
        |stage: &ImportStage| matches!(stage, ImportStage::Transcribing { total: 2, hold: Some(Hold::SignedOut), .. });
    stage.wait_for(held).await.unwrap();
    assert_eq!(fixture.status_of("meeting.m4a"), Some(ImportStatus::Transcribing));
    assert_eq!(fixture.transcription.status().borrow().importing.as_ref().unwrap(), &"meeting.m4a");
}

#[tokio::test(start_paused = true)]
async fn a_silent_file_is_imported_without_cues() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    fixture.import_whole("rain.wav", Script::new(|_| None, |_| false)).finished().await.unwrap();
    assert_eq!(transcript(&fixture.note), ["start 1", "end 1"]);
    assert_eq!(fixture.audio_end(), SAMPLES as u64);
}

#[tokio::test(start_paused = true)]
async fn a_failed_import_leaves_the_note_as_it_was() {
    let unreadable = || Err(MediaError::Unreadable("broken".into()));
    type Prepare = fn(&NoteFolder);
    let nothing: Prepare = |_| {};
    let no_room: Prepare = |note| fs::write(note.pending_dir(), "").unwrap();
    let cases = [
        ("broken.mp4 could not be decoded. Choose an audio or video file.", Some(unreadable()), TWO_SPEAKERS, nothing),
        ("broken.mp4 has no audio to import.", Some(Err(MediaError::NoAudio)), TWO_SPEAKERS, nothing),
        ("Importing broken.mp4 failed. Try again.", None, TWO_SPEAKERS.speakers_fail_at_push(2), nothing),
        ("Importing broken.mp4 failed. Try again.", None, TWO_SPEAKERS.voice_fails_at_push(1), nothing),
        (
            "Importing broken.mp4 failed. The recording can't be saved. Check that your disk has free space.",
            None,
            TWO_SPEAKERS,
            no_room,
        ),
    ];
    for (message, last_block, script, prepare) in cases {
        let fixture = Fixture::new(FakeTranscriber::saying("text"));
        let (import, blocks) = fixture.import("before.m4a", TWO_SPEAKERS);
        send(&blocks, SAMPLE_RATE);
        drop(blocks);
        import.finished().await.unwrap();
        _ = fs::remove_dir(fixture.note.pending_dir());
        prepare(&fixture.note);
        let audio = fs::read(fixture.note.audio_file()).unwrap();
        let (text, before) = (transcript(&fixture.note), fixture.state());

        let (import, blocks) = fixture.import("broken.mp4", script);
        send(&blocks, SAMPLES);
        if let Some(block) = last_block {
            blocks.try_send(block).unwrap();
        }
        drop(blocks);
        assert_eq!(import.finished().await.unwrap_err().to_string(), message);
        fixture.transcription.complete().await.unwrap();
        assert!(fs::read(fixture.note.audio_file()).unwrap() == audio, "{message}");
        assert_eq!(transcript(&fixture.note), text);
        assert_eq!(fixture.status_of("broken.mp4"), Some(ImportStatus::Failed));
        let after = fixture.state();
        assert_eq!((after.recording, after.active_import), (before.recording, None));
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_import_can_be_tried_again() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let failing = fixture.import_whole("talk.m4a", TWO_SPEAKERS.speakers_fail_at_finish());
    failing.finished().await.unwrap_err();
    fixture.import_whole("talk.m4a", TWO_SPEAKERS).finished().await.unwrap();
    assert_eq!(fixture.status_of("talk.m4a"), Some(ImportStatus::Done));
    assert_eq!(transcript(&fixture.note), LINES);
}

#[tokio::test(start_paused = true)]
async fn a_file_without_any_sound_leaves_nothing() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let (import, _) = fixture.import("empty.wav", TWO_SPEAKERS);
    assert!(matches!(import.finished().await, Err(ImportError::NoAudio(_))));
    fixture.transcription.complete().await.unwrap();
    assert!(!fixture.note.audio_file().exists() && !fixture.note.transcript_file().exists());
}

#[tokio::test(start_paused = true)]
async fn without_models_nothing_is_touched() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let models = async { Err(SpeechModelError::Download("offline".into())) };
    let import = Import::run(&fixture.transcription, "a.m4a".into(), || panic!("not needed"), models, None);
    assert!(matches!(import.finished().await, Err(ImportError::Models(_))));
    assert_eq!(fixture.status_of("a.m4a"), Some(ImportStatus::Failed));
    assert!(!fixture.note.audio_file().exists());
}

#[tokio::test(start_paused = true)]
async fn a_format_that_cannot_be_read_is_refused_at_once() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    for file in ["notes.pdf", "talk.webm"] {
        let import = Import::start(&fixture.transcription, Path::new(file), async { unreachable!() }, None);
        assert!(matches!(import.finished().await, Err(ImportError::Unsupported)));
        assert_eq!(import.file(), &file);
    }
    assert_eq!(files_in(fixture.note.path()), ["note.md"]);
}

#[tokio::test(start_paused = true)]
async fn an_import_uploads_five_cues_at_once() {
    let transcriber = Arc::new(FakeTranscriber::saying("text"));
    let (_folder, note) = temporary_note();
    let transcription = Transcription::open(note.clone(), transcriber.clone());
    let (blocks, received) = mpsc::channel(100);
    send(&blocks, 12 * SAMPLES_PER_CUE);
    drop(blocks);
    let models = async { Ok(MANY_CUES.detectors()) };
    let import = Import::run(&transcription, "long.m4a".into(), || received.into(), models, None);
    import.finished().await.unwrap();
    assert_eq!(transcript(&note).iter().filter(|line| line.contains("text")).count(), 12);
    assert_eq!(transcriber.most_at_once(), 5);
}

fn quiet_microphone() -> (Sources, Arc<ClipDevices>) {
    let sources = Sources { microphone: Some(Microphone::SystemDefault), system_audio: false };
    let microphone = Some(Clip::new(sound(SAMPLES)));
    (sources, Arc::new(ClipDevices { microphone, system_audio: None, pace: Pace::RealTime }))
}

#[tokio::test(start_paused = true)]
async fn imports_and_recordings_take_turns() {
    let fixture = Fixture::new(FakeTranscriber::new(|_, before| match before {
        0 => Err(TranscriptionError::SignedOut),
        _ => Ok("hello".into()),
    }));
    let record = || async {
        let (sources, devices) = quiet_microphone();
        let models = async { Ok(TWO_SPEAKERS.detectors()) };
        Recording::start(&fixture.transcription, sources, devices, models, None).await
    };
    let recording = record().await.unwrap();
    let (first, blocks) = fixture.import("first.m4a", TWO_SPEAKERS);
    let second = fixture.import_whole("second.m4a", TWO_SPEAKERS);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(matches!(*first.stage().borrow(), ImportStage::Waiting));
    recording.stop().await.unwrap();

    first.stage().wait_for(|stage| matches!(stage, ImportStage::Analyzing { .. })).await.unwrap();
    assert!(matches!(*second.stage().borrow(), ImportStage::Waiting));
    assert!(matches!(record().await, Err(StartError::Busy(Busy::Import))));
    send(&blocks, SAMPLES);
    drop(blocks);

    // While the first one is only being uploaded, a recording is welcome.
    first.stage().wait_for(is_transcribing).await.unwrap();
    let recording = record().await.unwrap();
    first.finished().await.unwrap();
    recording.stop().await.unwrap();
    second.finished().await.unwrap();
    let lines = transcript(&fixture.note);
    let marks: Vec<_> = lines.iter().filter(|line| line.starts_with("start") || line.starts_with("end")).collect();
    assert_eq!(marks, ["start 1", "end 1", "start 2", "end 2", "start 3", "end 3", "start 4", "end 4"]);
}

#[tokio::test(start_paused = true)]
async fn a_crash_undoes_an_import_until_its_cues_are_cut_and_never_after() {
    let hanging = FakeTranscriber::new(|_, _| Err(TranscriptionError::Unreachable("offline".into())));
    let fixture = Fixture::new(hanging);
    add_audio(&fixture.note, 0, SAMPLE_RATE);
    fixture.transcription.retire().await;
    // The first five are uploaded at once.
    let transcriber = FakeTranscriber::new(|cue, _| match cue {
        1..=5 => Ok("text".into()),
        _ => Err(TranscriptionError::Unreachable("offline".into())),
    });
    let fixture =
        Fixture { transcription: Transcription::open(fixture.note.clone(), Arc::new(transcriber)), ..fixture };

    let copies = tempfile::tempdir().unwrap();
    let crash = |name: &str| {
        let crashed = NoteFolder::new(copies.path().join(name).join("Standup"));
        copy(fixture.note.path(), crashed.path());
        let transcription = Transcription::open(crashed.clone(), Arc::new(FakeTranscriber::saying("text")));
        (crashed, transcription)
    };
    let (import, blocks) = fixture.import("talk.m4a", MANY_CUES);
    let mut stage = import.stage();
    send(&blocks, 5 * SAMPLE_RATE);
    stage
        .wait_for(|stage| matches!(stage, ImportStage::Analyzing { decoded } if decoded.as_secs() == 5))
        .await
        .unwrap();
    let (crashed, transcription) = crash("decoding");
    assert!(AudioFile::open(&crashed.audio_file()).unwrap().end() > SAMPLE_RATE as u64);
    transcription.complete().await.unwrap();
    assert_eq!(AudioFile::open(&crashed.audio_file()).unwrap().end(), SAMPLE_RATE as u64);
    assert_eq!(status_of(&crashed, "talk.m4a"), Some(ImportStatus::Failed));
    assert_eq!(transcription.status().borrow().interrupted_import.as_ref().unwrap(), &"talk.m4a");

    send(&blocks, 7 * SAMPLES_PER_CUE - 5 * SAMPLE_RATE);
    drop(blocks);
    stage.wait_for(|stage| matches!(stage, ImportStage::Transcribing { done: 5, total: 7, .. })).await.unwrap();
    let (crashed, transcription) = crash("uploading");
    transcription.complete().await.unwrap();
    let lines = transcript(&crashed);
    let cues: Vec<_> = lines.iter().filter(|line| line.contains("Speaker 1: text")).collect();
    assert!(cues.len() == 7 && cues[6].starts_with('7'), "{lines:?}");
    assert_eq!((lines[0].as_str(), lines.last().unwrap().as_str()), ("start 2", "end 2"));
    assert_eq!(status_of(&crashed, "talk.m4a"), Some(ImportStatus::Done));
    assert!(NoteState::load(&crashed).unwrap().active_import.is_none());
}

#[tokio::test(start_paused = true)]
async fn retiring_a_note_ends_its_import() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let (import, _blocks) = fixture.import("talk.m4a", TWO_SPEAKERS);
    let waiting = fixture.import_whole("next.m4a", TWO_SPEAKERS);
    import.stage().wait_for(|stage| matches!(stage, ImportStage::Analyzing { .. })).await.unwrap();
    // The decoder is stuck.
    fixture.transcription.retire().await;
    assert!(matches!(import.finished().await, Err(ImportError::Retired(_))));
    assert!(matches!(waiting.finished().await, Err(ImportError::Retired(_))));

    let reopened = Transcription::open(fixture.note.clone(), Arc::new(FakeTranscriber::saying("text")));
    reopened.complete().await.unwrap();
    assert_eq!(fixture.status_of("talk.m4a"), Some(ImportStatus::Failed));
    assert!(!fixture.note.audio_file().exists());
}

/// A fixer whose Codex capitalizes every "text" in its copy, or refuses to start. Only
/// the turn with its instructions ends by itself.
fn fixer(note: &NoteFolder, works: bool) -> (TranscriptFixer, FakeServer) {
    let (server, codex) = FakeServer::start();
    if works {
        let (copy, instructed) = (note.fixer_transcript_file(), AtomicBool::new(false));
        codex.on("turn/start", move || {
            if instructed.swap(true, Ordering::Relaxed) {
                let transcript = fs::read_to_string(&copy).unwrap();
                fs::write(&copy, transcript.replace("text", "Text")).unwrap();
            }
        });
        codex.end_next_turn(None);
    } else {
        codex.refuse("thread/start", 100);
    }
    (TranscriptFixer::new(server, note.clone(), ModelChoice::default(), "fix it".into()), codex)
}

#[tokio::test(start_paused = true)]
async fn the_fixer_reviews_an_import_once_in_the_end() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let (fixer, codex) = fixer(&fixture.note, true);
    let (blocks, received) = mpsc::channel(100);
    send(&blocks, SAMPLES);
    drop(blocks);
    let models = async { Ok(TWO_SPEAKERS.detectors()) };
    let import = Import::run(&fixture.transcription, "a.m4a".into(), || received.into(), models, Some(fixer));
    codex.asked("turn/start", 2).await;
    assert!(matches!(*import.stage().borrow(), ImportStage::Fixing));
    assert_eq!(transcript(&fixture.note), LINES);
    codex.end_turn();
    import.finished().await.unwrap();
    assert_eq!(transcript(&fixture.note), LINES.map(|line| line.replace("text", "Text")));
    assert_eq!(codex.prompts()[1..], ["Cues 1..2 are new: review and fix."]);
}

#[tokio::test(start_paused = true)]
async fn an_import_is_finished_even_if_the_fixer_cannot_start() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let (fixer, _codex) = fixer(&fixture.note, false);
    let (blocks, received) = mpsc::channel(100);
    send(&blocks, SAMPLES);
    drop(blocks);
    let models = async { Ok(TWO_SPEAKERS.detectors()) };
    let import = Import::run(&fixture.transcription, "a.m4a".into(), || received.into(), models, Some(fixer));
    import.finished().await.unwrap();
    assert_eq!(transcript(&fixture.note), LINES);
}

#[tokio::test(start_paused = true)]
async fn a_recording_is_fixed_while_it_goes_on_and_does_not_need_the_fixer() {
    for works in [true, false] {
        let fixture = Fixture::new(FakeTranscriber::saying("text"));
        let (fixer, codex) = fixer(&fixture.note, works);
        for _ in 0..2 {
            codex.end_next_turn(None);
        }
        let mut status = fixer.status();
        let (sources, devices) = quiet_microphone();
        let models = async { Ok(TWO_SPEAKERS.detectors()) };
        let mut recording =
            Recording::start(&fixture.transcription, sources, devices, models, Some(fixer)).await.unwrap();
        recording.ended().await.unwrap();
        fixture.transcription.complete().await.unwrap();
        status.wait_for(|status| *status == FixerStatus::Done).await.unwrap();
        fixture.transcription.retire().await;
        let lines = transcript(&fixture.note);
        assert_eq!((lines[0].as_str(), lines.last().unwrap().as_str()), ("start 1", "end 1"));
        let word = if works { "Text" } else { "text" };
        let cues: Vec<_> = lines.iter().filter(|line| line.to_lowercase().contains("text")).collect();
        assert!(cues.len() >= 2 && cues.iter().all(|line| line.contains(word)), "{lines:?}");
    }
}
