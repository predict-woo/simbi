mod microphone;
mod system_audio;

pub(crate) use system_audio::is_system_audio_device;

use super::{Devices, Input, Microphone, OpenError, OpenMicrophone};

/// The devices of this Mac.
///
/// The app has to have the user's permission for the microphone before it is opened
/// ([`crate::request_microphone`]): macOS would otherwise hand out silence.
#[derive(Clone, Copy, Debug, Default)]
pub struct MacDevices;

impl Devices for MacDevices {
    fn open_microphone(&self, microphone: &Microphone) -> Result<OpenMicrophone, OpenError> {
        microphone::open(microphone)
    }

    fn open_system_audio(&self) -> Result<Box<dyn Input>, OpenError> {
        Ok(Box::new(system_audio::SystemAudio::open()?))
    }
}
