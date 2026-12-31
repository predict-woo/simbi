//! Records an audio file into a temporary note, as if it came from the microphone, with
//! the real speech models and a made-up transcriber. Nothing is uploaded or played.
//!
//! `cargo run --release -p simbi-recording --example record -- <audio> [--import] [--models <folder>]`
//!
//! `<audio>` is an audio or video file, the `audio.webm` of a note, or raw 16 kHz mono
//! `.f32` samples. `--import` imports the file instead. The models are those of the
//! app, or those in `<folder>`, and are downloaded if they are missing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{env, fs, io};

use simbi_audio::webm::AudioFile;
use simbi_audio::{Clip, ClipDevices, Microphone, Pace, Sources};
use simbi_codex::TranscriptionError;
use simbi_core::NoteFolder;
use simbi_recording::import::Import;
use simbi_recording::inspector::InspectorTimeline;
use simbi_recording::models::{ModelStore, SpeechModels};
use simbi_recording::recording::Recording;
use simbi_recording::transcription::{Transcriber, Transcription};
use tokio::sync::broadcast::error::RecvError;

type Error = Box<dyn std::error::Error>;

struct Arguments {
    audio: PathBuf,
    import: bool,
    models: ModelStore,
}

/// Says how long a cue is instead of what is said in it.
struct Stopwatch;

impl Transcriber for Stopwatch {
    async fn transcribe(&self, webm: Vec<u8>) -> Result<String, TranscriptionError> {
        let length = || -> Result<u64, Error> {
            let file = tempfile::NamedTempFile::new()?;
            fs::write(file.path(), &webm)?;
            Ok(AudioFile::open(file.path())?.end())
        };
        let samples = length().map_err(|_| TranscriptionError::UnreadableAnswer)?;
        Ok(format!("{:.2} s in {} bytes", samples as f64 / 16_000.0, webm.len()))
    }
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let Arguments { audio, import, models } = arguments()?;
    let folder = tempfile::tempdir()?;
    let note = NoteFolder::new(folder.path().join("Example"));
    fs::create_dir(note.path())?;
    fs::write(note.note_file(), "")?;

    let models = SpeechModels::new(models);
    models.warm_up();
    let mut status = models.status();
    tokio::spawn(async move {
        while status.changed().await.is_ok() {
            eprintln!("models: {:?}", *status.borrow());
        }
    });

    let transcription = Transcription::open(note.clone(), Arc::new(Stopwatch));
    if import {
        let import = Import::start(&transcription, &audio, models.check_out(), None);
        let mut stage = import.stage();
        tokio::spawn(async move {
            while stage.changed().await.is_ok() {
                eprintln!("{:?}", *stage.borrow());
            }
        });
        import.finished().await?;
    } else {
        record(&transcription, &audio, &models).await?;
    }
    transcription.complete().await?;
    print!("{}", fs::read_to_string(note.transcript_file())?);
    eprintln!("\n{}", fs::read_to_string(note.state_file())?);
    transcription.retire().await;
    Ok(())
}

async fn record(transcription: &Transcription, audio: &Path, models: &SpeechModels) -> Result<(), Error> {
    let sources = Sources { microphone: Some(Microphone::SystemDefault), system_audio: false };
    let devices = ClipDevices { microphone: Some(load(audio).await?), system_audio: None, pace: Pace::FullSpeed };
    let mut recording = Recording::start(transcription, sources, Arc::new(devices), models.check_out(), None).await?;
    let mut events = recording.inspect();
    let inspector = tokio::spawn(async move {
        let mut timeline = InspectorTimeline::default();
        let mut printed = 0;
        loop {
            match events.recv().await {
                Ok(event) => timeline.apply(event),
                Err(RecvError::Lagged(missed)) => eprintln!("missed {missed} events"),
                Err(RecvError::Closed) => return,
            }
            for entry in timeline.log.iter().rev().filter(|entry| entry.id >= printed) {
                eprintln!("{:>8.2}  {:<4}  {}", entry.time.as_secs_f64(), entry.rule, entry.message);
            }
            printed = timeline.log.front().map_or(0, |newest| newest.id + 1);
        }
    });
    recording.ended().await?;
    transcription.complete().await?;
    drop(recording);
    Ok(inspector.await?)
}

async fn load(audio: &Path) -> Result<Clip, Error> {
    if audio.extension().is_some_and(|extension| extension == "f32") {
        let bytes = fs::read(audio)?;
        let (samples, _) = bytes.as_chunks();
        return Ok(Clip::new(samples.iter().copied().map(f32::from_le_bytes).collect::<Vec<_>>()));
    }
    Ok(Clip::load(audio).await?)
}

fn arguments() -> Result<Arguments, Error> {
    let usage = "usage: record <audio> [--import] [--models <folder>]";
    let (mut audio, mut import, mut models) = (None, false, None);
    let mut arguments = env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--import") => import = true,
            Some("--models") => models = Some(ModelStore::new(arguments.next().ok_or(usage)?)),
            _ => audio = Some(PathBuf::from(argument)),
        }
    }
    let audio = audio.ok_or(usage)?;
    if !audio.exists() {
        return Err(io::Error::from(io::ErrorKind::NotFound).into());
    }
    Ok(Arguments { audio, import, models: models.unwrap_or_else(ModelStore::standard) })
}
