//! Simbi's one audio file format: Opus in a WebM that is never finalized.
//!
//! The file has no index and no length, and its clusters have an unknown size. So it
//! is whole after every write, a crash costs at most the last packet, and a later
//! session goes on by adding clusters. Positions are samples on the note's timeline.

mod container;
mod decoder;
mod encoder;

pub use decoder::{AudioFile, Block, Cluster, Decoder};
pub use encoder::{Encoder, write_clip};

use crate::SAMPLE_RATE;

/// The text is for the user.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The audio can't be saved. Check that your disk has free space.")]
    Write(#[source] std::io::Error),
    #[error("The audio couldn't be read.")]
    Read(#[source] std::io::Error),
    #[error("The note's audio file is damaged.")]
    Damaged,
    /// The file is longer or shorter than the note's records say.
    #[error("The note's audio file doesn't match its records, so it can't be continued. Use a new note instead.")]
    TimelineMismatch,
    #[error("The audio couldn't be compressed.")]
    Encode(#[source] opus::Error),
    #[error("The audio couldn't be read.")]
    Decode(#[source] opus::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// The container counts in milliseconds.
const SAMPLES_PER_MS: u64 = SAMPLE_RATE as u64 / 1000;

/// Samples in one Opus packet: 20 ms.
const PACKET_SAMPLES: usize = 320;

/// How far playback has to seek at most, and what a damaged stretch can cost.
const CLUSTER_SAMPLES: u64 = 5 * SAMPLE_RATE as u64;

#[cfg(test)]
mod tests;
