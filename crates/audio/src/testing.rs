use std::f32::consts::TAU;

use crate::SAMPLE_RATE;

/// A 440 Hz tone at half volume.
pub(crate) fn tone(seconds: f32) -> Vec<f32> {
    sine(440.0, SAMPLE_RATE, seconds)
}

pub(crate) fn sine(frequency: f32, sample_rate: u32, seconds: f32) -> Vec<f32> {
    let rate = sample_rate as f32;
    (0..(seconds * rate).round() as usize).map(|i| 0.5 * (TAU * frequency * (i as f32 / rate)).sin()).collect()
}

/// Root mean square: 0.35 for a tone at half volume.
pub(crate) fn loudness(samples: &[f32]) -> f32 {
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
}
