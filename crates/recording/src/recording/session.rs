//! The task that owns a recording.

use std::path::Path;
use std::sync::Arc;

use simbi_audio::webm::Encoder;
use simbi_audio::{Capture, CaptureEvent, Source, SourceState};
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinHandle, spawn_blocking};

use super::segmenter::Segmenter;
use super::{RecordingError, RecordingPhase, RecordingStatus};
use crate::grid::{SAMPLE_RATE, samples_time};
use crate::transcription::timeline::{StageError, Timeline};

/// How much sound there is between two updates of the status.
const STATUS_SAMPLES: usize = SAMPLE_RATE / 10;

/// Writes the sound to disk as it arrives and leaves the rest to the [`Segmenter`],
/// which works on a thread of its own: however long the models take, the recording is
/// safe.
pub(super) struct Session {
    capture: Capture,
    /// Closed or answered: stop.
    stop: oneshot::Receiver<()>,
    retired: watch::Receiver<bool>,
    encoder: Encoder,
    segmenting: Segmenting,
    /// Whether the note knows about this session, which it does from its first sound on.
    begun: bool,
    /// Position of the session in the note's audio.
    base: u64,
    /// Samples in the file.
    written: usize,
    status: watch::Sender<RecordingStatus>,
    level: f32,
    since_status: usize,
}

impl Session {
    pub fn new(
        capture: Capture,
        stop: oneshot::Receiver<()>,
        encoder: Encoder,
        segmenter: Segmenter,
    ) -> (Self, watch::Receiver<RecordingStatus>) {
        let base = segmenter.timeline.state.total_samples;
        let (sender, status) = watch::channel(RecordingStatus {
            phase: RecordingPhase::Recording,
            elapsed: samples_time(base),
            level: 0.0,
            speaker: None,
            microphone: None,
            system_audio: None,
        });
        let session = Self {
            capture,
            stop,
            retired: segmenter.timeline.retired(),
            encoder,
            segmenting: Segmenting { segmenter: Some(segmenter), running: None, backlog: Vec::new() },
            begun: false,
            base,
            written: 0,
            status: sender,
            level: 0.0,
            since_status: 0,
        };
        (session, status)
    }

    pub async fn run(mut self) {
        let recorded = self.record().await;
        // Nothing more is heard from here on.
        self.capture.stop();
        let elapsed = samples_time(self.base + self.written as u64);
        self.status.send_modify(|status| {
            *status = RecordingStatus {
                phase: RecordingPhase::Stopping,
                elapsed,
                level: 0.0,
                speaker: None,
                ..status.clone()
            }
        });
        let status = self.status.clone();
        let closed = self.close().await;
        let phase = match recorded.and(closed) {
            Ok(()) => RecordingPhase::Ended,
            Err(error) => {
                tracing::error!("a recording failed: {error}");
                RecordingPhase::Failed(error)
            }
        };
        status.send_modify(|status| status.phase = phase);
    }

    /// Records until it is stopped, or until the note can't be written any more.
    async fn record(&mut self) -> Result<(), RecordingError> {
        let mut stopping = false;
        loop {
            tokio::select! {
                event = self.capture.next() => match event {
                    Some(CaptureEvent::Sound(samples)) => {
                        self.write(&samples).map_err(|error| RecordingError::Write(Arc::new(error)))?;
                    }
                    Some(CaptureEvent::Source(source, state)) => self.show_source(source, state),
                    None => return Ok(()),
                },
                segmented = self.segmenting.step() => {
                    let speaker = segmented?;
                    self.status.send_if_modified(|status| {
                        std::mem::replace(&mut status.speaker, speaker) != speaker
                    });
                }
                () = stop_requested(&mut self.stop, &mut self.retired), if !stopping => {
                    // What was heard until now still comes, and then `None`.
                    stopping = true;
                    self.capture.stop();
                    self.status.send_modify(|status| status.phase = RecordingPhase::Stopping);
                }
            }
        }
    }

