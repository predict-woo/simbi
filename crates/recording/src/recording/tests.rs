use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as blocking;

use simbi_audio::capture::{Format, Input, InputStatus, OpenError, OpenMicrophone};
use simbi_audio::webm::AudioFile;
use simbi_audio::{Clip, ClipDevices, Microphone, Pace, duration_of};
use simbi_codex::TranscriptionError;
use simbi_core::{NoteFolder, NoteState, Transcript};
use tempfile::TempDir;
use tokio::sync::Notify;
use tokio::time::sleep;

use super::*;
use crate::grid::{FRAME_SAMPLES, SAMPLE_RATE};
use crate::inspector::InspectorTimeline;
use crate::speech::scripted::Script;
use crate::speech::{ModelError, Probabilities, SpeakerDetector};
use crate::testing::{FakeTranscriber, copy, files_in, sound, temporary_note, transcript};
use crate::transcription::Hold;

/// 12 seconds: someone talks, there is a pause, and then someone else talks.
const FRAMES: usize = 150;
const TWO_SPEAKERS: Script = Script::new(
    |frame| match frame {
        0..40 => Some(0),
        80..130 => Some(1),
        _ => None,
    },
    |chunk| matches!(chunk, 0..=12 | 25..=40),
);
const MICROPHONE: Sources = Sources { microphone: Some(Microphone::SystemDefault), system_audio: false };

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

    async fn start(&self, script: Script, devices: impl Devices) -> Result<Recording, StartError> {
        Recording::start(&self.transcription, MICROPHONE, Arc::new(devices), async { Ok(script.detectors()) }, None)
            .await
    }

    /// Records a whole session.
    async fn record(&self, script: Script) {
        let mut recording = self.start(script, playing(FRAMES, Pace::FullSpeed)).await.unwrap();
        recording.ended().await.unwrap();
    }

    fn state(&self) -> NoteState {
        NoteState::load(&self.note).unwrap()
    }

    fn audio_end(&self) -> u64 {
        AudioFile::open(&self.note.audio_file()).unwrap().end()
    }

    /// Start and end of every cue in milliseconds.
    fn cue_times(&self) -> Vec<(u128, u128)> {
        let transcript = Transcript::load(&self.note.transcript_file()).unwrap();
        transcript.cues().map(|cue| (cue.start.as_millis(), cue.end.as_millis())).collect()
    }
}

/// A microphone that hears so many frames of a quiet tone.
fn playing(frames: usize, pace: Pace) -> ClipDevices {
    ClipDevices { microphone: Some(Clip::new(sound(frames * FRAME_SAMPLES))), system_audio: None, pace }
}

#[tokio::test(start_paused = true)]
async fn a_recording_becomes_audio_and_a_transcript_and_the_next_one_goes_on_behind_it() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    fixture.record(TWO_SPEAKERS).await;
    fixture.transcription.complete().await.unwrap();
    assert_eq!(transcript(&fixture.note), ["start 1", "1 Speaker 1: text", "2 Speaker 2: text", "end 1"]);
    // The pause is kept in the audio but belongs to no cue.
    assert_eq!(fixture.cue_times(), [(0, 3_600), (5_440, 12_000)]);
    let samples = (FRAMES * FRAME_SAMPLES) as u64;
    assert_eq!(fixture.audio_end(), samples);
    let state = fixture.state().recording;
    assert_eq!((state.next_cue_index, state.session_count, state.total_samples), (3, 1, samples));
    assert_eq!(state.active_session, None);

    fixture.record(TWO_SPEAKERS).await;
    fixture.transcription.complete().await.unwrap();
    assert_eq!(transcript(&fixture.note)[4..], ["start 2", "3 Speaker 1: text", "4 Speaker 2: text", "end 2"]);
    assert_eq!(fixture.cue_times()[2..], [(12_000, 15_600), (17_440, 24_000)]);
    assert_eq!(fixture.audio_end(), 2 * samples);
    assert!(files_in(&fixture.note.pending_dir()).is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_status_shows_time_level_speaker_and_sources() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    let mut status = recording.status();
    status.wait_for(|status| status.speaker == Some(0)).await.unwrap();
    status.wait_for(|status| status.speaker.is_none()).await.unwrap();
    let shown = status.wait_for(|status| status.speaker == Some(1)).await.unwrap().clone();
    assert!((6_400..9_000).contains(&shown.elapsed.as_millis()), "{shown:?}");
    assert!((0.2..=0.25).contains(&shown.level), "{shown:?}");
    assert_eq!((shown.microphone, shown.system_audio), (Some(SourceState::Live), None));

    recording.stop().await.unwrap();
    let shown = status.borrow().clone();
    assert!(matches!(shown.phase, RecordingPhase::Ended));
    assert_eq!((shown.level, shown.speaker), (0.0, None));
    assert_eq!(shown.elapsed, duration_of(fixture.state().recording.total_samples));
}

