//! From sound to transcript: speech and speaker detection, cutting, uploads, the pipelines.

pub mod blocks;
pub mod cut;
pub mod grid;
pub mod import;
pub mod inspector;
pub mod models;
pub mod recording;
pub mod speech;
#[cfg(test)]
mod testing;
pub mod transcription;
