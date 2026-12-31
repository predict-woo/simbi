//! From a device's callback to the recording. The callback runs on a real-time thread:
//! it must never wait, not even for memory, or every app's sound stutters.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::{Format, Input, InputStatus};

/// Room for sound while nobody reads, because the Mac is very busy.
const SECONDS: usize = 4;

/// Two ends of a buffer for the sound of one device.
pub(super) fn buffer(format: Format) -> (CallbackWriter, CallbackReader) {
    let channels = usize::from(format.channels);
    let (producer, consumer) = rtrb::RingBuffer::new(format.sample_rate as usize * channels * SECONDS);
    let shared = Arc::new(Shared::default());
    let writer = CallbackWriter { samples: producer, channels, shared: shared.clone() };
    (writer, CallbackReader { samples: consumer, format, shared })
}

#[derive(Debug, Default)]
struct Shared {
    ended: AtomicBool,
    /// Samples that didn't fit.
    lost: AtomicUsize,
}

pub(super) struct CallbackWriter {
    samples: rtrb::Producer<f32>,
    channels: usize,
    shared: Arc<Shared>,
}

impl CallbackWriter {
    /// Takes what fits. Never blocks or allocates.
    pub(super) fn write(&mut self, sound: &[f32]) {
        let room = self.samples.slots();
        let fitting = sound.len().min(room - room % self.channels);
        let (_, rest) = self.samples.push_partial_slice(&sound[..fitting]);
        debug_assert!(rest.is_empty());
        if fitting < sound.len() {
            self.shared.lost.fetch_add(sound.len() - fitting, Ordering::Relaxed);
        }
    }

    /// Same for sound that comes in one buffer with all channels, or one for each.
    pub(super) fn write_buffers<'a>(&mut self, mut buffers: impl ExactSizeIterator<Item = &'a [f32]> + Clone) {
        if buffers.len() == 1 {
            return self.write(buffers.next().unwrap_or_default());
        }
        if buffers.len() != self.channels {
            return;
        }
        let frames = buffers.clone().map(<[f32]>::len).min().unwrap_or(0);
        let fitting = frames.min(self.samples.slots() / self.channels);
        for frame in 0..fitting {
            for buffer in buffers.clone() {
                _ = self.samples.push(buffer[frame]);
            }
        }
        self.shared.lost.fetch_add((frames - fitting) * self.channels, Ordering::Relaxed);
    }

    pub(super) fn end_signal(&self) -> EndSignal {
        EndSignal(self.shared.clone())
    }
}

/// Ends an input from any thread: its device changed or is gone.
#[derive(Clone, Debug)]
pub(super) struct EndSignal(Arc<Shared>);

impl EndSignal {
    pub(super) fn send(&self) {
        self.0.ended.store(true, Ordering::Release);
    }
}

pub(super) struct CallbackReader {
    samples: rtrb::Consumer<f32>,
    format: Format,
    shared: Arc<Shared>,
}

impl Input for CallbackReader {
    fn format(&self) -> Format {
        self.format
    }

    fn read(&mut self, sound: &mut Vec<f32>) -> InputStatus {
        // Looked at first, so that everything written before the end is still read.
        let ended = self.shared.ended.load(Ordering::Acquire);
        let chunk = self.samples.read_chunk(self.samples.slots()).expect("that many are there");
        let (first, second) = chunk.as_slices();
        sound.extend_from_slice(first);
        sound.extend_from_slice(second);
        chunk.commit_all();
        // Silence in their place keeps the timeline right.
        let lost = self.shared.lost.swap(0, Ordering::Relaxed);
        if lost > 0 {
            tracing::warn!(lost, "sound came in faster than it was read");
            sound.resize(sound.len() + lost, 0.0);
        }
        if ended { InputStatus::Ended } else { InputStatus::Open }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEREO: Format = Format { sample_rate: 100, channels: 2 };

    fn read(reader: &mut CallbackReader) -> (Vec<f32>, InputStatus) {
        let mut sound = Vec::new();
        let status = reader.read(&mut sound);
        (sound, status)
    }

    #[test]
    fn sound_comes_out_in_order() {
        let (mut writer, mut reader) = buffer(STEREO);
        assert_eq!(read(&mut reader), (vec![], InputStatus::Open));
        for round in 0..100 {
            let block = (0..64).map(|i| (round * 64 + i) as f32).collect::<Vec<_>>();
            writer.write(&block[..30]);
            writer.write(&block[30..]);
            assert_eq!(read(&mut reader), (block, InputStatus::Open));
        }
    }

    #[test]
    fn sound_that_does_not_fit_becomes_silence_of_the_same_length() {
        let (mut writer, mut reader) = buffer(STEREO);
        let room = 100 * 2 * SECONDS;
        writer.write(&vec![0.5; room - 2]);
        writer.write(&[0.5; 10]);
        let (sound, _) = read(&mut reader);
        assert_eq!(sound.len(), room + 8);
        assert_eq!((sound[room - 1], sound[room]), (0.5, 0.0));
        writer.write(&[0.25; 2]);
        assert_eq!(read(&mut reader).0, [0.25; 2]);
    }

    #[test]
    fn one_buffer_per_channel_is_as_good_as_one_for_all() {
        let (mut writer, mut reader) = buffer(STEREO);
        let (left, right) = ([1.0, 2.0, 3.0], [-1.0, -2.0, -3.0]);
        writer.write_buffers([&left[..], &right].into_iter());
        writer.write_buffers([&[4.0, -4.0][..]].into_iter());
        assert_eq!(read(&mut reader).0, [1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0]);

        let room = 100 * SECONDS;
        writer.write_buffers([&vec![0.5; room + 1][..], &vec![0.5; room + 1]].into_iter());
        let (sound, _) = read(&mut reader);
        assert_eq!((sound.len(), sound[2 * room - 1], sound[2 * room]), (2 * room + 2, 0.5, 0.0));
    }

    #[test]
    fn what_was_written_before_the_end_is_still_read() {
        let (mut writer, mut reader) = buffer(STEREO);
        writer.write(&[0.5; 4]);
        writer.end_signal().send();
        assert_eq!(read(&mut reader), (vec![0.5; 4], InputStatus::Ended));
    }
}
