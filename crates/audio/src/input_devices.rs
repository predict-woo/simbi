use std::sync::Arc;

use dispatch2::DispatchQueue;
use objc2_core_audio::kAudioHardwarePropertyDevices;
use tokio::sync::watch;

use crate::capture::is_system_audio_device;
use crate::core_audio::{self, Listener};

/// A microphone to choose. `id` stays the same when the device is unplugged or the Mac
/// restarts, so it is what settings keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    pub id: String,
    pub name: String,
}

/// The connected microphones, kept up to date until this is dropped. Asking Core Audio
/// can take hundreds of milliseconds, so it happens on a thread of its own.
pub struct InputDevices {
    devices: watch::Receiver<Vec<InputDevice>>,
    _listener: Listener,
}

impl InputDevices {
    pub fn watch() -> Self {
        let (sender, devices) = watch::channel(Vec::new());
        let update = Arc::new(move || {
            let connected = connected();
            sender.send_if_modified(|known| {
                let changed = *known != connected;
                *known = connected;
                changed
            });
        });
        let queue = DispatchQueue::new("app.getsimbi.input-devices", None);
        let listener = {
            let update = update.clone();
            Listener::new(core_audio::SYSTEM, kAudioHardwarePropertyDevices, &queue, move || update())
        };
        queue.exec_async(move || update());
        Self { devices, _listener: listener }
    }

    /// The devices known now: empty until the first answer. Await
    /// [`watch::Receiver::changed`] for news.
    pub fn devices(&self) -> watch::Receiver<Vec<InputDevice>> {
        self.devices.clone()
    }
}

fn connected() -> Vec<InputDevice> {
    let devices = core_audio::devices().into_iter().filter(|device| core_audio::has_input(*device));
    devices
        .filter_map(|device| Some(InputDevice { id: core_audio::uid(device)?, name: core_audio::name(device)? }))
        .filter(|device| is_microphone(&device.id))
        .collect()
}

/// Core Audio also lists devices that exist only inside an app: the ones it makes for
/// audio engines, and the one through which Simbi records the system's audio.
fn is_microphone(id: &str) -> bool {
    !id.starts_with("CADefaultDeviceAggregate") && !is_system_audio_device(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_that_are_no_microphones_are_left_out() {
        assert!(is_microphone("BuiltInMicrophoneDevice"));
        assert!(!is_microphone("CADefaultDeviceAggregate-4711-0"));
    }

    /// Only reads the list, which needs no permission.
    #[tokio::test]
    async fn the_connected_devices_are_listed_with_ids_of_their_own() {
        let watched = InputDevices::watch();
        let mut known = watched.devices();
        // A Mac without any microphone has no news.
        if !connected().is_empty() {
            known.wait_for(|devices| !devices.is_empty()).await.unwrap();
        }
        let devices = known.borrow().clone();
        for device in &devices {
            assert_eq!(devices.iter().filter(|other| other.id == device.id).count(), 1);
            assert!(!device.id.is_empty());
        }
    }
}
