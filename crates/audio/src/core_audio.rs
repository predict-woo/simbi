//! What is needed of Core Audio's devices and processes, as safe functions.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2_core_audio::{
    AudioObjectAddPropertyListenerBlock, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, AudioObjectPropertyListenerBlock, AudioObjectPropertyScope,
    AudioObjectPropertySelector, AudioObjectRemovePropertyListenerBlock, kAudioDevicePropertyDeviceIsRunningSomewhere,
    kAudioDevicePropertyDeviceUID, kAudioDevicePropertyStreams, kAudioHardwarePropertyDevices,
    kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyElementMain, kAudioObjectPropertyName,
    kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeInput, kAudioObjectSystemObject,
    kAudioProcessPropertyIsRunningInput, kAudioProcessPropertyPID, kAudioTapPropertyFormat,
};
use objc2_core_audio_types::AudioStreamBasicDescription;
use objc2_core_foundation::{CFRetained, CFString};

/// The object whose properties are the Mac's devices and defaults.
pub(crate) const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

/// All devices with their current ids, which are only good until a device changes.
pub(crate) fn devices() -> Vec<AudioObjectID> {
    objects(kAudioHardwarePropertyDevices)
}

/// Every process that has to do with sound right now. These are no process ids: see [`process_id`].
pub(crate) fn processes() -> Vec<AudioObjectID> {
    objects(kAudioHardwarePropertyProcessObjectList)
}

/// The system's objects that `selector` lists.
fn objects(selector: AudioObjectPropertySelector) -> Vec<AudioObjectID> {
    let address = address(selector, kAudioObjectPropertyScopeGlobal);
    let mut size = data_size(SYSTEM, address);
    let mut objects: Vec<AudioObjectID> = vec![0; size as usize / size_of::<AudioObjectID>()];
    let Some(first) = NonNull::new(objects.as_mut_ptr()) else { return objects };
    // SAFETY: the property is an array of ids, and `size` is what `objects` has room for.
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            first.cast::<c_void>(),
        )
    };
    // There may be fewer than a moment ago.
    objects.truncate(if status == 0 { size as usize / size_of::<AudioObjectID>() } else { 0 });
    objects
}

pub(crate) fn process_id(process: AudioObjectID) -> Option<i32> {
    // SAFETY: the property is a process id, which is an `i32`.
    unsafe { read::<i32>(process, kAudioProcessPropertyPID, 0) }
}

/// Whether the process is taking in sound, from whatever device.
pub(crate) fn is_process_listening(process: AudioObjectID) -> bool {
    // SAFETY: the property is a number that stands for yes or no.
    unsafe { read::<u32>(process, kAudioProcessPropertyIsRunningInput, 0) }.is_some_and(|is_running| is_running != 0)
}

/// Whether any process uses the device.
pub(crate) fn is_in_use(device: AudioObjectID) -> bool {
    // SAFETY: the property is a number that stands for yes or no.
    unsafe { read::<u32>(device, kAudioDevicePropertyDeviceIsRunningSomewhere, 0) }
        .is_some_and(|is_running| is_running != 0)
}

/// A device's id across restarts.
pub(crate) fn uid(device: AudioObjectID) -> Option<String> {
    string(device, kAudioDevicePropertyDeviceUID)
}

pub(crate) fn name(device: AudioObjectID) -> Option<String> {
    string(device, kAudioObjectPropertyName)
}

pub(crate) fn has_input(device: AudioObjectID) -> bool {
    data_size(device, address(kAudioDevicePropertyStreams, kAudioObjectPropertyScopeInput)) > 0
}

/// The device that `selector` names as a default. `None` if there is none.
pub(crate) fn default_device(selector: AudioObjectPropertySelector) -> Option<AudioObjectID> {
    // SAFETY: the defaults are device ids.
    unsafe { read::<AudioObjectID>(SYSTEM, selector, 0) }.filter(|device| *device != 0)
}

/// Format of the sound a process tap delivers.
pub(crate) fn tap_format(tap: AudioObjectID) -> Option<AudioStreamBasicDescription> {
    let empty = AudioStreamBasicDescription {
        mSampleRate: 0.0,
        mFormatID: 0,
        mFormatFlags: 0,
        mBytesPerPacket: 0,
        mFramesPerPacket: 0,
        mBytesPerFrame: 0,
        mChannelsPerFrame: 0,
        mBitsPerChannel: 0,
        mReserved: 0,
    };
    // SAFETY: a tap's format is such a description.
    unsafe { read(tap, kAudioTapPropertyFormat, empty) }
}

fn string(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Option<String> {
    // SAFETY: `selector` is one of the properties that are strings.
    let string = unsafe { read::<*mut CFString>(object, selector, ptr::null_mut()) }?;
    // SAFETY: the caller owns the string it gets.
    let string = unsafe { CFRetained::from_raw(NonNull::new(string)?) };
    Some(string.to_string())
}

/// # Safety
///
/// The property must be a `T`.
unsafe fn read<T>(object: AudioObjectID, selector: AudioObjectPropertySelector, mut value: T) -> Option<T> {
    let mut size = size_of::<T>() as u32;
    // SAFETY: `size` is the size of `value`, which holds what the property is.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address(selector, kAudioObjectPropertyScopeGlobal)),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast::<c_void>(),
        )
    };
    (status == 0 && size as usize == size_of::<T>()).then_some(value)
}

/// 0 for a property that isn't there.
fn data_size(object: AudioObjectID, address: AudioObjectPropertyAddress) -> u32 {
    let mut size = 0;
    // SAFETY: only pointers to locals.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(object, NonNull::from(&address), 0, ptr::null(), NonNull::from(&mut size))
    };
    if status == 0 { size } else { 0 }
}

fn address(selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

/// Calls a function when a property may have changed, until this is dropped. A call that
/// is under way then still finishes.
pub(crate) struct Listener {
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
    queue: DispatchRetained<DispatchQueue>,
    block: RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>,
}

// SAFETY: the block only holds a `Send + Sync` function, and Core Audio takes listeners
// off on any thread.
unsafe impl Send for Listener {}

impl Listener {
    /// `on_change` runs on `queue`. Core Audio also calls when nothing is different.
    pub(crate) fn new(
        object: AudioObjectID,
        selector: AudioObjectPropertySelector,
        queue: &DispatchRetained<DispatchQueue>,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let block = RcBlock::new(move |_count: u32, _addresses: NonNull<AudioObjectPropertyAddress>| on_change());
        let address = address(selector, kAudioObjectPropertyScopeGlobal);
        let listener = Self { object, address, queue: queue.clone(), block };
        // SAFETY: valid pointers; Core Audio keeps its own reference to the block.
        let status = unsafe {
            AudioObjectAddPropertyListenerBlock(object, NonNull::from(&address), Some(queue), listener.block())
        };
        if status != 0 {
            tracing::warn!(status, selector, "changes of an audio device won't be noticed");
        }
        listener
    }

    fn block(&self) -> AudioObjectPropertyListenerBlock {
        RcBlock::as_ptr(&self.block)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: the same values as when it was added.
        unsafe {
            AudioObjectRemovePropertyListenerBlock(
                self.object,
                NonNull::from(&self.address),
                Some(&self.queue),
                self.block(),
            )
        };
    }
}
