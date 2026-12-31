use std::ptr::NonNull;
use std::sync::Mutex;

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::AnyThread as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_audio::{
    AudioDeviceCreateIOProcIDWithBlock, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart,
    AudioDeviceStop, AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap,
    AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap, AudioObjectID, CATapDescription,
    CATapMuteBehavior, kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey,
    kAudioTapPropertyFormat,
};
use objc2_core_audio_types::{
    AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, kAudioFormatFlagIsFloat, kAudioFormatLinearPCM,
};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID};

use crate::capture::callback::{CallbackReader, CallbackWriter, EndSignal, buffer};
use crate::capture::{Format, Input, InputStatus, OpenError};
use crate::core_audio::{self, Listener};

const DEVICE_ID_PREFIX: &str = "app.getsimbi.system-audio.";

/// Whether this is the device that exists while Simbi records the system's audio.
pub(crate) fn is_system_audio_device(uid: &str) -> bool {
    uid.starts_with(DEVICE_ID_PREFIX)
}

/// Everything the Mac plays, on all devices and from all apps, without changing what is
/// heard: a tap, read through a private device whose only input it is.
///
/// Ends when the output device or the tap's format changes.
pub(super) struct SystemAudio {
    // In the order in which they have to go.
    _listeners: [Listener; 2],
    _running: RunningDevice,
    _device: PrivateDevice,
    _tap: Tap,
    sound: CallbackReader,
}

impl SystemAudio {
    /// The first time, this is what makes macOS ask for the permission.
    pub(super) fn open() -> Result<Self, OpenError> {
        let tap = Tap::create()?;
        let description = core_audio::tap_format(tap.id).ok_or_else(|| failed("reading the tap's format", None))?;
        let format = usable_format(&description)?;
        let device = PrivateDevice::create(&tap.uid)?;
        let (writer, sound) = buffer(format);
        let end = writer.end_signal();
        let queue = DispatchQueue::new("app.getsimbi.system-audio", None);
        let running = RunningDevice::start(device.0, &queue, writer)?;
        let listeners = [
            end_when_changed(core_audio::SYSTEM, kAudioHardwarePropertyDefaultOutputDevice, &queue, &end, || {
                core_audio::default_device(kAudioHardwarePropertyDefaultOutputDevice)
            }),
            end_when_changed(tap.id, kAudioTapPropertyFormat, &queue, &end, {
                let tap = tap.id;
                move || core_audio::tap_format(tap)
            }),
        ];
        Ok(Self { _listeners: listeners, _running: running, _device: device, _tap: tap, sound })
    }
}

impl Input for SystemAudio {
    fn format(&self) -> Format {
        self.sound.format()
    }

    fn read(&mut self, sound: &mut Vec<f32>) -> InputStatus {
        self.sound.read(sound)
    }
}

fn failed(step: &str, status: Option<i32>) -> OpenError {
    let status = status.map(|status| format!(": status {status}")).unwrap_or_default();
    OpenError::SystemAudioFailed(format!("{step}{status}"))
}

fn check(step: &str, status: i32) -> Result<(), OpenError> {
    if status == 0 { Ok(()) } else { Err(failed(step, Some(status))) }
}

fn usable_format(description: &AudioStreamBasicDescription) -> Result<Format, OpenError> {
    let is_float = description.mFormatID == kAudioFormatLinearPCM
        && description.mFormatFlags & kAudioFormatFlagIsFloat != 0
        && description.mBitsPerChannel == 32;
    let channels = u16::try_from(description.mChannelsPerFrame).ok().filter(|channels| *channels > 0);
    match channels {
        Some(channels) if is_float && description.mSampleRate >= 1.0 => {
            Ok(Format { sample_rate: description.mSampleRate as u32, channels })
        }
        _ => Err(failed(&format!("the tap has an unknown format, {description:?}"), None)),
    }
}

/// Core Audio's listeners also fire when nothing changed.
fn end_when_changed<T: PartialEq + Send + Sync + 'static>(
    object: AudioObjectID,
    property: u32,
    queue: &DispatchRetained<DispatchQueue>,
    end: &EndSignal,
    read: impl Fn() -> T + Send + Sync + 'static,
) -> Listener {
    let (before, end) = (read(), end.clone());
    Listener::new(object, property, queue, move || {
        if read() != before {
            end.send();
        }
    })
}

struct Tap {
    id: AudioObjectID,
    uid: String,
}

impl Tap {
    fn create() -> Result<Self, OpenError> {
        let description = Self::description();
        let mut id = 0;
        // SAFETY: valid pointers.
        let status = unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut id) };
        if status != 0 || id == 0 {
            tracing::warn!(status, "the system's audio can't be tapped");
            return Err(OpenError::SystemAudioDenied);
        }
        // SAFETY: no conditions.
        let uid = unsafe { description.UUID() }.UUIDString().to_string();
        Ok(Self { id, uid })
    }

    fn description() -> Retained<CATapDescription> {
        let nothing_excluded = NSArray::<NSNumber>::new();
        // SAFETY: a valid array, and setters without conditions.
        unsafe {
            let description =
                CATapDescription::initStereoGlobalTapButExcludeProcesses(CATapDescription::alloc(), &nothing_excluded);
            description.setPrivate(true);
            description.setMuteBehavior(CATapMuteBehavior::Unmuted);
            description
        }
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: created by this process, and nothing uses it any more.
        unsafe { AudioHardwareDestroyProcessTap(self.id) };
    }
}

