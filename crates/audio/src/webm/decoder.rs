use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::container::{Demuxer, Element};
use super::{Error, PACKET_SAMPLES, Result};
use crate::SAMPLE_RATE;

/// Samples in the longest packet Opus allows: 120 ms.
const MAX_PACKET_SAMPLES: usize = 6 * PACKET_SAMPLES;

/// A file and the index of its clusters, as it was when it was opened.
#[derive(Clone, Debug)]
pub struct AudioFile {
    path: PathBuf,
    clusters: Vec<Cluster>,
    last_packet: Option<LastPacket>,
}

/// Where a stretch of about 5 seconds starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cluster {
    pub position: u64,
    pub byte_offset: u64,
}

#[derive(Clone, Copy, Debug)]
struct LastPacket {
    position: u64,
    end_offset: u64,
}

impl AudioFile {
    /// Reads the whole file once. A tail cut off by a crash is ignored.
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(Error::Read)?;
        let mut elements = Demuxer::new(file, 0, u64::MAX);
        let mut index = Self { path: path.to_owned(), clusters: Vec::new(), last_packet: None };
        while let Some(element) = elements.next()? {
            match element {
                Element::Cluster(cluster) => index.clusters.push(cluster),
                Element::Packet { position, end_offset, .. } => {
                    index.last_packet = Some(LastPacket { position, end_offset });
                }
            }
        }
        if elements.has_track() { Ok(index) } else { Err(Error::Damaged) }
    }

    pub fn clusters(&self) -> &[Cluster] {
        &self.clusters
    }

    /// Whether it holds no sound at all.
    pub fn is_empty(&self) -> bool {
        self.last_packet.is_none()
    }

    /// Position after the last packet; 0 without one.
    pub fn end(&self) -> u64 {
        self.last_packet.map_or(0, |packet| packet.position + PACKET_SAMPLES as u64)
    }

    /// Offset of the first byte after the last packet.
    pub(super) fn end_offset(&self) -> u64 {
        self.last_packet.map_or(0, |packet| packet.end_offset)
    }

    /// Decodes from the start of the cluster that contains `position`.
    pub fn decode_from(&self, position: u64) -> Result<Decoder> {
        // Not a binary search: a session that began a little before the end of the
        // one before it makes positions step back.
        let later = self.clusters.iter().skip(1).take_while(|cluster| cluster.position <= position).count();
        let start = self.clusters.get(later).map_or(0, |cluster| cluster.byte_offset);
        let mut file = File::open(&self.path).map_err(Error::Read)?;
        file.seek(SeekFrom::Start(start)).map_err(Error::Read)?;
        Ok(Decoder {
            elements: Demuxer::new(file, start, self.end_offset()),
            opus: opus::Decoder::new(SAMPLE_RATE, opus::Channels::Mono).map_err(Error::Decode)?,
            next_packet: None,
        })
    }

    /// Removes the clusters that start at `position` or later: a session that must not
    /// have happened.
    pub fn cut_from(&mut self, position: u64) -> Result<()> {
        let Some(first) = self.clusters.iter().find(|cluster| cluster.position >= position) else { return Ok(()) };
        let file = OpenOptions::new().write(true).open(&self.path).map_err(Error::Write)?;
        file.set_len(first.byte_offset).map_err(Error::Write)?;
        *self = Self::open(&self.path)?;
        Ok(())
    }
}

/// Decoded sound and where on the timeline it belongs.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub position: u64,
    pub samples: Vec<f32>,
}

impl Block {
    /// Position after the last sample.
    pub fn end(&self) -> u64 {
        self.position + self.samples.len() as u64
    }
}

/// Decodes a file step by step, so that a long recording never sits in memory whole.
pub struct Decoder {
    elements: Demuxer,
    opus: opus::Decoder,
    /// Read already, but on its own after a jump in the timeline.
    next_packet: Option<(u64, Vec<u8>)>,
}

impl Decoder {
    /// Decodes packets until there are at least `samples`, or fewer if the timeline
    /// jumps between two sessions or the file ends. `None` after its end.
    pub fn next_block(&mut self, samples: usize) -> Result<Option<Block>> {
        let mut block: Option<Block> = None;
        while block.as_ref().is_none_or(|block| block.samples.len() < samples) {
            let Some((position, packet)) = self.read_packet()? else { break };
            let block = match &mut block {
                Some(block) if block.end() != position => {
                    self.next_packet = Some((position, packet));
                    break;
                }
                Some(block) => block,
                None => block.insert(Block { position, samples: Vec::new() }),
            };
            self.decode(&packet, &mut block.samples)?;
        }
        Ok(block)
    }

    fn read_packet(&mut self) -> Result<Option<(u64, Vec<u8>)>> {
        if let Some(packet) = self.next_packet.take() {
            return Ok(Some(packet));
        }
        while let Some(element) = self.elements.next()? {
            if let Element::Packet { position, data, .. } = element {
                return Ok(Some((position, data)));
            }
        }
        Ok(None)
    }

    fn decode(&mut self, packet: &[u8], samples: &mut Vec<f32>) -> Result<()> {
        let start = samples.len();
        samples.resize(start + MAX_PACKET_SAMPLES, 0.0);
        let decoded = self.opus.decode_float(packet, &mut samples[start..], false).map_err(Error::Decode)?;
        samples.truncate(start + decoded);
        Ok(())
    }
}
