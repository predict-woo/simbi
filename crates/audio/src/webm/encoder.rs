use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::Path;

use super::container::Muxer;
use super::{AudioFile, CLUSTER_SAMPLES, Error, PACKET_SAMPLES, Result, SAMPLES_PER_MS};
use crate::SAMPLE_RATE;

const BITS_PER_SECOND: i32 = 24_000;

/// Largest packet the encoder may produce, the size libopus recommends.
const MAX_PACKET_BYTES: usize = 4000;

/// How far a file may be off from the note's records: a crash can leave the two one
/// cluster apart.
const TOLERANCE: u64 = CLUSTER_SAMPLES + PACKET_SAMPLES as u64;

/// A file this small holds the header and at most a fraction of a second of sound.
const HEADER_BYTES: u64 = 1024;

/// Writes one session of a recording. Everything encoded so far is in the file after
/// every call.
pub struct Encoder {
    opus: opus::Encoder,
    muxer: Muxer,
    /// Samples of the next packet.
    pending: Vec<f32>,
    position: u64,
    created_file: bool,
}

impl Encoder {
    /// A new file, replacing what is there, whose first sample is at 0.
    pub fn create(path: &Path) -> Result<Self> {
        Self::create_at(path, 0)
    }

    /// Opens a note's audio for a session that starts at `position`. Whatever a crash
    /// left half written at the end is cut off first. If the file is gone, a new one
    /// starts at `position`, so that old timestamps stay valid.
    ///
    /// A file that may hold sound is never replaced, even if none of it can be read.
    pub fn resume(path: &Path, position: u64) -> Result<Self> {
        let size = match fs::metadata(path) {
            Ok(file) => file.len(),
            Err(error) if error.kind() == ErrorKind::NotFound => return Self::create_at(path, position),
            Err(error) => return Err(Error::Read(error)),
        };
        let existing = match AudioFile::open(path) {
            Ok(file) => file,
            // The first session never got to its first packet.
            Err(Error::Damaged) if position == 0 && size <= HEADER_BYTES => return Self::create_at(path, position),
            Err(error) => return Err(error),
        };
        if existing.is_empty() {
            return if size <= HEADER_BYTES { Self::create_at(path, position) } else { Err(Error::Damaged) };
        }
        if position == 0 || existing.end().abs_diff(position) > TOLERANCE {
            return Err(Error::TimelineMismatch);
        }
        let file = OpenOptions::new().append(true).open(path).map_err(Error::Write)?;
        // Nothing behind half a packet could be read back.
        file.set_len(existing.end_offset()).map_err(Error::Write)?;
        Self::new(Muxer::append(file)?, new_opus()?, position, false)
    }

    fn create_at(path: &Path, position: u64) -> Result<Self> {
        let mut opus = new_opus()?;
        let look_ahead = opus.get_lookahead().map_err(Error::Encode)?;
        let file = File::create(path).map_err(Error::Write)?;
        Self::new(Muxer::create(file, look_ahead.unsigned_abs())?, opus, position, true)
    }

    fn new(mut muxer: Muxer, opus: opus::Encoder, position: u64, created_file: bool) -> Result<Self> {
        muxer.flush()?;
        // The file can only say it in milliseconds.
        let position = position - position % SAMPLES_PER_MS;
        Ok(Self { opus, muxer, pending: Vec::with_capacity(PACKET_SAMPLES), position, created_file })
    }

    /// Whether this session made the file, instead of adding to one.
    pub fn created_file(&self) -> bool {
        self.created_file
    }

    /// Position of the next packet: what was written, without up to 20 ms still
    /// waiting to fill one.
    pub fn position(&self) -> u64 {
        self.position
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        self.pending.extend_from_slice(samples);
        let pending = std::mem::take(&mut self.pending);
        let (packets, rest) = pending.as_chunks::<PACKET_SAMPLES>();
        for packet in packets {
            self.push(packet)?;
        }
        self.pending.extend_from_slice(rest);
        self.muxer.flush()
    }

    /// Fills up the last packet with silence, writes it and returns the final position.
    pub fn finish(mut self) -> Result<u64> {
        if !self.pending.is_empty() {
            self.write(&vec![0.0; PACKET_SAMPLES - self.pending.len()])?;
        }
        Ok(self.position)
    }

    fn push(&mut self, samples: &[f32; PACKET_SAMPLES]) -> Result<()> {
        let mut packet = [0; MAX_PACKET_BYTES];
        let length = self.opus.encode_float(samples, &mut packet).map_err(Error::Encode)?;
        self.muxer.push(self.position, &packet[..length])?;
        self.position += PACKET_SAMPLES as u64;
        Ok(())
    }
}

/// Writes `samples` as a file of their own, for an upload.
pub fn write_clip(path: &Path, samples: &[f32]) -> Result<()> {
    let mut encoder = Encoder::create(path)?;
    encoder.write(samples)?;
    encoder.finish()?;
    Ok(())
}

fn new_opus() -> Result<opus::Encoder> {
    let configure = || {
        let mut opus = opus::Encoder::new(SAMPLE_RATE, opus::Channels::Mono, opus::Application::Audio)?;
        opus.set_bitrate(opus::Bitrate::Bits(BITS_PER_SECOND))?;
        opus.set_vbr(true)?;
        Ok(opus)
    };
    configure().map_err(Error::Encode)
}
