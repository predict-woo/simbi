use std::sync::Arc;
use std::time::Duration;

use tokio::task::{JoinError, JoinHandle, spawn_blocking};
use tokio::time::{Instant, timeout};

use super::{Devices, Input, InputStatus, Microphone, Mute, OpenError, Source, SourceState};
use crate::resampler::Resampler;

/// Time for the devices to settle before the next one is opened.
const REOPEN_AFTER: Duration = Duration::from_millis(300);

/// A working microphone delivers all the time, also in a silent room. One that doesn't
/// is replaced after this time. The system's audio may rightly be quiet.
const HANGS_AFTER: Duration = Duration::from_secs(3);

/// How long the end of a recording waits for a device. One that hangs is left to close
/// by itself.
const CLOSES_WITHIN: Duration = Duration::from_secs(1);

/// One source for as long as a recording runs, through any number of devices.
pub(super) struct Feed {
    devices: Arc<dyn Devices>,
    request: Request,
    stretch: Stretch,
    /// As last reported.
    state: SourceState,
}

#[derive(Clone, Debug)]
pub(super) enum Request {
    Microphone(Microphone, Mute),
    SystemAudio,
}

/// What a feed delivered since it was last read.
#[derive(Debug, Default)]
pub(super) struct Reading {
    /// 16 kHz mono.
    pub(super) sound: Vec<f32>,
    /// The source's state, if it changed.
    pub(super) news: Option<SourceState>,
}

enum Stretch {
    Open(OpenDevice),
    /// Between two devices.
    Closed {
        reopen_at: Instant,
    },
    Opening {
        device: JoinHandle<Result<OpenDevice, OpenError>>,
        since: Instant,
    },
    /// There won't be any more sound.
    Finished,
}

impl Feed {
    /// Opens the source for the first time. Failing here is final; later on it is tried
    /// again until it works.
    pub(super) async fn open(devices: Arc<dyn Devices>, request: Request) -> Result<Self, OpenError> {
        let device = request.opened(request.start_opening(&devices).await)?;
        let state = device.state();
        Ok(Self { devices, request, stretch: Stretch::Open(device), state })
    }

    pub(super) fn source(&self) -> Source {
        match self.request {
            Request::Microphone(..) => Source::Microphone,
            Request::SystemAudio => Source::SystemAudio,
        }
    }

    pub(super) fn state(&self) -> &SourceState {
        &self.state
    }

    /// Whether there is a device, which may still deliver nothing.
    pub(super) fn is_open(&self) -> bool {
        matches!(self.stretch, Stretch::Open(_))
    }

    pub(super) fn is_finished(&self) -> bool {
        matches!(self.stretch, Stretch::Finished)
    }

    /// Takes what is there, and moves on to the next device when it is time. Never
    /// waits for a device.
    pub(super) async fn read(&mut self) -> Reading {
        match &mut self.stretch {
            Stretch::Open(_) => self.read_device(),
            Stretch::Closed { reopen_at } => {
                if Instant::now() >= *reopen_at {
                    let device = self.request.start_opening(&self.devices);
                    self.stretch = Stretch::Opening { device, since: Instant::now() };
                }
                Reading::default()
            }
            Stretch::Opening { device, .. } if device.is_finished() => {
                let opened = self.request.opened(device.await);
                Reading { sound: Vec::new(), news: self.go_on_with(opened) }
            }
            Stretch::Opening { since, .. } if since.elapsed() >= HANGS_AFTER => {
                Reading { sound: Vec::new(), news: self.changed_to(SourceState::Interrupted) }
            }
            Stretch::Opening { .. } | Stretch::Finished => Reading::default(),
        }
    }

    /// Closes the device and returns the last of its sound.
    pub(super) async fn finish(mut self) -> Vec<f32> {
        let mut sound = Vec::new();
        // One that is still being opened closes by itself.
        if let Stretch::Open(device) = &mut self.stretch {
            device.read(&mut sound);
            sound.append(&mut device.resampler.finish());
        }
        self.request.hush(&mut sound);
        if let Stretch::Open(device) = self.stretch {
            let source = &self.request;
            if timeout(CLOSES_WITHIN, device.close()).await.is_err() {
                tracing::warn!(?source, "the device takes long to close");
            }
        }
        sound
    }

    fn read_device(&mut self) -> Reading {
        let Stretch::Open(device) = &mut self.stretch else { return Reading::default() };
        let mut reading = Reading::default();
        let (status, delivered) = device.read(&mut reading.sound);
        let working = device.state();
        let stalled = !delivered && self.request.is_stalled(device.last_sound);
        let next = match status {
            InputStatus::Finished => Some(Stretch::Finished),
            InputStatus::Open if !stalled => None,
            InputStatus::Open | InputStatus::Ended => Some(Stretch::reopening_soon()),
        };
        if let Some(next) = next {
            reading.sound.append(&mut device.resampler.finish());
            if let Stretch::Open(device) = std::mem::replace(&mut self.stretch, next) {
                // Not waited for: a device that hangs may take its time.
                device.close();
            }
        }
        if delivered {
            reading.news = self.changed_to(working);
        } else if stalled {
            tracing::warn!(source = ?self.source(), "no sound for a while; replacing the device");
            reading.news = self.changed_to(SourceState::Interrupted);
        }
        self.request.hush(&mut reading.sound);
        reading
    }

