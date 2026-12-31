//! What everything that records or transcribes shares.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Context, Entity, Task};
use simbi_audio::{
    Clip, ClipDevices, Devices, InputDevice, InputDevices, MacDevices, Pace, Playback, PlaybackError,
    request_microphone,
};
use simbi_codex::TranscriptionClient;
use simbi_core::NoteFolder;
use simbi_recording::models::SpeechModels;
use simbi_recording::transcription::Transcription;

use crate::follow::follow;

/// The devices, the speech models and ChatGPT's ears.
#[derive(Clone)]
pub struct Sound {
    pub models: SpeechModels,
    pub microphones: Entity<Microphones>,
    input: Input,
    is_muted: bool,
    open_transcription: Rc<dyn Fn(NoteFolder) -> Transcription>,
}

/// Where recordings get their sound from.
#[derive(Clone)]
pub enum Input {
    /// The Mac's microphones and its own sound.
    Mac,
    /// A file that stands in for the microphone.
    File(PathBuf),
    #[cfg(test)]
    Devices(Arc<dyn Devices>),
}

/// The user, or whoever runs this Mac, doesn't let Simbi listen.
#[derive(Debug, thiserror::Error)]
#[error("Simbi may not use the microphone.")]
pub struct MicrophoneDenied;

impl Sound {
    pub fn new(
        models: SpeechModels,
        microphones: Entity<Microphones>,
        input: Input,
        is_muted: bool,
        transcriber: TranscriptionClient,
    ) -> Self {
        let transcriber = Arc::new(transcriber);
        let open = move |note| Transcription::open(note, transcriber.clone());
        Self { models, microphones, input, is_muted, open_transcription: Rc::new(open) }
    }

    /// The one writer of a note's transcript, which goes on with what an earlier run left.
    pub fn open_transcription(&self, note: NoteFolder) -> Transcription {
        (self.open_transcription)(note)
    }

    /// Reads a note's audio file, which takes a moment for a long recording.
    pub fn open_playback(&self, file: PathBuf) -> impl Future<Output = Result<Playback, PlaybackError>> + Send + use<> {
        let is_muted = self.is_muted;
        async move {
            let mut playback = Playback::open(&file)?;
            if is_muted {
                playback.mute();
            }
            Ok(playback)
        }
    }

    /// Gets ready to record. That may ask the user for permission to use the microphone.
    pub async fn devices(self, uses_microphone: bool) -> anyhow::Result<Arc<dyn Devices>> {
        match self.input {
            Input::Mac if uses_microphone && !request_microphone().await => Err(MicrophoneDenied.into()),
            Input::Mac => Ok(Arc::new(MacDevices)),
            Input::File(path) => {
                let microphone = Some(Clip::load(&path).await?);
                // The Mac itself is silent.
                let system_audio = Some(Clip::new([0.; 1]));
                Ok(Arc::new(ClipDevices { microphone, system_audio, pace: Pace::RealTime }))
            }
            #[cfg(test)]
            Input::Devices(devices) => Ok(devices),
        }
    }
}

/// The microphones that are connected right now.
#[derive(Default)]
pub struct Microphones {
    connected: Vec<InputDevice>,
    _watch: Option<(InputDevices, Task<()>)>,
}

impl Microphones {
    pub fn watch(cx: &mut Context<Self>) -> Self {
        let devices = InputDevices::watch();
        let following = follow(
            devices.devices(),
            |this: &mut Self, connected, cx| {
                this.connected = connected;
                cx.notify();
            },
            cx,
        );
        Self { connected: Vec::new(), _watch: Some((devices, following)) }
    }

    pub fn connected(&self) -> &[InputDevice] {
        &self.connected
    }
}