#[tokio::test(start_paused = true)]
async fn a_muted_recording_goes_on_in_silence() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    let mut status = recording.status();
    let started = status.wait_for(|status| status.level > 0.2).await.unwrap().elapsed;
    recording.mute().set(true);
    let muted = status.wait_for(|status| status.level == 0.0).await.unwrap().elapsed;
    assert!(muted > started);
    recording.mute().set(false);
    assert!(status.wait_for(|status| status.level > 0.2).await.unwrap().elapsed > muted);
}

#[tokio::test(start_paused = true)]
async fn stopping_keeps_everything_heard_until_then() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    sleep(Duration::from_millis(2_030)).await;
    recording.stop().await.unwrap();
    fixture.transcription.complete().await.unwrap();
    assert_eq!(transcript(&fixture.note), ["start 1", "1 Speaker 1: text", "end 1"]);
    let recorded = fixture.state().recording.total_samples;
    assert!((32_000..=33_000).contains(&recorded), "{recorded}");
    assert_eq!(fixture.cue_times(), [(0, u128::from(recorded) / 16)]);
}

#[tokio::test(start_paused = true)]
async fn a_dropped_recording_is_closed_too() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    sleep(Duration::from_secs(2)).await;
    drop(recording);
    sleep(Duration::from_secs(5)).await;
    assert_eq!(transcript(&fixture.note), ["start 1", "1 Speaker 1: text", "end 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_recording_without_sound_leaves_no_trace() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let recording = fixture.start(TWO_SPEAKERS, playing(0, Pace::FullSpeed)).await.unwrap();
    recording.stop().await.unwrap();
    fixture.transcription.complete().await.unwrap();
    assert_eq!(files_in(fixture.note.path()), ["note.md"]);

    fixture.record(TWO_SPEAKERS).await;
    let before = fs::read(fixture.note.audio_file()).unwrap();
    let recording = fixture.start(TWO_SPEAKERS, playing(0, Pace::FullSpeed)).await.unwrap();
    recording.stop().await.unwrap();
    assert_eq!(fs::read(fixture.note.audio_file()).unwrap(), before);
    assert_eq!(fixture.state().recording.session_count, 1);
}

#[tokio::test(start_paused = true)]
async fn offline_a_recording_goes_on_and_is_transcribed_after_the_next_launch() {
    let offline = FakeTranscriber::new(|_, _| Err(TranscriptionError::Unreachable("no route".into())));
    let fixture = Fixture::new(offline);
    fixture.record(TWO_SPEAKERS).await;
    fixture.transcription.status().wait_for(|status| status.hold == Some(Hold::Offline)).await.unwrap();
    assert_eq!(transcript(&fixture.note), ["start 1"]);

    fixture.transcription.retire().await;
    let reopened = Transcription::open(fixture.note.clone(), Arc::new(FakeTranscriber::saying("text")));
    reopened.complete().await.unwrap();
    assert_eq!(transcript(&fixture.note), ["start 1", "1 Speaker 1: text", "2 Speaker 2: text", "end 1"]);
}

/// Copies the note every 90 ms of a recording and opens each copy, as after a crash.
#[tokio::test(start_paused = true)]
async fn a_crash_at_any_moment_loses_no_cue_and_leaves_a_note_that_can_be_recorded() {
    let fixture = Fixture::new(FakeTranscriber::new(|cue, before| {
        // Some texts are there soon, others never.
        if cue % 2 == 1 || before > 3 { Ok(format!("text {cue}")) } else { Err(TranscriptionError::SignedOut) }
    }));
    fixture.record(TWO_SPEAKERS).await;
    fixture.transcription.complete().await.unwrap();
    let recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    let copies = tempfile::tempdir().unwrap();
    for moment in 0..160 {
        let crashed = NoteFolder::new(copies.path().join(moment.to_string()).join("Standup"));
        copy(fixture.note.path(), crashed.path());
        let recorded = AudioFile::open(&crashed.audio_file()).unwrap().end();
        let state = NoteState::load(&crashed).unwrap().recording;
        let audio_of_finished_sessions = (FRAMES * FRAME_SAMPLES) as u64;
        assert!(
            recorded == audio_of_finished_sessions || state.active_session.is_some() || state.session_count == 2,
            "the note has to know about a session before it has any of its audio"
        );

        let reopened = Transcription::open(crashed.clone(), Arc::new(FakeTranscriber::saying("text")));
        reopened.complete().await.unwrap();
        let lines = transcript(&crashed);
        let cues: Vec<_> = lines.iter().filter_map(|line| line.split_once(' ')?.0.parse::<u32>().ok()).collect();
        assert_eq!(cues, (1..=cues.len() as u32).collect::<Vec<_>>(), "moment {moment}: {lines:?}");
        assert!(cues.len() >= 2, "moment {moment}: {lines:?}");
        let marks: Vec<_> = lines.iter().filter(|line| line.starts_with("start") || line.starts_with("end")).collect();
        let sessions = NoteState::load(&crashed).unwrap().recording.session_count;
        assert_eq!(marks.last().unwrap().as_str(), format!("end {sessions}"), "moment {moment}: {lines:?}");
        assert_eq!(marks.len() as u32, 2 * sessions, "moment {moment}: {lines:?}");
        assert!(files_in(&crashed.pending_dir()).is_empty());

        // The note goes on behind what is there.
        let timeline = reopened.claim_for_recording().await.unwrap();
        assert_eq!(timeline.state.next_cue_index as usize, cues.len() + 1);
        assert!(timeline.state.total_samples >= recorded);
        Encoder::resume(&crashed.audio_file(), timeline.state.total_samples).unwrap();
        drop(timeline);
        reopened.retire().await;
        sleep(Duration::from_millis(90)).await;
    }
    recording.stop().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_failing_model_never_stops_a_recording() {
    let speakers = TWO_SPEAKERS.speakers_fail_at_push(3);
    let speakers_at_the_end = TWO_SPEAKERS.speakers_fail_at_finish();
    let voice = TWO_SPEAKERS.voice_fails_at_push(3);
    for script in [speakers, speakers_at_the_end, voice] {
        let fixture = Fixture::new(FakeTranscriber::saying("text"));
        fixture.record(script).await;
        fixture.transcription.complete().await.unwrap();
        assert_eq!(fixture.audio_end(), (FRAMES * FRAME_SAMPLES) as u64);
        let times = fixture.cue_times();
        assert_eq!(times.first().unwrap().0, 0);
        assert_eq!(times.last().unwrap().1, 12_000, "{times:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_disk_that_refuses_cues_ends_the_recording_and_keeps_the_audio() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    // A file in the place of the folder.
    fs::create_dir(fixture.note.state_dir()).unwrap();
    fs::write(fixture.note.pending_dir(), "").unwrap();
    let mut recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    let error = recording.ended().await.unwrap_err();
    assert!(matches!(error, RecordingError::Write(_)));
    assert_eq!(
        error.to_string(),
        "Recording stopped. The recording can't be saved. Check that your disk has free space."
    );
    let state = fixture.state().recording;
    assert_eq!((state.session_count, state.active_session), (1, None));
    assert_eq!(state.total_samples, fixture.audio_end());
    assert!(state.total_samples > 0);
    fixture.transcription.complete().await.unwrap();
    assert_eq!(transcript(&fixture.note), ["start 1", "end 1"]);

    fs::remove_file(fixture.note.pending_dir()).unwrap();
    fixture.record(TWO_SPEAKERS).await;
    fixture.transcription.complete().await.unwrap();
    assert_eq!(transcript(&fixture.note)[2..], ["start 2", "1 Speaker 1: text", "2 Speaker 2: text", "end 2"]);
}

#[tokio::test(start_paused = true)]
async fn a_session_that_cannot_be_noted_records_nothing() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    fixture.transcription.complete().await.unwrap();
    fs::create_dir_all(fixture.note.state_file()).unwrap();
    let mut recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    assert!(matches!(recording.ended().await, Err(RecordingError::Write(_))));
    assert!(!fixture.note.audio_file().exists() && !fixture.note.transcript_file().exists());
}

#[tokio::test(start_paused = true)]
async fn an_audio_file_that_cannot_be_written_is_noticed_before_anything_is_recorded() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    fs::create_dir(fixture.note.audio_file()).unwrap();
    let error = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::FullSpeed)).await.unwrap_err();
    assert!(matches!(error, StartError::Audio(_)), "{error}");
    fs::remove_dir(fixture.note.audio_file()).unwrap();
    fixture.record(TWO_SPEAKERS).await;
}

