use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::features::{FFT_BINS, MEL_BANDS, WINDOW};
use crate::{Error, Result};

#[derive(Clone, Debug, Deserialize)]
pub struct SpeakerCacheConfig {
    pub fifo_length: usize,
    pub speaker_cache_update_period: usize,
    pub speaker_cache_length: usize,
    pub silence_frames_per_speaker: usize,
    pub prediction_score_threshold: f64,
    pub latest_frames_score_boost: f64,
    pub strong_boost_rate: f64,
    pub weak_boost_rate: f64,
    pub min_positive_scores_rate: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BundleConfig {
    pub model_layout: String,
    pub buckets: Option<Vec<usize>>,
    pub max_sequence_length: usize,
    pub hidden_size: usize,
    pub num_speakers: usize,
    pub subsampling_factor: usize,
    pub speaker_cache: SpeakerCacheConfig,
}

/// The files of one downloaded model: `config.json`, the compiled encoder and the
/// weights that run on the CPU, as raw little-endian floats.
pub struct ModelBundle {
    path: PathBuf,
    pub config: BundleConfig,
    pub window: Vec<f32>,
    /// (bands x bins), row-major.
    pub mel_filters: Vec<f32>,
    /// (hidden x stacked bands), row-major.
    pub stacking_weight: Vec<f32>,
    pub silence_embedding: Vec<f32>,
}

impl ModelBundle {
    pub fn open(path: &Path) -> Result<Self> {
        let config_path = path.join("config.json");
        let config = fs::read(&config_path)
            .map_err(|error| Error::unreadable(&config_path, &error))
            .and_then(|json| serde_json::from_slice(&json).map_err(|error| Error::unreadable(&config_path, &error)))?;
        let BundleConfig { hidden_size, subsampling_factor, .. } = config;
        Ok(Self {
            window: read_floats(&path.join("window.f32"), WINDOW)?,
            mel_filters: read_floats(&path.join("mel_filters.f32"), MEL_BANDS * FFT_BINS)?,
            stacking_weight: read_floats(
                &path.join("stacking_weight.f32"),
                hidden_size * MEL_BANDS * subsampling_factor,
            )?,
            silence_embedding: read_floats(&path.join("silence_embeds.f32"), hidden_size)?,
            path: path.to_owned(),
            config,
        })
    }

    pub fn encoder_path(&self) -> PathBuf {
        self.path.join("Encoder.mlmodelc")
    }
}

fn read_floats(path: &Path, count: usize) -> Result<Vec<f32>> {
    let bytes = fs::read(path).map_err(|error| Error::unreadable(path, &error))?;
    let (values, rest) = bytes.as_chunks::<4>();
    if values.len() != count || !rest.is_empty() {
        return Err(Error::InvalidBundle(format!(
            "{}: {} bytes, expected {count} floats",
            path.display(),
            bytes.len()
        )));
    }
    Ok(values.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect())
}