    fn write(&mut self, samples: &[f32]) -> Result<(), StageError> {
        if samples.is_empty() {
            return Ok(());
        }
        if !self.begun {
            self.segmenting.begin_session()?;
            self.begun = true;
        }
        self.encoder.write(samples)?;
        self.written += samples.len();
        self.segmenting.push(samples);

        self.level = samples.iter().fold(self.level, |level, sample| level.max(sample.abs()));
        self.since_status += samples.len();
        if self.since_status >= STATUS_SAMPLES {
            self.since_status = 0;
            let level = std::mem::take(&mut self.level).min(1.0);
            let elapsed = samples_time(self.base + self.written as u64);
            self.status.send_modify(|status| (status.elapsed, status.level) = (elapsed, level));
        }
        Ok(())
    }

    fn show_source(&self, source: Source, state: SourceState) {
        self.status.send_modify(|status| match source {
            Source::Microphone => status.microphone = Some(state),
            Source::SystemAudio => status.system_audio = Some(state),
        });
    }

    /// Cuts the rest and closes the session. Whatever fails here is made up for by
    /// recovery, as soon as the timeline is given back.
    async fn close(self) -> Result<(), RecordingError> {
        let (mut timeline, segmented) = self.segmenting.finish().await?;
        if !self.begun {
            abandon(self.encoder, &timeline.note.audio_file());
            return Ok(());
        }
        let finished = self.encoder.finish().map_err(StageError::from);
        let ended = timeline.end_session(self.written as u64).map_err(StageError::from);
        let closed = segmented.and(finished.map(|_| ())).and(ended);
        closed.map_err(|error| RecordingError::Close(Arc::new(error)))
    }
}

/// Leaves no trace of a session without sound.
fn abandon(encoder: Encoder, audio_file: &Path) {
    if encoder.created_file() {
        drop(encoder);
        if let Err(error) = std::fs::remove_file(audio_file) {
            tracing::warn!("removing the audio file of an empty session failed: {error}");
        }
    }
}

/// Returns when the recording has to end: someone stopped it, nobody holds it any
/// more, or the note is about to move.
async fn stop_requested(stop: &mut oneshot::Receiver<()>, retired: &mut watch::Receiver<bool>) {
    tokio::select! {
        _ = stop => {}
        _ = retired.wait_for(|retired| *retired) => {}
    }
}

/// The segmenter, here or at work on another thread.
struct Segmenting {
    segmenter: Option<Segmenter>,
    running: Option<JoinHandle<(Segmenter, Result<(), StageError>)>>,
    /// Sound for the next time it is here.
    backlog: Vec<f32>,
}

impl Segmenting {
    fn begin_session(&mut self) -> Result<(), StageError> {
        let segmenter = self.segmenter.as_mut().expect("it has nothing to do before the session begins");
        Ok(segmenter.timeline.begin_session()?)
    }

    fn push(&mut self, samples: &[f32]) {
        self.backlog.extend_from_slice(samples);
        if let Some(mut segmenter) = self.segmenter.take() {
            let samples = std::mem::take(&mut self.backlog);
            self.running = Some(spawn_blocking(move || {
                let result = segmenter.push(&samples);
                (segmenter, result)
            }));
        }
    }

    /// Waits until the segmenter has worked something off, and returns who is talking.
    /// Can be dropped at any time.
    async fn step(&mut self) -> Result<Option<usize>, RecordingError> {
        let Some(running) = &mut self.running else { return std::future::pending().await };
        let result = running.await;
        self.running = None;
        // Its timeline is lost with it, so the note recovers as after a crash.
        let (segmenter, result) = result.map_err(|_| RecordingError::Bug)?;
        let speaker = segmenter.speaker();
        self.segmenter = Some(segmenter);
        result.map_err(|error| RecordingError::Write(Arc::new(error)))?;
        if !self.backlog.is_empty() {
            self.push(&[]);
        }
        Ok(speaker)
    }

    /// Works everything off and ends.
    async fn finish(mut self) -> Result<(Timeline, Result<(), StageError>), RecordingError> {
        if let Some(running) = self.running.take() {
            let (segmenter, _) = running.await.map_err(|_| RecordingError::Bug)?;
            self.segmenter = Some(segmenter);
        }
        let mut segmenter = self.segmenter.ok_or(RecordingError::Bug)?;
        let finish = move || {
            // What this can't save is tried once more at the end.
            _ = segmenter.push(&self.backlog);
            segmenter.finish()
        };
        spawn_blocking(finish).await.map_err(|_| RecordingError::Bug)
    }
}
