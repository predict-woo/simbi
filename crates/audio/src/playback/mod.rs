//! Playing a note's audio. AVFoundation can't read WebM, so the file is decoded here
//! and handed to an audio engine a second at a time.

mod engine;
mod timeline;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tokio::sync::watch;

use crate::webm::{self, AudioFile};
use crate::{SAMPLE_RATE, duration_of, whole_samples_in};
use engine::{Engine, Output};
use timeline::Timeline;

/// The text is for the user.
#[derive(Debug, thiserror::Error)]
pub enum PlaybackError {
    #[error(transparent)]
    File(#[from] webm::Error),
    #[error("The audio can't be played.")]
    Engine(String),
}

/// Sound handed to the engine at once.
const BLOCK: usize = SAMPLE_RATE as usize;

/// Blocks handed over ahead of what is heard.
const AHEAD: usize = 4;

/// Plays one version of a note's `audio.webm`.
pub struct Playback {
    file: AudioFile,
    engine: Arc<Engine>,
    progress: Arc<Progress>,
    feeder: Option<Feeder>,
}

/// What is heard, shared with the thread that decodes and the engine's callbacks.
struct Progress {
    playing: watch::Sender<bool>,
    timeline: Mutex<Timeline>,
}

impl Progress {
    fn timeline(&self) -> MutexGuard<'_, Timeline> {
        self.timeline.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Playback {
    /// Blocks: indexing the file takes hundreds of milliseconds for a long recording.
    pub fn open(path: &Path) -> Result<Self, PlaybackError> {
        Self::open_with(path, Output::Device)
    }

    fn open_with(path: &Path, output: Output) -> Result<Self, PlaybackError> {
        let file = AudioFile::open(path)?;
        let progress = Arc::new(Progress { playing: watch::Sender::new(false), timeline: Mutex::default() });
        let engine = Engine::new(output, {
            let progress = progress.clone();
            move || _ = progress.playing.send_replace(false)
        })?;
        Ok(Self { file, engine: Arc::new(engine), progress, feeder: None })
    }

    /// Plays without a sound from here on, for tests on a Mac that someone sits at.
    pub fn mute(&mut self) {
        self.engine.mute();
    }

    pub fn duration(&self) -> Duration {
        duration_of(self.file.end())
    }

    /// Plays from `position`, also when it is playing already.
    pub fn play_from(&mut self, position: Duration) -> Result<(), PlaybackError> {
        // The device stays open, so that one can skip quickly.
        self.clear();
        let position = whole_samples_in(position).min(self.file.end());
        *self.progress.timeline() = Timeline::starting_at(position);
        self.engine.start()?;
        self.progress.playing.send_replace(true);
        match Feeder::start(self.file.clone(), position, self.engine.clone(), self.progress.clone()) {
            Ok(feeder) => self.feeder = Some(feeder),
            Err(error) => {
                self.stop();
                return Err(PlaybackError::Engine(error.to_string()));
            }
        }
        Ok(())
    }

    /// Falls silent. [`Playback::position`] stays where it is.
    pub fn pause(&mut self) {
        // Remembers it.
        self.position();
        self.stop();
    }

    pub fn position(&self) -> Duration {
        let played = self.engine.played();
        let mut timeline = self.progress.timeline();
        if let Some(played) = played
            && *self.progress.playing.borrow()
        {
            timeline.update(played);
        }
        // The engine's clock runs on for a moment after the last sound.
        duration_of(timeline.position().min(self.file.end()))
    }

    /// Whether it plays. Turns `false` by itself at the end of the file, and when the
    /// output device goes away: unplugged headphones must not move a meeting to the
    /// speakers.
    pub fn is_playing(&self) -> watch::Receiver<bool> {
        self.progress.playing.subscribe()
    }

    fn stop(&mut self) {
        self.clear();
        self.engine.stop();
    }

    /// Falls silent, and is ready to play something else.
    fn clear(&mut self) {
        // First, so that it can't hand over anything after the engine has forgotten the rest.
        self.feeder = None;
        self.progress.playing.send_if_modified(|playing| std::mem::replace(playing, false));
        // Also when the engine stopped by itself: it would otherwise keep old blocks.
        self.engine.clear();
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The thread that decodes for one call of [`Playback::play_from`]. Dropping it ends it,
/// which takes a few milliseconds at most.
struct Feeder {
    messages: mpsc::Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

enum Message {
    BlockPlayed,
    Stop,
}

impl Feeder {
    fn start(file: AudioFile, position: u64, engine: Arc<Engine>, progress: Arc<Progress>) -> std::io::Result<Self> {
        let (messages, inbox) = mpsc::channel();
        let feeding = Feeding { engine, progress, played: messages.clone(), inbox, in_flight: 0, handed_over: 0 };
        let thread = thread::Builder::new().name("playback".into()).spawn(move || feeding.run(&file, position))?;
        Ok(Self { messages, thread: Some(thread) })
    }
}

impl Drop for Feeder {
    fn drop(&mut self) {
        // Fails when the thread is done already.
        _ = self.messages.send(Message::Stop);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the playback thread panicked");
        }
    }
}

struct Feeding {
    engine: Arc<Engine>,
    progress: Arc<Progress>,
    /// For the engine's callbacks.
    played: mpsc::Sender<Message>,
    inbox: mpsc::Receiver<Message>,
    /// Blocks handed over and not heard yet.
    in_flight: usize,
    /// Samples handed over altogether.
    handed_over: u64,
}

/// Why not everything was handed over.
enum Interruption {
    /// [`Playback::play_from`] was called again, or it was paused.
    Stopped,
    File(webm::Error),
    Engine(PlaybackError),
}

impl From<webm::Error> for Interruption {
    fn from(error: webm::Error) -> Self {
        Self::File(error)
    }
}

impl Feeding {
    fn run(mut self, file: &AudioFile, position: u64) {
        let is_complete = match self.feed(file, position) {
            Ok(()) => true,
            Err(Interruption::Stopped) => return,
            Err(Interruption::File(error)) => {
                tracing::error!(%error, "playback ends early at audio that can't be read");
                false
            }
            Err(Interruption::Engine(error)) => {
                tracing::error!(?error, "playback can't begin");
                self.progress.playing.send_replace(false);
                return;
            }
        };
        if self.wait_until_in_flight(0).is_ok() && *self.progress.playing.borrow() {
            if is_complete && self.has_heard_everything() {
                self.progress.timeline().finish(file.end());
            }
            self.progress.playing.send_replace(false);
        }
    }

    /// Hands over the file from `position` on, as fast as it is heard.
    fn feed(&mut self, file: &AudioFile, position: u64) -> Result<(), Interruption> {
        let mut decoder = file.decode_from(position)?;
        while let Some(block) = decoder.next_block(BLOCK)? {
            // The file is read from the start of a cluster.
            let early = usize::try_from(position.saturating_sub(block.position)).unwrap_or(usize::MAX);
            let Some(samples) = block.samples.get(early..).filter(|samples| !samples.is_empty()) else { continue };
            self.wait_until_in_flight(AHEAD - 1)?;
            self.progress.timeline().add(self.handed_over, block.position + early as u64);
            let played = self.played.clone();
            self.engine.hand_over(samples, move || _ = played.send(Message::BlockPlayed));
            if self.handed_over == 0 {
                self.engine.play().map_err(Interruption::Engine)?;
            }
            self.in_flight += 1;
            self.handed_over += samples.len() as u64;
        }
        Ok(())
    }

    /// An engine that loses its output device also reports its blocks as heard.
    fn has_heard_everything(&self) -> bool {
        let tolerance = BLOCK as u64 / 2;
        self.handed_over == 0 || self.engine.played().is_some_and(|played| played + tolerance >= self.handed_over)
    }

    /// Waits until at most `blocks` are still to be heard.
    fn wait_until_in_flight(&mut self, blocks: usize) -> Result<(), Interruption> {
        while self.in_flight > blocks {
            match self.inbox.recv() {
                Ok(Message::BlockPlayed) => self.in_flight -= 1,
                Ok(Message::Stop) | Err(_) => return Err(Interruption::Stopped),
            }
        }
        // A stop may be behind blocks that were played.
        for message in self.inbox.try_iter() {
            match message {
                Message::BlockPlayed => self.in_flight = self.in_flight.saturating_sub(1),
                Message::Stop => return Err(Interruption::Stopped),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