/// A device that only this process sees.
struct PrivateDevice(AudioObjectID);

impl PrivateDevice {
    fn create(tap_uid: &str) -> Result<Self, OpenError> {
        let description = Self::description(tap_uid);
        // SAFETY: the two types are the same object to macOS ("toll-free bridged").
        let description = unsafe { &*Retained::as_ptr(&description).cast::<CFDictionary>() };
        let mut id = 0;
        // SAFETY: the keys and values are what Core Audio documents.
        let status = unsafe { AudioHardwareCreateAggregateDevice(description, NonNull::from(&mut id)) };
        check("creating the device", status)?;
        Ok(Self(id))
    }

    fn description(tap_uid: &str) -> Retained<NSDictionary<NSString, AnyObject>> {
        let uid = NSString::from_str(&format!("{DEVICE_ID_PREFIX}{}", NSUUID::new().UUIDString()));
        let yes = NSNumber::new_bool(true);
        let tap =
            dictionary(&[(kAudioSubTapUIDKey, &NSString::from_str(tap_uid)), (kAudioSubTapDriftCompensationKey, &yes)]);
        let taps = NSArray::from_retained_slice(&[tap]);
        dictionary(&[
            (kAudioAggregateDeviceNameKey, &NSString::from_str("Simbi System Audio")),
            (kAudioAggregateDeviceUIDKey, &uid),
            (kAudioAggregateDeviceIsPrivateKey, &yes),
            (kAudioAggregateDeviceTapAutoStartKey, &yes),
            (kAudioAggregateDeviceTapListKey, &taps),
        ])
    }
}

impl Drop for PrivateDevice {
    fn drop(&mut self) {
        // SAFETY: created by this process, and nothing uses it any more.
        unsafe { AudioHardwareDestroyAggregateDevice(self.0) };
    }
}

