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
//! - [`SampleRing`] keeps the recent past of a recording at hand.

use std::time::Duration;

pub mod capture;
mod core_audio;
mod input_devices;
mod media;
mod permission;
mod playback;
mod resampler;
mod ring;
#[cfg(test)]
mod testing;
pub mod webm;

pub use capture::{
    Capture, CaptureError, CaptureEvent, Clip, ClipDevices, Devices, MacDevices, Microphone, Pace, Source, SourceState,
    Sources,
};
pub use input_devices::{InputDevice, InputDevices};
pub use media::{MediaError, MediaKind, MediaStream};
pub use permission::{Permission, microphone_permission, request_microphone, try_system_audio};
pub use playback::{Playback, PlaybackError};
pub use ring::SampleRing;

/// Samples per second of all sound inside Simbi.
pub const SAMPLE_RATE: u32 = 16_000;

/// How long `samples` last. Exact: a sample is 62.5 µs.
pub fn duration_of(samples: u64) -> Duration {
    Duration::from_nanos(samples * (1_000_000_000 / SAMPLE_RATE as u64))
}

/// How many whole samples fit into `duration`.
pub fn samples_in(duration: Duration) -> u64 {
    (duration.as_nanos() * SAMPLE_RATE as u128 / 1_000_000_000) as u64
}