#[tokio::test(start_paused = true)]
async fn a_start_that_fails_leaves_the_note_free() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let no_model = async { Err(SpeechModelError::Download("offline".into())) };
    let devices = Arc::new(playing(FRAMES, Pace::FullSpeed));
    let error = Recording::start(&fixture.transcription, MICROPHONE, devices, no_model, None).await.unwrap_err();
    assert_eq!(error.to_string(), "Couldn't download the speaker model. Check your connection, then try again.");

    let deaf = ClipDevices { microphone: None, system_audio: None, pace: Pace::FullSpeed };
    let error = fixture.start(TWO_SPEAKERS, deaf).await.unwrap_err();
    assert!(matches!(error, StartError::Capture(_)), "{error}");
    fixture.transcription.complete().await.unwrap();
    assert_eq!(files_in(fixture.note.path()), ["note.md"]);
    fixture.record(TWO_SPEAKERS).await;
}

/// Tells when the microphone is about to be opened.
struct Opening(ClipDevices, Arc<Notify>);

impl Devices for Opening {
    fn open_microphone(&self, microphone: &Microphone) -> Result<OpenMicrophone, OpenError> {
        self.1.notify_one();
        self.0.open_microphone(microphone)
    }

    fn open_system_audio(&self) -> Result<Box<dyn Input>, OpenError> {
        self.0.open_system_audio()
    }
}

