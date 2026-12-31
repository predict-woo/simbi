use rubato::audioadapter_buffers::direct::SequentialSlice;
use rubato::{Fft, FixedSync, Resampler as _};

use crate::SAMPLE_RATE;

/// Converts mono sound of a fixed sample rate to [`SAMPLE_RATE`], block by block.
///
/// It works in chunks of 20 ms and gives back what is complete. Nothing is shifted: the
/// filter's delay is taken off at the start and made up for by [`Resampler::finish`].
pub(crate) enum Resampler {
    /// The rate is right already.
    Unchanged,
    Fft(Box<Conversion>),
}

pub(crate) struct Conversion {
    filter: Fft<f32>,
    /// Shorter than a chunk.
    waiting: Vec<f32>,
    /// Output still to be dropped, because it is the filter's delay.
    delay: usize,
    sample_rate: u32,
    samples_in: u64,
    samples_out: u64,
}

impl Resampler {
    /// Panics at a sample rate of 0.
    pub(crate) fn new(sample_rate: u32) -> Self {
        if sample_rate == SAMPLE_RATE {
            return Self::Unchanged;
        }
        let chunk = (sample_rate / 50).max(1) as usize;
        let filter = Fft::new(sample_rate as usize, SAMPLE_RATE as usize, chunk, 1, FixedSync::Both)
            .expect("a sample rate above 0 can be converted");
        Self::Fft(Box::new(Conversion {
            delay: filter.output_delay(),
            filter,
            waiting: Vec::new(),
            sample_rate,
            samples_in: 0,
            samples_out: 0,
        }))
    }

    pub(crate) fn push(&mut self, sound: Vec<f32>) -> Vec<f32> {
        match self {
            Self::Unchanged => sound,
            Self::Fft(conversion) => conversion.push(&sound),
        }
    }

    /// What is still inside. Together with everything before, this lasts exactly as long
    /// as what went in.
    pub(crate) fn finish(&mut self) -> Vec<f32> {
        match self {
            Self::Unchanged => Vec::new(),
            Self::Fft(conversion) => conversion.finish(),
        }
    }
}

impl Conversion {
    fn push(&mut self, sound: &[f32]) -> Vec<f32> {
        self.samples_in += sound.len() as u64;
        self.waiting.extend_from_slice(sound);
        self.convert_waiting()
    }

    fn finish(&mut self) -> Vec<f32> {
        let due = (self.samples_in * u64::from(SAMPLE_RATE)).div_ceil(self.sample_rate.into()) - self.samples_out;
        let mut converted = Vec::new();
        while (converted.len() as u64) < due {
            self.waiting.resize(self.filter.input_frames_next(), 0.0);
            converted.append(&mut self.convert_waiting());
        }
        converted.truncate(due as usize);
        converted
    }

    fn convert_waiting(&mut self) -> Vec<f32> {
        let (chunk, converted_chunk) = (self.filter.input_frames_next(), self.filter.output_frames_next());
        let chunks = self.waiting.len() / chunk;
        let mut converted = vec![0.0; chunks * converted_chunk];
        for (from, to) in self.waiting.chunks_exact(chunk).zip(converted.chunks_exact_mut(converted_chunk)) {
            let from = SequentialSlice::new(from, 1, chunk).expect("a whole chunk");
            let mut to = SequentialSlice::new_mut(to, 1, converted_chunk).expect("a whole chunk");
            self.filter.process_into_buffer(&from, &mut to, None).expect("buffers of the size it asked for");
        }
        self.waiting.drain(..chunks * chunk);
        let delay = self.delay.min(converted.len());
        self.delay -= delay;
        converted.drain(..delay);
        self.samples_out += converted.len() as u64;
        converted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{loudness, sine};

    fn convert(sound: &[f32], sample_rate: u32, block: usize) -> Vec<f32> {
        let mut resampler = Resampler::new(sample_rate);
        let mut converted = sound.chunks(block).flat_map(|block| resampler.push(block.to_vec())).collect::<Vec<_>>();
        converted.extend(resampler.finish());
        converted
    }

    #[test]
    fn a_tone_comes_out_in_place_at_every_rate_devices_have() {
        for sample_rate in [8_000, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000, 192_000] {
            let converted = convert(&sine(1000.0, sample_rate, 1.0), sample_rate, 512);
            assert_eq!(converted.len(), 16_000, "{sample_rate} Hz");
            let expected = sine(1000.0, SAMPLE_RATE, 1.0);
            let steepest = std::f32::consts::TAU * 1000.0 / SAMPLE_RATE as f32 * 0.5;
            let error = converted.iter().zip(&expected).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(error < steepest, "off by a sample at {sample_rate} Hz");
        }
    }

    #[test]
    fn block_sizes_make_no_difference() {
        let sound = sine(700.0, 44_100, 0.5);
        let whole = convert(&sound, 44_100, sound.len());
        for block in [1, 441, 1000] {
            assert_eq!(convert(&sound, 44_100, block), whole);
        }
    }

    #[test]
    fn speech_stays_and_what_16_khz_cannot_hold_is_filtered_out() {
        let heard = |frequency| loudness(&convert(&sine(frequency, 48_000, 1.0), 48_000, 512)[1000..15_000]);
        assert!(heard(7000.0) > 0.35);
        // It would otherwise come back as a false tone of 7 kHz.
        assert!(heard(9000.0) < 0.001);
    }

    #[test]
    fn a_single_sample_is_not_lost() {
        assert_eq!(convert(&[0.5], 48_000, 1).len(), 1);
        assert!(convert(&[], 48_000, 1).is_empty());
    }
}
