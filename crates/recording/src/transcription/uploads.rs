//! Which cue is uploaded when, and what happens when that fails.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use simbi_codex::TranscriptionError;
use simbi_core::NoteFolder;
use tokio::task::{Id, JoinError, JoinSet};
use tokio::time::{Instant, sleep, sleep_until};

use super::segment::Segments;
use super::{Hold, Transcriber};

/// The pauses between quick attempts at one cue.
const BACKOFF: &[Duration] = &[Duration::from_secs(1), Duration::from_secs(4)];

/// How long everything rests before one cue tries again.
const REST: Duration = Duration::from_secs(30);

/// So many rests a cue may cause with server errors before it is given up on, so that
/// one the server chokes on can't block the ones behind it. Being offline, signed out
/// or rate limited never counts.
const MAX_OUTAGES: u32 = 10;

pub(super) struct Uploads<T> {
    transcriber: Arc<T>,
    pending: Segments,
    failed: Segments,
    waiting: BTreeSet<u32>,
    running: JoinSet<Outcome>,
    uploading: HashMap<Id, Upload>,
    at_once: usize,
    hold: Option<Hold>,
    /// The end of the rest.
    rest: Option<Instant>,
    outages: HashMap<u32, u32>,
    second_chances: VecDeque<u32>,
    /// Cues that failed their second chance too.
    hopeless: HashSet<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Upload {
    cue: u32,
    second_chance: bool,
}

pub(super) enum Event {
    Transcribed {
        cue: u32,
        text: String,
    },
    GivenUp {
        cue: u32,
    },
    /// The text of a cue that had been given up on.
    Recovered {
        cue: u32,
        text: String,
    },
    /// The upload failed. If it is worth it, it is made again.
    Failed,
    /// A rest is over, after which one cue tries again.
    Rested,
}

impl<T: Transcriber> Uploads<T> {
    pub fn new(note: &NoteFolder, transcriber: Arc<T>, at_once: usize) -> Self {
        Self {
            transcriber,
            pending: Segments::pending(note),
            failed: Segments::failed(note),
            waiting: BTreeSet::new(),
            running: JoinSet::new(),
            uploading: HashMap::new(),
            at_once,
            hold: None,
            rest: None,
            outages: HashMap::new(),
            second_chances: VecDeque::new(),
            hopeless: HashSet::new(),
        }
    }

    pub fn set_at_once(&mut self, at_once: usize) {
        self.at_once = at_once;
    }

    /// Queues a pending cue. Lower numbers go first.
    pub fn add(&mut self, cue: u32) {
        self.waiting.insert(cue);
    }

    /// Queues failed cues, for when nothing else is left to do.
    pub fn add_second_chances(&mut self, cues: impl IntoIterator<Item = u32>) {
        for cue in cues {
            let uploading = self.uploading.values().any(|upload| *upload == Upload { cue, second_chance: true });
            if !uploading && !self.hopeless.contains(&cue) && !self.second_chances.contains(&cue) {
                self.second_chances.push_back(cue);
            }
        }
    }

    pub fn hold(&self) -> Option<Hold> {
        self.hold
    }

    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    pub fn uploading(&self) -> usize {
        self.uploading.values().filter(|upload| !upload.second_chance).count()
    }

    pub fn start(&mut self) {
        // While on hold, one cue at a time tries whether it works again.
        let at_once = if self.hold.is_some() { 1 } else { self.at_once };
        while self.rest.is_none()
            && self.uploading.len() < at_once
            && let Some(upload) = self.next()
        {
            let transcriber = self.transcriber.clone();
            let (folder, pauses) =
                if upload.second_chance { (&self.failed, &[][..]) } else { (&self.pending, BACKOFF) };
            let audio = folder.audio(upload.cue);
            let task = self.running.spawn(async move { transcribe(&*transcriber, &audio, pauses).await });
            self.uploading.insert(task.id(), upload);
        }
    }

    fn next(&mut self) -> Option<Upload> {
        if let Some(cue) = self.waiting.pop_first() {
            return Some(Upload { cue, second_chance: false });
        }
        let idle = self.hold.is_none() && self.uploading.is_empty();
        let cue = if idle { self.second_chances.pop_front() } else { None }?;
        Some(Upload { cue, second_chance: true })
    }

