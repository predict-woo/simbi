use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::time::{MissedTickBehavior, interval};

use super::feed::{Feed, Reading, Request};
use super::mixer::Mixer;
use super::{CaptureError, CaptureEvent, Devices, Mute, Source, SourceState, Sources};

/// How often the devices' buffers are emptied.
const READ_EVERY: Duration = Duration::from_millis(20);

/// The task behind a [`super::Capture`]: owns the devices and turns what they deliver
/// into events.
pub(super) struct Recorder {
    inputs: Inputs,
    events: mpsc::UnboundedSender<CaptureEvent>,
}

enum Inputs {
    /// Passed on as it is.
    One(Feed),
    Both {
        microphone: Feed,
        system: Feed,
        mixer: Mixer,
    },
}

impl Recorder {
    pub(super) async fn open(
        sources: Sources,
        devices: Arc<dyn Devices>,
        events: mpsc::UnboundedSender<CaptureEvent>,
        mute: Mute,
    ) -> Result<Self, CaptureError> {
        let (inputs, unavailable) = match (sources.microphone, sources.system_audio) {
            (None, false) => return Err(CaptureError::NoSources),
            (None, true) => (Inputs::One(Feed::open(devices, Request::SystemAudio).await?), None),
            (Some(microphone), false) => {
                (Inputs::One(Feed::open(devices, Request::Microphone(microphone, mute)).await?), None)
            }
            (Some(microphone), true) => {
                let microphone = Feed::open(devices.clone(), Request::Microphone(microphone, mute)).await?;
                match Feed::open(devices, Request::SystemAudio).await {
                    Ok(system) => (Inputs::Both { microphone, system, mixer: Mixer::default() }, None),
                    Err(error) => {
                        tracing::warn!(?error, "recording without the system's audio");
                        (Inputs::One(microphone), Some(error))
                    }
                }
            }
        };
        let recorder = Self { inputs, events };
        for feed in recorder.inputs.feeds() {
            recorder.send(CaptureEvent::Source(feed.source(), feed.state().clone()));
        }
        if let Some(error) = unavailable {
            recorder.send(CaptureEvent::Source(Source::SystemAudio, SourceState::Unavailable(error)));
        }
        Ok(recorder)
    }

    /// Runs until `stop` resolves, be it by a message or because the other end is gone,
    /// or until all sources are finished.
    pub(super) async fn run(mut self, mut stop: oneshot::Receiver<()>) {
        let mut ticks = interval(READ_EVERY);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        while !self.inputs.feeds().all(Feed::is_finished) {
            tokio::select! {
                biased;
                _ = &mut stop => break,
                _ = ticks.tick() => self.read().await,
            }
        }
        let rest = self.inputs.finish().await;
        send_sound(&self.events, rest);
    }

    async fn read(&mut self) {
        let sound = match &mut self.inputs {
            Inputs::One(feed) => {
                let reading = feed.read().await;
                pass_on(&self.events, feed, reading)
            }
            Inputs::Both { microphone, system, mixer } => {
                let (from_microphone, from_system) = (microphone.read().await, system.read().await);
                let from_microphone = pass_on(&self.events, microphone, from_microphone);
                let from_system = pass_on(&self.events, system, from_system);
                let mut sound = mixer.mix(&from_microphone, &from_system);
                if !microphone.is_open() {
                    // Nothing to wait for.
                    sound.append(&mut mixer.take_system());
                }
                sound
            }
        };
        send_sound(&self.events, sound);
    }

    fn send(&self, event: CaptureEvent) {
        // Fails when the capture was dropped, which ends this task.
        _ = self.events.send(event);
    }
}

/// Reports the news in a reading and returns its sound.
fn pass_on(events: &mpsc::UnboundedSender<CaptureEvent>, feed: &Feed, reading: Reading) -> Vec<f32> {
    if let Some(state) = reading.news {
        _ = events.send(CaptureEvent::Source(feed.source(), state));
    }
    reading.sound
}

fn send_sound(events: &mpsc::UnboundedSender<CaptureEvent>, sound: Vec<f32>) {
    if !sound.is_empty() {
        _ = events.send(CaptureEvent::Sound(sound));
    }
}

impl Inputs {
    fn feeds(&self) -> impl Iterator<Item = &Feed> {
        let (first, second) = match self {
            Self::One(feed) => (feed, None),
            Self::Both { microphone, system, .. } => (microphone, Some(system)),
        };
        std::iter::once(first).chain(second)
    }

    async fn finish(self) -> Vec<f32> {
        match self {
            Self::One(feed) => feed.finish().await,
            Self::Both { microphone, system, mut mixer } => {
                let (from_microphone, from_system) = tokio::join!(microphone.finish(), system.finish());
                let mut sound = mixer.mix(&from_microphone, &from_system);
                sound.append(&mut mixer.take_system());
                sound
            }
        }
    }
}
