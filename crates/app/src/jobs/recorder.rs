//! Recording into the note, from the Record button to the last sound on disk.

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{AsyncApp, Context, EventEmitter, SharedString, Task, WeakEntity};
use simbi_audio::{Devices, Microphone, Sources};
use simbi_codex::{FixerStatus, TranscriptFixer};
use simbi_core::{NoteFolder, Settings};
use simbi_recording::models::ModelStatus;
use simbi_recording::recording::{Recording, RecordingError, RecordingPhase, RecordingStatus};
use simbi_recording::transcription::Transcription;

use super::JobContext;
use crate::follow::follow;
use crate::sound::{MicrophoneDenied, Sound};

pub struct Recorder {
    note: NoteFolder,
    context: JobContext,
    transcription: Transcription,
    state: RecorderState,
    /// What the running recording last said about itself, ten times a second.
    status: Option<RecordingStatus>,
    /// The transcript fixer goes on after the recording, until it has seen the last words.
    fixer: FixerStatus,
    _following_fixer: Option<Task<()>>,
    session: Option<Task<()>>,
}

pub enum RecorderState {
    Idle,
    /// The permission, the speech models and the devices are on their way.
    Preparing {
        models: ModelStatus,
        _following: Task<()>,
    },
    Recording(Recording),
    /// The last sound is on its way to the disk.
    Stopping,
    Failed(RecorderFailure),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecorderFailure {
    /// The user has to change that in System Settings.
    MicrophoneDenied,
    Other(SharedString),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecorderEvent {
    /// It or the fixer is in another state now. What a running recording reports is only worth
    /// a `notify`.
    Changed,
    /// A recording is over. What was said last may still have to be transcribed.
    SessionEnded,
}

impl EventEmitter<RecorderEvent> for Recorder {}

impl Recorder {
    pub fn new(note: NoteFolder, context: JobContext, transcription: Transcription) -> Self {
        Self {
            note,
            context,
            transcription,
            state: RecorderState::Idle,
            status: None,
            fixer: FixerStatus::Off,
            _following_fixer: None,
            session: None,
        }
    }

    pub fn state(&self) -> &RecorderState {
        &self.state
    }

    /// Whether the note is being recorded, or is about to be.
    pub fn is_active(&self) -> bool {
        !matches!(self.state, RecorderState::Idle | RecorderState::Failed(_))
    }

    pub fn status(&self) -> Option<&RecordingStatus> {
        self.status.as_ref()
    }

    /// What the transcript fixer of the last recording is doing. It has a Codex thread unless
    /// this is [`FixerStatus::Off`].
    pub fn fixer_status(&self) -> FixerStatus {
        self.fixer
    }

    /// Whether the transcript fixer may still change something.
    pub fn is_fixing(&self) -> bool {
        matches!(self.fixer, FixerStatus::Waiting | FixerStatus::Working)
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.is_active() {
            return;
        }
        let fixer = self.context.agents.fixer(&self.note);
        self.fixer = FixerStatus::Off;
        self._following_fixer = fixer.as_ref().map(|fixer| follow(fixer.status(), Self::fixer_advanced, cx));
        let start = Start {
            transcription: self.transcription.clone(),
            sources: sources(self.context.settings.read(cx).current()),
            sound: self.context.sound.clone(),
            fixer,
        };
        self.session = Some(cx.spawn(async move |this, cx| {
            let (failure, has_recorded) = match start.run().await {
                Ok(recording) => (follow_to_the_end(&this, recording, cx).await.err().map(failure_of), true),
                Err(error) => (Some(failure_to_start(&error)), false),
            };
            // The recording is safe on disk whether or not anyone still cares.
            _ = this.update(cx, |this, cx| {
                this.set_state(failure.map_or(RecorderState::Idle, RecorderState::Failed), cx);
                if has_recorded {
                    cx.emit(RecorderEvent::SessionEnded);
                }
            });
        }));
        let status = self.context.sound.models.status();
        let models = status.borrow().clone();
        let following = follow(status, Self::models_advanced, cx);
        self.set_state(RecorderState::Preparing { models, _following: following }, cx);
    }

    fn models_advanced(&mut self, status: ModelStatus, cx: &mut Context<Self>) {
        if let RecorderState::Preparing { models, .. } = &mut self.state {
            *models = status;
            cx.notify();
        }
    }

    fn fixer_advanced(&mut self, status: FixerStatus, cx: &mut Context<Self>) {
        self.fixer = status;
        cx.emit(RecorderEvent::Changed);
        cx.notify();
    }

    /// Ends the recording, or the preparations for it.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        match self.state {
            RecorderState::Preparing { .. } => self.set_state(RecorderState::Idle, cx),
            // Letting go of the recording stops it. Its status says when it is over.
            RecorderState::Recording(_) => self.set_state(RecorderState::Stopping, cx),
            RecorderState::Idle | RecorderState::Stopping | RecorderState::Failed(_) => {}
        }
    }

