//! Recording the microphone and the system's audio into one stream.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::{mpsc, oneshot};

mod callback;
mod clip;
mod feed;
mod mac;
mod mixer;
mod recorder;
#[cfg(test)]
mod tests;

pub use clip::{Clip, ClipDevices, Pace};
pub use mac::MacDevices;
pub(crate) use mac::is_system_audio_device;
use recorder::Recorder;

/// What a recording listens to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    /// `None` leaves the microphone off.
    pub microphone: Option<Microphone>,
    pub system_audio: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Microphone {
    /// Whatever macOS uses, also when that changes.
    #[default]
    SystemDefault,
    /// The device with this id (see [`crate::InputDevice`]), and the system's default
    /// while it isn't connected.
    Preferred(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Microphone,
    SystemAudio,
}

/// How a source is doing, for a banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceState {
    /// Recording, as asked.
    Live,
    /// The preferred microphone isn't connected: the system's default stands in.
    StandIn,
    /// It stopped delivering sound and is being reopened.
    Interrupted,
    /// It couldn't be opened when the recording started, which goes on without it.
    Unavailable(OpenError),
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureEvent {
    /// The next stretch of the recording, mixed: 16 kHz mono.
    Sound(Vec<f32>),
    /// A source is in a new state. Sent once for every source at the start.
    Source(Source, SourceState),
}

/// Why a source can't be opened. The text is for the user.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    #[error("The microphone isn't available. Choose another one next to the Record button.")]
    NoMicrophone,
    #[error("The microphone can't be recorded. Reconnect it, or choose another one next to the Record button.")]
    MicrophoneFailed(String),
    /// macOS refuses the system's audio without saying why; a denied permission is the
    /// usual reason.
    #[error("System audio permission denied.")]
    SystemAudioDenied,
    #[error("System audio unavailable.")]
    SystemAudioFailed(String),
}

/// A recording can't start. The text is for the user.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("Choose a microphone or system audio to record.")]
    NoSources,
    #[error(transparent)]
    Open(#[from] OpenError),
}

/// Format of the sound a device delivers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Where capture gets its sound from: the Mac's devices, or a stand-in for them.
/// Opening may block and may happen again at any time while a recording runs.
pub trait Devices: Send + Sync + 'static {
    fn open_microphone(&self, microphone: &Microphone) -> Result<OpenMicrophone, OpenError>;
    fn open_system_audio(&self) -> Result<Box<dyn Input>, OpenError>;
}

pub struct OpenMicrophone {
    pub input: Box<dyn Input>,
    /// The system's default instead of the preferred device.
    pub stands_in: bool,
}

/// One open device, up to the moment it changes or goes away: a device's format is
/// fixed when it is opened, so going on takes a new input.
pub trait Input: Send {
    fn format(&self) -> Format;

    /// Appends what arrived since the last call to `sound`, channels interleaved.
    /// Called about every 20 ms; must not block.
    fn read(&mut self, sound: &mut Vec<f32>) -> InputStatus;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputStatus {
    Open,
    /// The device changed or is gone. Whatever is there now is opened next.
    Ended,
    /// There will never be more, from this source or a new one: a clip played out.
    /// The recording ends once this is true of all its sources.
    Finished,
}

/// Turns the microphone of a recording into silence and back. Clones are the same switch.
#[derive(Clone, Debug, Default)]
pub struct Mute(Arc<AtomicBool>);

impl Mute {
    pub fn set(&self, is_muted: bool) {
        self.0.store(is_muted, Ordering::Relaxed);
    }

    pub fn is_on(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// A running recording. It never waits for whoever reads it: what isn't read yet is
/// kept in memory. Dropping it closes the devices.
pub struct Capture {
    events: mpsc::UnboundedReceiver<CaptureEvent>,
    stop: Option<oneshot::Sender<()>>,
    mute: Mute,
}

impl Capture {
    /// Opens the sources. Without the microphone nothing starts if it was asked for;
    /// without the system's audio the microphone is recorded alone, which
    /// [`SourceState::Unavailable`] reports.
    pub async fn start(sources: Sources, devices: Arc<dyn Devices>) -> Result<Self, CaptureError> {
        let (sender, events) = mpsc::unbounded_channel();
        let (stop, stopped) = oneshot::channel();
        let mute = Mute::default();
        let recorder = Recorder::open(sources, devices, sender, mute.clone()).await?;
        tokio::spawn(recorder.run(stopped));
        Ok(Self { events, stop: Some(stop), mute })
    }

    /// The switch for the microphone, which is off at first.
    pub fn mute(&self) -> Mute {
        self.mute.clone()
    }

    /// The next event, in order; `None` once the recording has ended.
    pub async fn next(&mut self) -> Option<CaptureEvent> {
        self.events.recv().await
    }

    /// Ends the recording. [`Capture::next`] still returns everything captured until
    /// now, and then `None`, when the devices are closed.
    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            _ = stop.send(());
        }
    }
}
