//! What this crate's tests share. Everything lives in temporary folders.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use simbi_audio::webm::Encoder;
use simbi_codex::TranscriptionError;
use simbi_core::{NoteFolder, Transcript, WallClock};
use tempfile::TempDir;

use crate::transcription::Transcriber;
use crate::transcription::segment::{Segment, Segments};

/// An empty note called "Standup".
pub(crate) fn temporary_note() -> (TempDir, NoteFolder) {
    let folder = tempfile::tempdir().unwrap();
    let note = NoteFolder::new(folder.path().join("Standup"));
    fs::create_dir(note.path()).unwrap();
    fs::write(note.note_file(), "").unwrap();
    (folder, note)
}

/// Cue `cue`, one of many that last 10 seconds each.
pub(crate) fn segment(cue: u32) -> Segment {
    let end = Duration::from_secs(10) * cue;
    Segment { cue, start: end - Duration::from_secs(10), end, speaker: 0, continuation: false }
}

/// The transcript as short lines: `1 Speaker 1: hello`, `start 1`, `end 1`, `gap`.
/// Fails if it isn't valid.
pub(crate) fn transcript(note: &NoteFolder) -> Vec<String> {
    use simbi_core::transcript::Entry;

    if !note.transcript_file().exists() {
        return Vec::new();
    }
    let line = |entry: Entry| match entry {
        Entry::Cue(cue) => format!("{} {}: {}", cue.index, cue.speaker, cue.text),
        Entry::Gap { .. } => "gap".into(),
        Entry::SessionStart(mark) => format!("start {}", mark.session),
        Entry::SessionEnd(mark) => format!("end {}", mark.session),
    };
    Transcript::load(&note.transcript_file()).unwrap().entries.into_iter().map(line).collect()
}

/// Leaves a segment in the pending folder, whose audio is just the text `cue <n>`.
pub(crate) fn leave_pending(note: &NoteFolder, segment: &Segment) {
    let pending = Segments::pending(note);
    note.create_dir(pending.folder()).unwrap();
    fs::write(pending.audio(segment.cue), format!("cue {}", segment.cue)).unwrap();
    pending.describe(segment).unwrap();
}

/// Copies a note as it is right now: what is left if the app dies here.
pub(crate) fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for file in fs::read_dir(from).unwrap().flatten() {
        let (source, target) = (file.path(), to.join(file.file_name()));
        if source.is_dir() {
            copy(&source, &target);
        } else {
            fs::copy(source, target).unwrap();
        }
    }
}

/// The names of the files in a folder, sorted. Empty if there is no folder.
pub(crate) fn files_in(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<_> = files.map(|file| file.file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// Adds sound to the end of a note's audio, as a session that starts at `position`.
pub(crate) fn add_audio(note: &NoteFolder, position: u64, samples: usize) {
    let mut encoder = Encoder::resume(&note.audio_file(), position).unwrap();
    encoder.write(&vec![0.1; samples]).unwrap();
    encoder.finish().unwrap();
}

/// A quiet tone that slowly rises, so that no two parts of it are the same.
pub(crate) fn sound(samples: usize) -> Vec<f32> {
    let phase = |sample: f64| (0.03 + sample * 1e-8) * sample;
    (0..samples).map(|sample| 0.25 * phase(sample as f64).sin() as f32).collect()
}

pub(crate) fn moment(seconds: u64) -> WallClock {
    let start: WallClock = "2026-07-15T13:40:00+09:00".parse().unwrap();
    (start.timestamp() + Duration::from_secs(seconds)).into()
}

type Answer = Result<String, TranscriptionError>;

/// Answers as a test says, a second after each request.
///
/// It knows the cue from audio left by [`leave_pending`]. Real audio, such as
/// [`sound`], is numbered in the order in which it first arrives.
pub(crate) struct FakeTranscriber {
    /// Gets the cue and how many times it was asked for before.
    answer: Box<dyn Fn(u32, u32) -> Answer + Send + Sync>,
    log: Mutex<Log>,
}

#[derive(Default)]
struct Log {
    attempts: HashMap<u32, u32>,
    running: usize,
    most_at_once: usize,
    real_audio: Vec<Vec<u8>>,
}

impl FakeTranscriber {
    pub fn new(answer: impl Fn(u32, u32) -> Answer + Send + Sync + 'static) -> Self {
        Self { answer: Box::new(answer), log: Mutex::default() }
    }

    /// Every cue says `text <cue>`.
    pub fn working() -> Self {
        Self::new(|cue, _| Ok(format!("text {cue}")))
    }

    /// Every cue says the same. For real audio: cues that are uploaded at once arrive in
    /// any order.
    pub fn saying(text: &'static str) -> Self {
        Self::new(move |_, _| Ok(text.into()))
    }

    pub fn attempts(&self, cue: u32) -> u32 {
        self.log.lock().unwrap().attempts.get(&cue).copied().unwrap_or_default()
    }

    pub fn most_at_once(&self) -> usize {
        self.log.lock().unwrap().most_at_once
    }
}

impl Transcriber for FakeTranscriber {
    async fn transcribe(&self, webm: Vec<u8>) -> Answer {
        let (cue, before) = {
            let mut log = self.log.lock().unwrap();
            let named = std::str::from_utf8(&webm).ok().and_then(|text| text.strip_prefix("cue ")?.parse().ok());
            let cue = named.unwrap_or_else(|| {
                let known = log.real_audio.iter().position(|audio| *audio == webm);
                let place = known.unwrap_or_else(|| {
                    log.real_audio.push(webm);
                    log.real_audio.len() - 1
                });
                place as u32 + 1
            });
            log.running += 1;
            log.most_at_once = log.most_at_once.max(log.running);
            let attempts = log.attempts.entry(cue).or_default();
            *attempts += 1;
            (cue, *attempts - 1)
        };
        tokio::time::sleep(Duration::from_secs(1)).await;
        self.log.lock().unwrap().running -= 1;
        (self.answer)(cue, before)
    }
}