    fn go_on_with(&mut self, opened: Result<OpenDevice, OpenError>) -> Option<SourceState> {
        match opened {
            Ok(device) => {
                tracing::info!(source = ?self.source(), "recording goes on with a new device");
                let working = device.state();
                self.stretch = Stretch::Open(device);
                // A microphone first has to prove that it delivers.
                if self.request.may_be_quiet() { self.changed_to(working) } else { None }
            }
            Err(error) => {
                self.stretch = Stretch::reopening_soon();
                let news = self.changed_to(SourceState::Interrupted);
                if news.is_some() {
                    tracing::warn!(source = ?self.source(), ?error, "the device can't be reopened yet");
                }
                news
            }
        }
    }

    fn changed_to(&mut self, state: SourceState) -> Option<SourceState> {
        if self.state == state {
            return None;
        }
        self.state = state.clone();
        Some(state)
    }
}

impl Stretch {
    fn reopening_soon() -> Self {
        Self::Closed { reopen_at: Instant::now() + REOPEN_AFTER }
    }
}

impl Request {
    /// On a thread of its own: Core Audio can take seconds.
    fn start_opening(&self, devices: &Arc<dyn Devices>) -> JoinHandle<Result<OpenDevice, OpenError>> {
        let (request, devices) = (self.clone(), devices.clone());
        spawn_blocking(move || request.open_device(&*devices))
    }

    fn open_device(&self, devices: &dyn Devices) -> Result<OpenDevice, OpenError> {
        let (input, stands_in) = match self {
            Self::Microphone(microphone, _) => {
                let open = devices.open_microphone(microphone)?;
                (open.input, open.stands_in)
            }
            Self::SystemAudio => (devices.open_system_audio()?, false),
        };
        let format = input.format();
        if format.sample_rate == 0 || format.channels == 0 {
            return Err(self.failed(format!("a device without a format: {format:?}")));
        }
        Ok(OpenDevice {
            input,
            stands_in,
            channels: format.channels.into(),
            resampler: Resampler::new(format.sample_rate),
            unread: Vec::new(),
            last_sound: Instant::now(),
        })
    }

    fn opened(&self, opened: Result<Result<OpenDevice, OpenError>, JoinError>) -> Result<OpenDevice, OpenError> {
        opened.unwrap_or_else(|error| Err(self.failed(error.to_string())))
    }

    fn failed(&self, reason: String) -> OpenError {
        match self {
            Self::Microphone(..) => OpenError::MicrophoneFailed(reason),
            Self::SystemAudio => OpenError::SystemAudioFailed(reason),
        }
    }

    fn may_be_quiet(&self) -> bool {
        matches!(self, Self::SystemAudio)
    }

    /// A muted microphone delivers silence rather than nothing, so that the recording keeps time.
    fn hush(&self, sound: &mut [f32]) {
        if matches!(self, Self::Microphone(_, mute) if mute.is_on()) {
            sound.fill(0.0);
        }
    }

    fn is_stalled(&self, last_sound: Instant) -> bool {
        !self.may_be_quiet() && last_sound.elapsed() >= HANGS_AFTER
    }
}

struct OpenDevice {
    input: Box<dyn Input>,
    stands_in: bool,
    channels: usize,
    resampler: Resampler,
    /// Interleaved samples that don't make up a whole frame yet.
    unread: Vec<f32>,
    last_sound: Instant,
}

impl OpenDevice {
    /// The source's state while this device works.
    fn state(&self) -> SourceState {
        if self.stands_in { SourceState::StandIn } else { SourceState::Live }
    }

    /// Also returns whether the device delivered anything.
    fn read(&mut self, sound: &mut Vec<f32>) -> (InputStatus, bool) {
        let before = self.unread.len();
        let status = self.input.read(&mut self.unread);
        let delivered = self.unread.len() > before;
        if delivered {
            self.last_sound = Instant::now();
            let whole = self.unread.len() - self.unread.len() % self.channels;
            let mono = downmix(&self.unread[..whole], self.channels);
            self.unread.drain(..whole);
            sound.append(&mut self.resampler.push(mono));
        }
        (status, delivered)
    }

    fn close(self) -> JoinHandle<()> {
        spawn_blocking(move || drop(self.input))
    }
}

/// Adds up the channels, at no less than half their volume. Averaging all of them would
/// make the one microphone on an interface with eight inputs too quiet to understand.
fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels == 1 {
        return interleaved.to_vec();
    }
    interleaved.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() / 2.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_on_any_single_channel_is_heard() {
        assert_eq!(downmix(&[0.5, -0.5], 1), [0.5, -0.5]);
        assert_eq!(downmix(&[0.4, 0.4, -0.2, -0.2], 2), [0.4, -0.2]);
        for channel in 0..8 {
            let mut frame = [0.0; 8];
            frame[channel] = 0.8;
            assert_eq!(downmix(&frame, 8), [0.4]);
        }
    }
}
