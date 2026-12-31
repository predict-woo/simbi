use std::sync::Arc;

use simbi_coreml::{Model, Tensor};

use super::{ModelError, VoiceDetector};
use crate::grid::VOICE_CHUNK_SAMPLES;

/// From here on a chunk counts as a voice.
const THRESHOLD: f32 = 0.85;

/// The model also sees the end of the chunk before.
const CONTEXT: usize = 64;

/// What the model remembers between chunks, twice.
const MEMORY: usize = 128;

/// Silero VAD. The model is shared, what it remembers of the audio is not.
pub struct SileroVoice {
    model: Arc<Model>,
    /// The context, then the chunk being filled.
    input: Tensor,
    filled: usize,
    hidden: Tensor,
    cell: Tensor,
}

impl SileroVoice {
    pub fn new(model: Arc<Model>) -> Result<Self, simbi_coreml::Error> {
        Ok(Self {
            model,
            input: Tensor::zeros::<f32>(&[1, CONTEXT + VOICE_CHUNK_SAMPLES])?,
            filled: 0,
            hidden: Tensor::zeros::<f32>(&[1, MEMORY])?,
            cell: Tensor::zeros::<f32>(&[1, MEMORY])?,
        })
    }

    /// Takes the next samples and returns how likely each chunk they complete holds a
    /// voice.
    pub fn probabilities(&mut self, mut samples: &[f32]) -> Result<Vec<f32>, simbi_coreml::Error> {
        let mut probabilities = Vec::new();
        while !samples.is_empty() {
            let (next, rest) = samples.split_at(samples.len().min(VOICE_CHUNK_SAMPLES - self.filled));
            let start = CONTEXT + self.filled;
            self.input.write(|input: &mut [f32]| input[start..start + next.len()].copy_from_slice(next))?;
            self.filled += next.len();
            samples = rest;
            if self.filled == VOICE_CHUNK_SAMPLES {
                probabilities.push(self.step()?);
            }
        }
        Ok(probabilities)
    }

    fn step(&mut self) -> Result<f32, simbi_coreml::Error> {
        let inputs = [("audio_input", &self.input), ("hidden_state", &self.hidden), ("cell_state", &self.cell)];
        let outputs = self.model.predict(&inputs)?;
        self.hidden = outputs.tensor("new_hidden_state")?;
        self.cell = outputs.tensor("new_cell_state")?;
        self.input.write(|input: &mut [f32]| input.copy_within(VOICE_CHUNK_SAMPLES.., 0))?;
        self.filled = 0;
        outputs.tensor("vad_output")?.read(|output: &[f32]| output[0])
    }
}

impl VoiceDetector for SileroVoice {
    fn push(&mut self, samples: &[f32]) -> Result<Vec<bool>, ModelError> {
        Ok(self.probabilities(samples)?.into_iter().map(|probability| probability >= THRESHOLD).collect())
    }
}
