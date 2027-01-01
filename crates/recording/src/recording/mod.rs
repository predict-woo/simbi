//! A live recording: from the microphone to `audio.webm` and to cues that wait for
//! their text.

mod segmenter;
mod session;

use std::sync::Arc;
use std::time::Duration;

use simbi_audio::webm::{self, Encoder};
use simbi_audio::{Capture, CaptureError, Devices, Mute, SourceState, Sources};
use simbi_codex::TranscriptFixer;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::inspector::InspectorEvent;
use crate::models::SpeechModelError;
use crate::speech::Detectors;
use crate::transcription::timeline::StageError;
use crate::transcription::{Busy, CueEvent, Transcription};
use segmenter::Segmenter;
use session::Session;

type Inspector = broadcast::Sender<InspectorEvent>;

/// Inspectors that are further behind miss events.
const INSPECTOR_BUFFER: usize = 256;

/// A running recording of one session. Dropping it stops the recording too, without
/// waiting for the end.
#[derive(Debug)]
pub struct Recording {
    stop: Option<oneshot::Sender<()>>,
    status: watch::Receiver<RecordingStatus>,
    mute: Mute,
    inspector: Inspector,
}

/// What there is to show about a recording.
#[derive(Clone, Debug)]
pub struct RecordingStatus {
    pub phase: RecordingPhase,
    /// Where on the note's timeline the recording is.
    pub elapsed: Duration,
    /// The loudest sample of the last tenth of a second, from 0 to 1.
    pub level: f32,
    /// Who seems to be talking right now.
    pub speaker: Option<usize>,
    /// How the microphone is doing; `None` if it is off.
    pub microphone: Option<SourceState>,
    pub system_audio: Option<SourceState>,
}

#[derive(Clone, Debug, Default)]
pub enum RecordingPhase {
    #[default]
    Recording,
    /// The last sound is on its way.
    Stopping,
    /// The session is closed. Its last cues may still be uploading, which
    /// [`Transcription`] knows about.
    Ended,
    /// The recording ended too, but not as it should. What was recorded is kept.
    Failed(RecordingError),
}

/// Why a recording can't start. The text is for the user.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Busy(#[from] Busy),
    #[error(transparent)]
    Models(#[from] SpeechModelError),
    #[error(transparent)]
    Audio(#[from] webm::Error),
    #[error(transparent)]
    Capture(#[from] CaptureError),
}

/// What went wrong with a recording. The text is for the user.
#[derive(Clone, Debug, thiserror::Error)]
pub enum RecordingError {
    #[error("Recording stopped. {0}")]
    Write(Arc<StageError>),
    #[error("The end of the recording may be missing. {0}")]
    Close(Arc<StageError>),
    #[error("Recording stopped because of an error in Simbi.")]
    Bug,
}

impl Recording {
    /// Records a new session at the end of a note.
    ///
    /// The app has to have asked for the microphone before (see
    /// [`simbi_audio::request_microphone`]). `models` is usually
    /// [`SpeechModels::check_out`](crate::models::SpeechModels::check_out), and starting
    /// waits for them. `fixer` corrects the transcript as it grows.
    ///
    /// The note shows no trace of the session until the first sound arrives. Dropping
    /// this future calls everything off.
    pub async fn start(
        transcription: &Transcription,
        sources: Sources,
        devices: Arc<dyn Devices>,
        models: impl Future<Output = Result<Detectors, SpeechModelError>>,
        fixer: Option<TranscriptFixer>,
    ) -> Result<Self, StartError> {
        let timeline = transcription.claim_for_recording().await?;
        let detectors = models.await?;
        let capture = Capture::start(sources, devices).await?;
        // From here on nothing waits, so that dropping this future can't leave an empty
        // file behind.
        let encoder = Encoder::resume(&timeline.note.audio_file(), timeline.state.total_samples)?;
        if let Some(fixer) = fixer {
            transcription.fix_with(fixer, None);
        }
        let (inspector, _) = broadcast::channel(INSPECTOR_BUFFER);
        tokio::spawn(inspect_cues(transcription.follow(), inspector.clone()));
        let (stop, stopped) = oneshot::channel();
        let mute = capture.mute();
        let segmenter = Segmenter::new(timeline, detectors, inspector.clone());
        let (session, status) = Session::new(capture, stopped, encoder, segmenter);
        tokio::spawn(session.run());
        Ok(Self { stop: Some(stop), status, mute, inspector })
    }

    pub fn status(&self) -> watch::Receiver<RecordingStatus> {
        self.status.clone()
    }

    /// The switch for the microphone. The recording goes on while it is muted.
    pub fn mute(&self) -> &Mute {
        &self.mute
    }

    /// Stops the recording and returns when the session is closed.
    /// [`Transcription::complete`] tells when its last cues are written.
    pub async fn stop(mut self) -> Result<(), RecordingError> {
        // It may have ended by itself.
        _ = self.stop.take().map(|stop| stop.send(()));
        self.ended().await
    }

    /// Returns when the recording is over, whoever ended it.
    pub async fn ended(&mut self) -> Result<(), RecordingError> {
        let over = |status: &RecordingStatus| matches!(status.phase, RecordingPhase::Ended | RecordingPhase::Failed(_));
        match self.status.wait_for(over).await.map(|status| status.phase.clone()) {
            Ok(RecordingPhase::Failed(error)) => Err(error),
            Ok(_) => Ok(()),
            Err(_) => Err(RecordingError::Bug),
        }
    }

    /// Everything the recording does from now on, for an inspector. Goes on after the
    /// recording, until its last cue has a text.
    pub fn inspect(&self) -> broadcast::Receiver<InspectorEvent> {
        self.inspector.subscribe()
    }
}

/// Passes on the texts of cues, which arrive long after the recording has let them go.
async fn inspect_cues(mut cues: mpsc::UnboundedReceiver<CueEvent>, inspector: Inspector) {
    while let Some(event) = cues.recv().await {
        if let CueEvent::Transcribed { cue, text } = event {
            // Often nobody is looking.
            _ = inspector.send(InspectorEvent::CueTranscribed { cue, text });
        }
    }
}

#[cfg(test)]
mod tests;
