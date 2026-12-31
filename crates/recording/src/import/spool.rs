use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;

const SAMPLE_BYTES: usize = size_of::<f32>();

/// Decoded audio on its way, in a file without a name that is gone with the import. An
/// hour takes 230 MB, too much to keep in memory.
pub(super) struct Spool {
    file: BufWriter<File>,
    samples: usize,
}

impl Spool {
    pub fn new() -> io::Result<Self> {
        Ok(Self { file: BufWriter::new(tempfile::tempfile()?), samples: 0 })
    }

    /// How many samples it has.
    pub fn len(&self) -> usize {
        self.samples
    }

    pub fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        for sample in samples {
            self.file.write_all(&sample.to_ne_bytes())?;
        }
        self.samples += samples.len();
        Ok(())
    }

    /// Reads a part of it again. Nothing can be written after that.
    pub fn read(&mut self, samples: Range<usize>) -> io::Result<Vec<f32>> {
        self.file.flush()?;
        let mut bytes = vec![0; samples.len() * SAMPLE_BYTES];
        let file = self.file.get_mut();
        file.seek(SeekFrom::Start((samples.start * SAMPLE_BYTES) as u64))?;
        file.read_exact(&mut bytes)?;
        let (bytes, _) = bytes.as_chunks::<SAMPLE_BYTES>();
        Ok(bytes.iter().copied().map(f32::from_ne_bytes).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_part_can_be_read_again() {
        let mut spool = Spool::new().unwrap();
        let samples: Vec<_> = (0..50_000).map(|sample| sample as f32).collect();
        samples.chunks(7_000).for_each(|block| spool.write(block).unwrap());
        assert_eq!(spool.len(), 50_000);
        assert_eq!(spool.read(40_000..50_000).unwrap(), samples[40_000..]);
        assert_eq!(spool.read(3..5).unwrap(), [3.0, 4.0]);
        assert!(spool.read(49_999..50_001).is_err());
    }
}
