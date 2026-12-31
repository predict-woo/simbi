use std::path::Path;
use std::thread;

use half::f16;
use half::slice::HalfFloatSliceExt;
use simbi_coreml::{ComputeUnits, ElementType, Model, Tensor};

use crate::bundle::BundleConfig;
use crate::{Error, Result, accelerate};

/// Added to the attention scores of padding so nothing attends to it.
const PADDING_BIAS: f32 = -1e4;

/// The Neural Engine encoder: a sequence of embeddings in, speaker logits out.
///
/// The model has one function per length bucket, in the layout the Neural Engine
/// prefers: float16, channels first. Each step runs the smallest bucket that
/// holds it, zero-padded and masked.
pub struct Encoder {
    /// Shortest first.
    buckets: Vec<Bucket>,
    layout: Layout,
    /// Row-major staging of the input, then of its transpose.
    rows: Vec<f32>,
    channels: Vec<f32>,
}

#[derive(Clone, Copy)]
struct Layout {
    hidden: usize,
    speakers: usize,
    /// Logit frames per embedding.
    upsample: usize,
}

struct Bucket {
    length: usize,
    model: Model,
    /// (1, hidden, 1, length)
    sequence: Tensor,
    /// (1, length, 1, 1)
    key_bias: Tensor,
    /// (1, 1, 1, length)
    valid: Tensor,
    /// (1, speakers, upsample, length)
    logits: Tensor,
    /// How many frames the mask currently lets through.
    unmasked: usize,
}

impl Encoder {
    /// Loads every bucket. In parallel, because loading mostly waits for the
    /// system's compiler service.
    pub fn load(path: &Path, config: &BundleConfig) -> Result<Self> {
        let layout =
            Layout { hidden: config.hidden_size, speakers: config.num_speakers, upsample: config.subsampling_factor };
        let mut lengths = config.buckets.clone().unwrap_or_else(|| vec![config.max_sequence_length]);
        lengths.sort_unstable();
        if lengths.is_empty() {
            return Err(Error::InvalidBundle("no length buckets".into()));
        }
        let buckets = in_parallel(&mut lengths, |length| Bucket::load(path, *length, layout))?;
        Ok(Self { buckets, layout, rows: Vec::new(), channels: Vec::new() })
    }

    /// Runs every bucket once, so that real steps don't pay for the first prediction.
    pub fn warm_up(&mut self) -> Result<()> {
        in_parallel(&mut self.buckets, |bucket| bucket.predict().map(drop)).map(drop)
    }

    /// Encodes the concatenation of `parts`, each row-major (frames x hidden).
    /// Returns row-major (frames * upsample x speakers) logits.
    pub fn run(&mut self, parts: &[&[f32]]) -> Result<Vec<f32>> {
        let Layout { hidden, .. } = self.layout;
        self.rows.clear();
        for part in parts {
            self.rows.extend_from_slice(part);
        }
        let frames = self.rows.len() / hidden;
        let bucket = self
            .buckets
            .iter_mut()
            .find(|bucket| frames > 0 && bucket.length >= frames)
            .ok_or_else(|| Error::InvalidState(format!("no bucket for a step of {frames} frames")))?;

        self.channels.resize(self.rows.len(), 0.0);
        accelerate::transpose_into(&self.rows, frames, hidden, &mut self.channels);
        bucket.sequence.write(|values: &mut [f16]| {
            for (padded, channel) in values.chunks_exact_mut(bucket.length).zip(self.channels.chunks_exact(frames)) {
                padded[..frames].convert_from_f32_slice(channel);
                padded[frames..].fill(f16::ZERO);
            }
        })?;
        bucket.mask(frames)?;
        read_logits(&*bucket.predict()?, frames, self.layout)
    }
}

impl Bucket {
    fn load(path: &Path, length: usize, Layout { hidden, speakers, upsample }: Layout) -> Result<Self> {
        let model = Model::load(path, ComputeUnits::CpuAndNeuralEngine, Some(&format!("len_{length}")))?;
        let sequence = Tensor::zeros::<f16>(&[1, hidden, 1, length])?;
        // The step writes this as one dense block: refuse a padded layout rather than scramble it.
        if !sequence.is_dense() {
            return Err(Error::Unexpected(format!("padded encoder input for length {length}")));
        }
        Ok(Self {
            length,
            model,
            sequence,
            key_bias: Tensor::zeros::<f16>(&[1, length, 1, 1])?,
            valid: Tensor::zeros::<f16>(&[1, 1, 1, length])?,
            logits: Tensor::zeros::<f16>(&[1, speakers, upsample, length])?,
            unmasked: 0,
        })
    }