#[tokio::test(start_paused = true)]
async fn a_start_can_be_called_off_at_any_time() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let opening = Arc::new(Notify::new());
    let devices = || Arc::new(Opening(playing(FRAMES, Pace::FullSpeed), opening.clone()));
    let downloading = std::future::pending();
    let start = Recording::start(&fixture.transcription, MICROPHONE, devices(), downloading, None);
    assert!(tokio::time::timeout(Duration::from_secs(60), start).await.is_err());

    let models = async { Ok(TWO_SPEAKERS.detectors()) };
    let start = Recording::start(&fixture.transcription, MICROPHONE, devices(), models, None);
    tokio::select! {
        biased;
        () = opening.notified() => {}
        _ = start => panic!("the microphone was never opened"),
    }
    fixture.transcription.complete().await.unwrap();
    assert_eq!(files_in(fixture.note.path()), ["note.md"]);
    fixture.record(TWO_SPEAKERS).await;
}

#[tokio::test(start_paused = true)]
async fn system_audio_alone_has_to_work() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let sources = Sources { microphone: None, system_audio: true };
    let devices = Arc::new(playing(FRAMES, Pace::FullSpeed));
    let models = async { Ok(TWO_SPEAKERS.detectors()) };
    let error = Recording::start(&fixture.transcription, sources, devices, models, None).await.unwrap_err();
    assert!(matches!(error, StartError::Capture(CaptureError::Open(OpenError::SystemAudioDenied))), "{error}");
}