fn dictionary(entries: &[(&std::ffi::CStr, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys = entries.iter().map(|(key, _)| NSString::from_str(&key.to_string_lossy())).collect::<Vec<_>>();
    let keys = keys.iter().map(|key| &**key).collect::<Vec<_>>();
    NSDictionary::from_slices(&keys, &entries.iter().map(|(_, value)| *value).collect::<Vec<_>>())
}

/// A device that is being read.
struct RunningDevice {
    device: AudioObjectID,
    callback: AudioDeviceIOProcID,
}

impl RunningDevice {
    fn start(device: AudioObjectID, queue: &DispatchQueue, writer: CallbackWriter) -> Result<Self, OpenError> {
        // Never waited for: the queue makes one call at a time.
        let writer = Mutex::new(writer);
        let block = RcBlock::new(
            move |_: NonNull<AudioTimeStamp>,
                  input: NonNull<AudioBufferList>,
                  _: NonNull<AudioTimeStamp>,
                  _: NonNull<AudioBufferList>,
                  _: NonNull<AudioTimeStamp>| {
                if let Ok(mut writer) = writer.try_lock() {
                    // SAFETY: Core Audio's buffers are valid during the call, and hold
                    // the 32-bit floats that `usable_format` checked for.
                    unsafe { write(&mut writer, input) };
                }
            },
        );
        let mut callback = None;
        // SAFETY: valid pointers; Core Audio keeps its own references to block and queue.
        let status = unsafe {
            AudioDeviceCreateIOProcIDWithBlock(
                NonNull::from(&mut callback),
                device,
                Some(queue),
                RcBlock::as_ptr(&block),
            )
        };
        check("connecting to the device", status)?;
        let running = Self { device, callback };
        // SAFETY: the callback belongs to this device.
        check("starting the device", unsafe { AudioDeviceStart(device, callback) })?;
        Ok(running)
    }
}

impl Drop for RunningDevice {
    fn drop(&mut self) {
        // SAFETY: the callback belongs to this device, which still exists.
        unsafe {
            AudioDeviceStop(self.device, self.callback);
            AudioDeviceDestroyIOProcID(self.device, self.callback);
        }
    }
}

/// # Safety
///
/// `list` must be valid and hold 32-bit floats.
unsafe fn write(writer: &mut CallbackWriter, list: NonNull<AudioBufferList>) {
    // SAFETY: the list is valid, and its buffers follow one another for as long as it
    // says. The reference must not be to the struct, which only covers the first one.
    let buffers = unsafe {
        let count = (*list.as_ptr()).mNumberBuffers as usize;
        std::slice::from_raw_parts((&raw const (*list.as_ptr()).mBuffers).cast(), count)
    };
    writer.write_buffers(buffers.iter().map(|buffer: &objc2_core_audio_types::AudioBuffer| {
        let samples = buffer.mDataByteSize as usize / size_of::<f32>();
        match NonNull::new(buffer.mData.cast::<f32>()) {
            // SAFETY: as long as the buffer says, and valid during the call.
            Some(data) => unsafe { std::slice::from_raw_parts(data.as_ptr(), samples) },
            None => &[],
        }
    }));
}

#[cfg(test)]
mod tests {
    use objc2_core_audio_types::{AudioBuffer, kAudioFormatFlagIsNonInterleaved, kAudioFormatFlagIsPacked};

    use super::*;

    #[test]
    fn the_tap_hears_everything_and_mutes_nothing() {
        let description = Tap::description();
        // SAFETY: getters without conditions.
        unsafe {
            assert!(description.isPrivate() && description.isExclusive() && description.isMixdown());
            assert_eq!(description.processes().count(), 0);
            assert_eq!(description.isMuted(), CATapMuteBehavior::Unmuted);
        }
    }

    #[test]
    fn the_device_has_the_tap_as_its_only_part_and_an_id_of_its_own() {
        let description = PrivateDevice::description("the-tap");
        let value =
            |key: &std::ffi::CStr| description.objectForKey(&NSString::from_str(key.to_str().unwrap())).unwrap();
        let uid = value(kAudioAggregateDeviceUIDKey).downcast::<NSString>().unwrap().to_string();
        assert!(is_system_audio_device(&uid));
        assert!(!is_system_audio_device("BuiltInMicrophoneDevice"));
        assert!(value(kAudioAggregateDeviceIsPrivateKey).downcast::<NSNumber>().unwrap().boolValue());
        let taps = value(kAudioAggregateDeviceTapListKey).downcast::<NSArray>().unwrap();
        assert_eq!(taps.count(), 1);
        let tap = taps.objectAtIndex(0).downcast::<NSDictionary>().unwrap();
        let tap_uid = tap.objectForKey(&NSString::from_str(kAudioSubTapUIDKey.to_str().unwrap())).unwrap();
        assert_eq!(tap_uid.downcast::<NSString>().unwrap().to_string(), "the-tap");
        assert_eq!(description.count(), 5);
    }

    fn format(flags: u32, channels: u32) -> AudioStreamBasicDescription {
        AudioStreamBasicDescription {
            mSampleRate: 48_000.0,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: flags,
            mBytesPerPacket: 4 * channels,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4 * channels,
            mChannelsPerFrame: channels,
            mBitsPerChannel: 32,
            mReserved: 0,
        }
    }

    #[test]
    fn only_sound_that_can_be_read_is_taken() {
        let float = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked;
        let expected = Format { sample_rate: 48_000, channels: 2 };
        assert_eq!(usable_format(&format(float, 2)), Ok(expected));
        assert_eq!(usable_format(&format(float | kAudioFormatFlagIsNonInterleaved, 2)), Ok(expected));
        assert!(usable_format(&format(kAudioFormatFlagIsPacked, 2)).is_err());
        assert!(usable_format(&format(float, 0)).is_err());
    }

    /// Like `AudioBufferList`, whose declared length is 1.
    #[repr(C)]
    struct TwoBuffers {
        count: u32,
        buffers: [AudioBuffer; 2],
    }

    fn audio_buffer(samples: &mut [f32], channels: u32) -> AudioBuffer {
        AudioBuffer {
            mNumberChannels: channels,
            mDataByteSize: size_of_val(samples) as u32,
            mData: samples.as_mut_ptr().cast(),
        }
    }

    #[test]
    fn buffers_with_one_or_all_channels_are_read() {
        let (mut writer, mut reader) = buffer(Format { sample_rate: 100, channels: 2 });
        let (mut left, mut right, mut both) = ([1.0, 2.0], [-1.0, -2.0], [3.0, -3.0]);
        let mut planar = TwoBuffers { count: 2, buffers: [audio_buffer(&mut left, 1), audio_buffer(&mut right, 1)] };
        let mut interleaved = AudioBufferList { mNumberBuffers: 1, mBuffers: [audio_buffer(&mut both, 2)] };
        let silent = AudioBuffer { mNumberChannels: 2, mDataByteSize: 0, mData: std::ptr::null_mut() };
        let mut empty = AudioBufferList { mNumberBuffers: 1, mBuffers: [silent] };
        // SAFETY: valid lists of floats.
        unsafe {
            write(&mut writer, NonNull::from(&mut planar).cast());
            write(&mut writer, NonNull::from(&mut interleaved));
            write(&mut writer, NonNull::from(&mut empty));
        }
        let mut sound = Vec::new();
        reader.read(&mut sound);
        assert_eq!(sound, [1.0, -1.0, 2.0, -2.0, 3.0, -3.0]);
    }
}