    /// Whether the recording leaves the microphone out for now.
    pub fn is_muted(&self) -> bool {
        matches!(&self.state, RecorderState::Recording(recording) if recording.mute().is_on())
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if let RecorderState::Recording(recording) = &self.state {
            recording.mute().set(!recording.mute().is_on());
            cx.notify();
        }
    }

    fn set_state(&mut self, state: RecorderState, cx: &mut Context<Self>) {
        self.state = state;
        if !self.is_active() {
            (self.session, self.status) = (None, None);
        }
        cx.emit(RecorderEvent::Changed);
        cx.notify();
    }
}

/// Everything a recording needs to start.
struct Start {
    transcription: Transcription,
    sources: Sources,
    sound: Sound,
    fixer: Option<TranscriptFixer>,
}

impl Start {
    async fn run(self) -> anyhow::Result<Recording> {
        let asked = Instant::now();
        let models = self.sound.models.check_out();
        let devices: Arc<dyn Devices> = self.sound.devices(self.sources.microphone.is_some()).await?;
        let recording = Recording::start(&self.transcription, self.sources, devices, models, self.fixer).await?;
        tracing::info!("recording started {} ms after it was asked for", asked.elapsed().as_millis());
        Ok(recording)
    }
}

async fn follow_to_the_end(
    recorder: &WeakEntity<Recorder>,
    recording: Recording,
    cx: &mut AsyncApp,
) -> Result<(), RecordingError> {
    let mut status = recording.status();
    // Nobody is left to tell once the recorder is gone, and that has stopped the recording.
    let Ok(()) = recorder.update(cx, |this, cx| this.set_state(RecorderState::Recording(recording), cx)) else {
        return Ok(());
    };
    loop {
        let now = status.borrow_and_update().clone();
        match &now.phase {
            RecordingPhase::Ended => return Ok(()),
            RecordingPhase::Failed(error) => return Err(error.clone()),
            RecordingPhase::Recording | RecordingPhase::Stopping => {}
        }
        let shown = recorder.update(cx, |this, cx| {
            this.status = Some(now);
            cx.notify();
        });
        let Ok(()) = shown else { return Ok(()) };
        if status.changed().await.is_err() {
            return Err(RecordingError::Bug);
        }
    }
}

fn sources(settings: &Settings) -> Sources {
    let microphone = settings.mic_device_uid.clone().map_or(Microphone::SystemDefault, Microphone::Preferred);
    Sources { microphone: settings.mic_enabled.then_some(microphone), system_audio: settings.system_audio_enabled }
}

fn failure_to_start(error: &anyhow::Error) -> RecorderFailure {
    tracing::error!("a recording can't start: {error:?}");
    if error.is::<MicrophoneDenied>() {
        return RecorderFailure::MicrophoneDenied;
    }
    RecorderFailure::Other(error.to_string().into())
}

fn failure_of(error: RecordingError) -> RecorderFailure {
    tracing::error!("a recording failed: {error:?}");
    RecorderFailure::Other(error.to_string().into())
}