#[tokio::test(start_paused = true)]
async fn a_note_is_recorded_only_once_at_a_time() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    let error = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap_err();
    assert!(matches!(error, StartError::Busy(Busy::Recording)));
    recording.stop().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn retiring_a_note_closes_its_recording_first() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let mut recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::RealTime)).await.unwrap();
    sleep(Duration::from_secs(2)).await;
    fixture.transcription.retire().await;
    recording.ended().await.unwrap();
    assert_eq!(fixture.state().recording.session_count, 1);

    let reopened = Transcription::open(fixture.note.clone(), Arc::new(FakeTranscriber::saying("text")));
    reopened.complete().await.unwrap();
    assert_eq!(transcript(&fixture.note), ["start 1", "1 Speaker 1: text", "end 1"]);
}

/// A microphone that isn't the chosen one, next to system audio that macOS refuses.
struct Substitutes(ClipDevices);

impl Devices for Substitutes {
    fn open_microphone(&self, microphone: &Microphone) -> Result<OpenMicrophone, OpenError> {
        Ok(OpenMicrophone { stands_in: true, ..self.0.open_microphone(microphone)? })
    }

    fn open_system_audio(&self) -> Result<Box<dyn Input>, OpenError> {
        Err(OpenError::SystemAudioDenied)
    }
}

#[tokio::test(start_paused = true)]
async fn missing_sources_are_shown_and_the_rest_is_recorded() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let sources = Sources { microphone: Some(Microphone::Preferred("gone".into())), system_audio: true };
    let devices = Arc::new(Substitutes(playing(FRAMES, Pace::FullSpeed)));
    let models = async { Ok(TWO_SPEAKERS.detectors()) };
    let mut recording = Recording::start(&fixture.transcription, sources, devices, models, None).await.unwrap();
    recording.ended().await.unwrap();
    let status = recording.status().borrow().clone();
    assert_eq!(status.microphone, Some(SourceState::StandIn));
    assert_eq!(status.system_audio, Some(SourceState::Unavailable(OpenError::SystemAudioDenied)));
    assert_eq!(fixture.state().recording.total_samples, (FRAMES * FRAME_SAMPLES) as u64);
}

/// A microphone that breaks and comes back.
struct Flaky;

struct FlakyInput(u32);

impl Devices for Flaky {
    fn open_microphone(&self, _: &Microphone) -> Result<OpenMicrophone, OpenError> {
        Ok(OpenMicrophone { input: Box::new(FlakyInput(0)), stands_in: false })
    }

    fn open_system_audio(&self) -> Result<Box<dyn Input>, OpenError> {
        Err(OpenError::SystemAudioDenied)
    }
}

impl Input for FlakyInput {
    fn format(&self) -> Format {
        Format { sample_rate: SAMPLE_RATE as u32, channels: 1 }
    }

    fn read(&mut self, sound: &mut Vec<f32>) -> InputStatus {
        self.0 += 1;
        sound.extend([0.1; 320]);
        if self.0 < 50 { InputStatus::Open } else { InputStatus::Ended }
    }
}

#[tokio::test(start_paused = true)]
async fn a_device_that_goes_away_does_not_end_the_recording() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let recording = fixture.start(TWO_SPEAKERS, Flaky).await.unwrap();
    sleep(Duration::from_secs(10)).await;
    assert!(matches!(recording.status().borrow().phase, RecordingPhase::Recording));
    recording.stop().await.unwrap();
    assert!(fixture.state().recording.total_samples > 100 * 320, "it was opened again");
}

/// Never answers until the test lets it.
struct Stuck(blocking::Receiver<()>, Box<dyn SpeakerDetector>);

impl SpeakerDetector for Stuck {
    fn push(&mut self, samples: &[f32]) -> Result<Vec<Probabilities>, ModelError> {
        // Fails once the test has let go of its end.
        _ = self.0.recv();
        self.1.push(samples)
    }