    /// Waits while nothing is uploaded, and can be dropped at any time.
    pub async fn next_event(&mut self) -> Event {
        let rest = self.rest;
        let rested = async {
            match rest {
                Some(end) => sleep_until(end).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            Some(result) = self.running.join_next_with_id() => self.finish(result),
            () = rested => {
                self.rest = None;
                Event::Rested
            }
        }
    }

    fn finish(&mut self, result: Result<(Id, Outcome), JoinError>) -> Event {
        let (id, outcome) = result.unwrap_or_else(|error| {
            tracing::error!("uploading a cue failed: {error}");
            (error.id(), Outcome::Refused)
        });
        let Upload { cue, second_chance } = self.uploading.remove(&id).expect("every upload is listed");
        match outcome {
            Outcome::Text(text) if second_chance => return Event::Recovered { cue, text },
            // The others would fail too. They get their chance the next time.
            Outcome::Hold(_) if second_chance => self.second_chances.clear(),
            _ if second_chance => _ = self.hopeless.insert(cue),
            Outcome::Text(text) => {
                self.works_again();
                self.outages.remove(&cue);
                return Event::Transcribed { cue, text };
            }
            Outcome::Hold(reason) => self.put_back(cue, reason),
            Outcome::ServerFailed if self.count_outage(cue) <= MAX_OUTAGES => self.put_back(cue, Hold::ServerBusy),
            Outcome::ServerFailed | Outcome::Refused => {
                tracing::error!("giving up on cue {cue}, its audio is kept");
                if self.waiting.is_empty() && self.uploading.is_empty() {
                    // No upload is left that could end the hold.
                    self.works_again();
                }
                return Event::GivenUp { cue };
            }
        }
        Event::Failed
    }

    fn count_outage(&mut self, cue: u32) -> u32 {
        let outages = self.outages.entry(cue).or_default();
        *outages += 1;
        *outages
    }

    fn put_back(&mut self, cue: u32, reason: Hold) {
        self.waiting.insert(cue);
        self.rest(reason);
    }

    /// An upload worked, which says nothing about the disk.
    fn works_again(&mut self) {
        if self.hold != Some(Hold::CannotSave) {
            self.go_on();
        }
    }

    /// Goes on hold, and starts no more uploads until the rest is over.
    pub fn rest(&mut self, reason: Hold) {
        if self.hold != Some(reason) {
            tracing::warn!("transcription is on hold: {reason:?}");
            self.hold = Some(reason);
        }
        self.rest.get_or_insert_with(|| Instant::now() + REST);
    }

    /// Ends a hold.
    pub fn go_on(&mut self) {
        if self.hold.take().is_some() {
            tracing::info!("transcription goes on");
        }
        self.rest = None;
    }

    pub async fn stop(&mut self) {
        self.running.shutdown().await;
    }
}

/// What came of an upload.
enum Outcome {
    Text(String),
    /// Every other cue would fail in the same way.
    Hold(Hold),
    /// The server failed every time. That is an outage, or this cue is too much for it.
    ServerFailed,
    /// This cue will never have a text.
    Refused,
}

/// Uploads the audio at `path`, once and then again after each of `pauses`, as long as
/// that may help.
async fn transcribe(transcriber: &impl Transcriber, path: &Path, pauses: &[Duration]) -> Outcome {
    let webm = match tokio::fs::read(path).await {
        Ok(webm) => webm,
        Err(error) => {
            tracing::error!("a cue's audio can't be read: {error}");
            return Outcome::Refused;
        }
    };
    let mut pauses = pauses.iter();
    loop {
        let error = match transcriber.transcribe(webm.clone()).await {
            Ok(text) => return Outcome::Text(text),
            Err(error) => error,
        };
        tracing::warn!("transcribing a cue failed: {error}");
        let outcome = match error {
            TranscriptionError::SignedOut | TranscriptionError::SignInRejected { .. } => {
                return Outcome::Hold(Hold::SignedOut);
            }
            TranscriptionError::Unreachable(_) => return Outcome::Hold(Hold::Offline),
            TranscriptionError::RateLimited(_) => return Outcome::Hold(Hold::ServerBusy),
            TranscriptionError::ServerFailed(_) => Outcome::ServerFailed,
            TranscriptionError::TurnedDown(_) | TranscriptionError::UnreadableAnswer => Outcome::Refused,
        };
        match pauses.next() {
            Some(pause) => sleep(*pause).await,
            None => return outcome,
        }
    }
}
