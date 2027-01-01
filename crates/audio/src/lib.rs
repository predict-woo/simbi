//! Sound in and out: devices, capture, mixing, Opus and WebM, media files, playback.
//!
//! Inside Simbi all sound is 16 kHz mono `f32`, and a place in a note's audio is a
//! number of such samples.
//!
//! - [`Capture`] records the microphone and the system's audio into one stream, and
//!   goes on when devices change. It gets them from [`Devices`]: [`MacDevices`] in the
//!   app, [`ClipDevices`] in tests and previews.
//! - [`webm`] writes and reads `audio.webm` and the clips that are uploaded.
//! - [`MediaStream`] decodes the audio and video files a user imports.
//! - [`Playback`] plays a note's audio.
//! - [`MicrophoneUse`] tells which other processes listen to a microphone.

use std::time::Duration;

pub mod capture;
mod core_audio;
mod input_devices;
mod media;
mod microphone_use;
mod permission;
mod playback;
mod resampler;
#[cfg(test)]
mod testing;
pub mod webm;

pub use capture::{
    Capture, CaptureError, CaptureEvent, Clip, ClipDevices, Devices, MacDevices, Microphone, Mute, Pace, Source,
    SourceState, Sources,
};
pub use input_devices::{InputDevice, InputDevices};
pub use media::{MediaError, MediaKind, MediaStream};
pub use microphone_use::MicrophoneUse;
pub use permission::{Permission, microphone_permission, request_microphone, try_system_audio};
pub use playback::{Playback, PlaybackError};

/// Samples per second of all sound inside Simbi.
pub const SAMPLE_RATE: u32 = 16_000;

const NANOS_PER_SAMPLE: u64 = 1_000_000_000 / SAMPLE_RATE as u64;

/// How long `samples` last. Exact: a sample is a whole number of nanoseconds.
pub fn duration_of(samples: u64) -> Duration {
    Duration::from_nanos(samples * NANOS_PER_SAMPLE)
}

/// How many whole samples fit into `duration`.
pub fn whole_samples_in(duration: Duration) -> u64 {
    // Millennia fit.
    duration.as_nanos() as u64 / NANOS_PER_SAMPLE
}

/// The first sample at or after `time`.
pub fn first_sample_at(time: Duration) -> u64 {
    (time.as_nanos() as u64).div_ceil(NANOS_PER_SAMPLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_between_two_samples_is_rounded_as_the_name_says() {
        assert_eq!(duration_of(1), Duration::from_nanos(62_500));
        for (time, whole, first) in [(3_000_000_000, 48_000, 48_000), (62_501, 1, 2), (62_499, 0, 1), (0, 0, 0)] {
            let time = Duration::from_nanos(time);
            assert_eq!((whole_samples_in(time), first_sample_at(time)), (whole, first), "{time:?}");
        }
    }
}
