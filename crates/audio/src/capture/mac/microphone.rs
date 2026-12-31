use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, DeviceId, ErrorKind, HostId, StreamConfig};
use dispatch2::DispatchQueue;
use objc2_core_audio::{kAudioHardwarePropertyDefaultInputDevice, kAudioHardwarePropertyDevices};

use crate::capture::callback::{CallbackReader, EndSignal, buffer};
use crate::capture::{Format, Input, InputStatus, Microphone, OpenError, OpenMicrophone};
use crate::core_audio::{self, Listener};

/// An open microphone. Ends when it is gone or changes its format, and also when
/// another one should be used: the preferred one is back, or the user picked a
/// different default in System Settings.
struct OpenDevice {
    // In the order in which they have to go.
    _stream: cpal::Stream,
    _listeners: [Listener; 2],
    sound: CallbackReader,
}

impl Input for OpenDevice {
    fn format(&self) -> Format {
        self.sound.format()
    }

    fn read(&mut self, sound: &mut Vec<f32>) -> InputStatus {
        self.sound.read(sound)
    }
}

pub(super) fn open(microphone: &Microphone) -> Result<OpenMicrophone, OpenError> {
    let choice = Choice::make(microphone).ok_or(OpenError::NoMicrophone)?;
    let (stream, sound, end) = open_stream(&choice.uid)?;
    let input = OpenDevice { _stream: stream, _listeners: end_when_outdated(microphone, &choice, &end), sound };
    Ok(OpenMicrophone { input: Box::new(input), stands_in: choice.stands_in })
}

/// The device that is the right one now.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    uid: String,
    stands_in: bool,
}

impl Choice {
    fn make(microphone: &Microphone) -> Option<Self> {
        let default = || core_audio::uid(core_audio::default_device(kAudioHardwarePropertyDefaultInputDevice)?);
        let connected = |uid: &str| {
            let mut devices = core_audio::devices().into_iter();
            devices.any(|device| core_audio::uid(device).as_deref() == Some(uid) && core_audio::has_input(device))
        };
        Self::between(microphone, connected, default)
    }

    fn between(
        microphone: &Microphone,
        is_connected: impl Fn(&str) -> bool,
        default: impl Fn() -> Option<String>,
    ) -> Option<Self> {
        match microphone {
            Microphone::Preferred(uid) if is_connected(uid) => Some(Self { uid: uid.clone(), stands_in: false }),
            Microphone::Preferred(_) => Some(Self { uid: default()?, stands_in: true }),
            Microphone::SystemDefault => Some(Self { uid: default()?, stands_in: false }),
        }
    }
}

fn open_stream(uid: &str) -> Result<(cpal::Stream, CallbackReader, EndSignal), OpenError> {
    let failed = |error: cpal::Error| OpenError::MicrophoneFailed(error.to_string());
    let device = cpal::default_host().device_by_id(&DeviceId::new(HostId::CoreAudio, uid));
    let device = device.ok_or(OpenError::NoMicrophone)?;
    // Its own format, because asking for another one would change it for every app.
    let own = device.default_input_config().map_err(failed)?;
    let format = Format { sample_rate: own.sample_rate(), channels: own.channels() };
    let config =
        StreamConfig { channels: format.channels, sample_rate: format.sample_rate, buffer_size: BufferSize::Default };
    let (mut writer, reader) = buffer(format);
    let (end, ended) = (writer.end_signal(), writer.end_signal());
    let stream = device
        .build_input_stream(
            config,
            move |sound: &[f32], _: &_| writer.write(sound),
            // Can run on the real-time thread, so it doesn't log.
            move |error: cpal::Error| {
                if means_the_end(error.kind()) {
                    ended.send();
                }
            },
            None,
        )
        .map_err(failed)?;
    stream.play().map_err(failed)?;
    Ok((stream, reader, end))
}

/// After other errors the stream goes on, perhaps with a gap.
fn means_the_end(error: ErrorKind) -> bool {
    matches!(error, ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated | ErrorKind::HostUnavailable)
}

fn end_when_outdated(microphone: &Microphone, choice: &Choice, end: &EndSignal) -> [Listener; 2] {
    let check = {
        let (microphone, choice, end) = (microphone.clone(), choice.clone(), end.clone());
        move || {
            // Without any device there is nothing better, and the stream ends by itself.
            if Choice::make(&microphone).is_some_and(|now| now != choice) {
                end.send();
            }
        }
    };
    let queue = DispatchQueue::new("app.getsimbi.microphone", None);
    let listeners = [kAudioHardwarePropertyDevices, kAudioHardwarePropertyDefaultInputDevice]
        .map(|property| Listener::new(core_audio::SYSTEM, property, &queue, check.clone()));
    // For a change between the choice and now.
    check();
    listeners
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choose(microphone: Microphone, connected: &[&str], default: Option<&str>) -> Option<(String, bool)> {
        let choice = Choice::between(&microphone, |uid| connected.contains(&uid), || default.map(str::to_owned));
        choice.map(|choice| (choice.uid, choice.stands_in))
    }

    #[test]
    fn a_preferred_microphone_is_used_while_connected_and_the_default_stands_in_otherwise() {
        let preferred = || Microphone::Preferred("usb".into());
        assert_eq!(choose(preferred(), &["mac", "usb"], Some("mac")), Some(("usb".into(), false)));
        assert_eq!(choose(preferred(), &["mac"], Some("mac")), Some(("mac".into(), true)));
        assert_eq!(choose(Microphone::SystemDefault, &["mac", "usb"], Some("mac")), Some(("mac".into(), false)));
    }

    #[test]
    fn without_any_microphone_there_is_no_choice() {
        assert_eq!(choose(Microphone::SystemDefault, &[], None), None);
        assert_eq!(choose(Microphone::Preferred("usb".into()), &[], None), None);
    }

    #[test]
    fn a_glitch_does_not_end_a_microphone_but_its_disappearance_does() {
        assert!(!means_the_end(ErrorKind::Xrun));
        assert!(means_the_end(ErrorKind::DeviceNotAvailable));
        assert!(means_the_end(ErrorKind::StreamInvalidated));
    }
}