    fn finish(&mut self) -> Result<Vec<Probabilities>, ModelError> {
        self.1.finish()
    }
}

#[tokio::test(start_paused = true)]
async fn sound_is_saved_even_while_the_models_are_stuck() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let (release, stuck) = blocking::channel();
    let Detectors { voice, speakers } = TWO_SPEAKERS.detectors();
    let models = async { Ok(Detectors { voice, speakers: Box::new(Stuck(stuck, speakers)) }) };
    let devices = Arc::new(playing(FRAMES, Pace::RealTime));
    let mut recording = Recording::start(&fixture.transcription, MICROPHONE, devices, models, None).await.unwrap();
    for _ in 0..100 {
        // The clock stands still by itself while a thread is busy.
        tokio::time::advance(Duration::from_millis(100)).await;
        tokio::task::yield_now().await;
    }
    let saved = AudioFile::open(&fixture.note.audio_file()).unwrap().end();
    assert!(saved > 9 * SAMPLE_RATE as u64, "{saved}");

    drop(release);
    recording.ended().await.unwrap();
    fixture.transcription.complete().await.unwrap();
    assert_eq!(fixture.cue_times(), [(0, 3_600), (5_440, 12_000)], "it catches up and cuts in the same places");
}

struct Tracked(Arc<AtomicBool>, Box<dyn SpeakerDetector>);

impl SpeakerDetector for Tracked {
    fn push(&mut self, samples: &[f32]) -> Result<Vec<Probabilities>, ModelError> {
        self.1.push(samples)
    }

    fn finish(&mut self) -> Result<Vec<Probabilities>, ModelError> {
        self.1.finish()
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[tokio::test(start_paused = true)]
async fn the_models_are_given_back_when_the_recording_ends() {
    let deaf = ClipDevices { microphone: None, system_audio: None, pace: Pace::FullSpeed };
    for (devices, starts) in [(playing(FRAMES, Pace::FullSpeed), true), (deaf, false)] {
        let fixture = Fixture::new(FakeTranscriber::saying("text"));
        let given_back = Arc::new(AtomicBool::new(false));
        let Detectors { voice, speakers } = TWO_SPEAKERS.detectors();
        let speakers = Box::new(Tracked(given_back.clone(), speakers));
        let models = async { Ok(Detectors { voice, speakers }) };
        let recording = Recording::start(&fixture.transcription, MICROPHONE, Arc::new(devices), models, None).await;
        assert_eq!(recording.is_ok(), starts);
        if let Ok(mut recording) = recording {
            assert!(!given_back.load(Ordering::Relaxed));
            recording.ended().await.unwrap();
        }
        assert!(given_back.load(Ordering::Relaxed));
    }
}

#[tokio::test(start_paused = true)]
async fn an_inspector_sees_every_step_and_the_texts_that_come_after_the_end() {
    let fixture = Fixture::new(FakeTranscriber::saying("text"));
    let mut recording = fixture.start(TWO_SPEAKERS, playing(FRAMES, Pace::FullSpeed)).await.unwrap();
    let mut events = recording.inspect();
    recording.ended().await.unwrap();
    fixture.transcription.complete().await.unwrap();
    drop(recording);

    let mut timeline = InspectorTimeline::default();
    while let Ok(event) = events.recv().await {
        timeline.apply(event);
    }
    assert_eq!((timeline.first_frame, timeline.frames.len()), (0, FRAMES));
    let cues: Vec<_> = timeline.cues.iter().map(|cue| (cue.flush.frames.clone(), cue.text.as_deref())).collect();
    assert_eq!(cues, [(0..45, Some("text")), (68..150, Some("text"))]);
    assert!(!timeline.latest.recording);
    assert_eq!(timeline.latest.samples, FRAMES * FRAME_SAMPLES);
    assert_eq!((timeline.latest.state.flushed, timeline.latest.state.frontier), (FRAMES, FRAMES));
    assert_eq!(timeline.discarded, vec![45..68]);
}
