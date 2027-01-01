use std::collections::HashMap;
use std::process;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2_core_audio::{AudioObjectID, kAudioDevicePropertyDeviceIsRunningSomewhere, kAudioHardwarePropertyDevices};
use tokio::sync::watch;

use crate::core_audio::{self, Listener};

/// How often to look who it is while a device with a microphone is in use. Core Audio says when the
/// first process starts to use one and when the last one stops, but nothing about those in between.
const INTERVAL: Duration = Duration::from_secs(1);

/// The other processes that listen to a microphone, kept up to date until this is dropped. It
/// neither listens itself nor needs a permission.
pub struct MicrophoneUse {
    processes: watch::Receiver<Vec<i32>>,
    news: Sender<News>,
}

enum News {
    Changed,
    /// Nobody wants to know any more.
    Over,
}

impl MicrophoneUse {
    pub fn watch() -> Self {
        let (sender, processes) = watch::channel(Vec::new());
        let (news, incoming) = mpsc::channel();
        let watcher = Watcher::new(news.clone());
        // Core Audio can take a while to answer, so it gets a thread of its own.
        let started =
            thread::Builder::new().name("microphone-use".into()).spawn(move || watcher.run(&incoming, &sender));
        if let Err(error) = started {
            tracing::error!("nobody will notice who uses the microphone: {error}");
        }
        Self { processes, news }
    }

    /// The ids of the processes, in order. Await [`watch::Receiver::changed`] for news.
    pub fn processes(&self) -> watch::Receiver<Vec<i32>> {
        self.processes.clone()
    }
}

impl Drop for MicrophoneUse {
    fn drop(&mut self) {
        // It is over already if the thread is gone.
        _ = self.news.send(News::Over);
    }
}

struct Watcher {
    news: Sender<News>,
    queue: DispatchRetained<DispatchQueue>,
    /// On every device with a microphone. They come and go.
    devices: HashMap<AudioObjectID, Listener>,
}

impl Watcher {
    fn new(news: Sender<News>) -> Self {
        Self { news, queue: DispatchQueue::new("app.getsimbi.microphone-use", None), devices: HashMap::new() }
    }

    fn run(mut self, incoming: &Receiver<News>, processes: &watch::Sender<Vec<i32>>) {
        let _all_devices = Listener::new(core_audio::SYSTEM, kAudioHardwarePropertyDevices, &self.queue, self.tell());
        loop {
            self.follow_devices();
            let is_in_use = self.devices.keys().any(|device| core_audio::is_in_use(*device));
            let listening = if is_in_use { listening() } else { Vec::new() };
            processes.send_if_modified(|known| {
                let changed = *known != listening;
                *known = listening;
                changed
            });
            let news = if is_in_use {
                incoming.recv_timeout(INTERVAL)
            } else {
                incoming.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            // One change is often told several times.
            let mut all = news.into_iter().chain(incoming.try_iter());
            if all.any(|news| matches!(news, News::Over)) {
                return;
            }
        }
    }

    fn follow_devices(&mut self) {
        let connected: Vec<_> =
            core_audio::devices().into_iter().filter(|device| core_audio::has_input(*device)).collect();
        self.devices.retain(|device, _| connected.contains(device));
        for device in connected {
            if !self.devices.contains_key(&device) {
                let selector = kAudioDevicePropertyDeviceIsRunningSomewhere;
                self.devices.insert(device, Listener::new(device, selector, &self.queue, self.tell()));
            }
        }
    }

    fn tell(&self) -> impl Fn() + Send + Sync + 'static {
        let news = self.news.clone();
        move || _ = news.send(News::Changed)
    }
}

/// Every process but this one.
fn listening() -> Vec<i32> {
    let own = process::id() as i32;
    let listening = core_audio::processes().into_iter().filter(|process| core_audio::is_process_listening(*process));
    let mut ids: Vec<_> = listening.filter_map(core_audio::process_id).filter(|id| *id != own).collect();
    ids.sort_unstable();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only asks, which needs no permission and starts nothing.
    #[tokio::test]
    async fn watching_ends_when_nobody_wants_to_know_any_more() {
        let watched = MicrophoneUse::watch();
        let mut processes = watched.processes();
        drop(watched);
        // The thread has the sender, and lets go of it at the end.
        while processes.changed().await.is_ok() {}
    }

    #[test]
    fn every_process_with_sound_has_an_id() {
        assert!(core_audio::processes().into_iter().all(|process| core_audio::process_id(process) != Some(0)));
    }
}