    fn mask(&mut self, frames: usize) -> Result<()> {
        if self.unmasked != frames {
            self.key_bias.write(|bias: &mut [f16]| {
                bias[..frames].fill(f16::ZERO);
                bias[frames..].fill(f16::from_f32(PADDING_BIAS));
            })?;
            self.valid.write(|valid: &mut [f16]| {
                valid[..frames].fill(f16::ONE);
                valid[frames..].fill(f16::ZERO);
            })?;
            self.unmasked = frames;
        }
        Ok(())
    }

    fn predict(&mut self) -> Result<impl std::ops::Deref<Target = Tensor>> {
        let inputs = [("sequence", &self.sequence), ("key_bias", &self.key_bias), ("valid", &self.valid)];
        Ok(self.model.predict_into(&inputs, "logits", &mut self.logits)?)
    }
}

/// Runs `work` on every item at once and returns the results in order.
fn in_parallel<T: Send, R: Send>(items: &mut [T], work: impl Fn(&mut T) -> Result<R> + Sync) -> Result<Vec<R>> {
    thread::scope(|scope| {
        let work = &work;
        let threads = items.iter_mut().map(|item| scope.spawn(move || work(item))).collect::<Vec<_>>();
        threads.into_iter().map(|thread| thread.join().expect("the encoder thread panicked")).collect()
    })
}

/// (1, speakers, upsample, >= frames) in whatever type and padding Core ML chose ->
/// row-major (frames * upsample x speakers).
fn read_logits(logits: &Tensor, frames: usize, layout: Layout) -> Result<Vec<f32>> {
    match *logits.shape() {
        [_, speakers, upsample, length]
            if speakers == layout.speakers && upsample == layout.upsample && length >= frames => {}
        ref shape => return Err(Error::Unexpected(format!("logits of shape {shape:?}"))),
    }
    let strides = logits.strides();
    let mut out = Vec::with_capacity(frames * layout.upsample * layout.speakers);
    let mut gather = |value: &dyn Fn(usize) -> f32| {
        for frame in 0..frames {
            for step in 0..layout.upsample {
                let at = frame * strides[3] + step * strides[2];
                out.extend((0..layout.speakers).map(|speaker| value(at + speaker * strides[1])));
            }
        }
    };
    match logits.element_type() {
        Some(ElementType::Float16) => logits.read(|values: &[f16]| gather(&|i| values[i].to_f32()))?,
        Some(ElementType::Float32) => logits.read(|values: &[f32]| gather(&|i| values[i]))?,
        None => return Err(Error::Unexpected("logits of an unknown element type".into())),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: Layout = Layout { hidden: 1, speakers: 3, upsample: 2 };
    const LENGTH: usize = 5;

    /// Unique per position.
    fn value(speaker: usize, step: usize, frame: usize) -> f32 {
        (speaker * 100 + step * 10 + frame) as f32
    }

    fn logits() -> Vec<f32> {
        (0..LAYOUT.speakers)
            .flat_map(|s| (0..LAYOUT.upsample).flat_map(move |j| (0..LENGTH).map(move |i| value(s, j, i))))
            .collect()
    }

    fn expected(frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| (0..LAYOUT.upsample).flat_map(move |j| (0..LAYOUT.speakers).map(move |s| value(s, j, i))))
            .collect()
    }

    #[test]
    fn reads_the_half_precision_output() {
        let mut tensor = Tensor::zeros::<f16>(&[1, LAYOUT.speakers, LAYOUT.upsample, LENGTH]).unwrap();
        tensor.write(|values: &mut [f16]| values.convert_from_f32_slice(&logits())).unwrap();
        assert_eq!(read_logits(&tensor, 4, LAYOUT).unwrap(), expected(4));
    }

    #[test]
    fn reads_a_single_precision_array_returned_instead() {
        let mut tensor = Tensor::zeros::<f32>(&[1, LAYOUT.speakers, LAYOUT.upsample, LENGTH]).unwrap();
        tensor.write(|values: &mut [f32]| values.copy_from_slice(&logits())).unwrap();
        assert_eq!(read_logits(&tensor, 5, LAYOUT).unwrap(), expected(5));
    }

    #[test]
    fn a_wrong_shape_is_an_error() {
        let tensor = Tensor::zeros::<f16>(&[1, LAYOUT.speakers + 1, LAYOUT.upsample, LENGTH]).unwrap();
        assert!(read_logits(&tensor, 4, LAYOUT).is_err());
    }
}
