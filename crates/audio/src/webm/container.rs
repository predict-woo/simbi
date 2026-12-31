//! The WebM elements Simbi's files are made of.

use std::fs::File;
use std::io::{Read, Take, Write};

use webm_iterable::errors::{TagIteratorError, TagWriterError};
use webm_iterable::matroska_spec::{Master, MatroskaSpec as Tag, SimpleBlock};
use webm_iterable::{WebmIterator, WebmWriter, WriteOptions};

use super::{CLUSTER_SAMPLES, Error, Result, SAMPLES_PER_MS};
use crate::SAMPLE_RATE;

const TRACK: u64 = 1;

/// WebM asks for Opus's own output rate here, whatever the input was.
const OPUS_RATE: u32 = 48_000;

/// Audio a player decodes before a seek target: 80 ms, as WebM demands for Opus.
const SEEK_PRE_ROLL_NS: u64 = 80_000_000;

/// Appends packets to a file, starting clusters as needed.
pub(super) struct Muxer {
    file: File,
    /// Its destination only holds the bytes until they go to `file`.
    tags: WebmWriter<Vec<u8>>,
    /// Start of the open cluster.
    cluster: Option<u64>,
}

impl Muxer {
    /// Starts a new file. `look_ahead` is the encoder's delay in samples.
    pub(super) fn create(file: File, look_ahead: u32) -> Result<Self> {
        let mut muxer = Self { file, tags: WebmWriter::new(Vec::new()), cluster: None };
        muxer.write_header(look_ahead)?;
        Ok(muxer)
    }

    /// Goes on with a file whose last element is complete.
    pub(super) fn append(file: File) -> Result<Self> {
        // The file has its header. The writer has to see one too, to know where it is.
        let mut muxer = Self::create(file, 0)?;
        muxer.tags.get_mut().clear();
        Ok(muxer)
    }

    /// Adds a packet. It is in the file after [`Muxer::flush`].
    pub(super) fn push(&mut self, position: u64, packet: &[u8]) -> Result<()> {
        let cluster = match self.cluster {
            Some(start) if position - start < CLUSTER_SAMPLES => start,
            _ => self.start_cluster(position)?,
        };
        let since = i16::try_from((position - cluster) / SAMPLES_PER_MS).expect("a cluster lasts 5 seconds");
        self.write(&SimpleBlock::new_uncheked(packet, TRACK, since, false, None, false, true).into())
    }

    pub(super) fn flush(&mut self) -> Result<()> {
        let written = self.file.write_all(self.tags.get_ref());
        self.tags.get_mut().clear();
        written.map_err(Error::Write)
    }

    fn start_cluster(&mut self, position: u64) -> Result<u64> {
        if self.cluster.is_some() {
            self.write(&Tag::Cluster(Master::End))?;
        }
        self.open(&Tag::Cluster(Master::Start))?;
        self.write(&Tag::Timestamp(position / SAMPLES_PER_MS))?;
        self.cluster = Some(position);
        Ok(position)
    }

    fn write_header(&mut self, look_ahead: u32) -> Result<()> {
        let pre_skip = look_ahead * (OPUS_RATE / SAMPLE_RATE);
        self.write(&Tag::Ebml(Master::Full(vec![
            Tag::EbmlVersion(1),
            Tag::EbmlReadVersion(1),
            Tag::EbmlMaxIdLength(4),
            Tag::EbmlMaxSizeLength(8),
            Tag::DocType("webm".into()),
            Tag::DocTypeVersion(4),
            Tag::DocTypeReadVersion(2),
        ])))?;
        self.open(&Tag::Segment(Master::Start))?;
        self.write(&Tag::Info(Master::Full(vec![
            Tag::TimestampScale(1_000_000),
            Tag::MuxingApp("Simbi".into()),
            Tag::WritingApp("Simbi".into()),
        ])))?;
        self.write(&Tag::Tracks(Master::Full(vec![Tag::TrackEntry(Master::Full(vec![
            Tag::TrackNumber(TRACK),
            Tag::TrackUID(TRACK),
            Tag::TrackType(2),
            Tag::CodecID("A_OPUS".into()),
            Tag::CodecPrivate(opus_head(pre_skip).to_vec()),
            Tag::CodecDelay(u64::from(pre_skip) * 1_000_000_000 / u64::from(OPUS_RATE)),
            Tag::SeekPreRoll(SEEK_PRE_ROLL_NS),
            Tag::Audio(Master::Full(vec![Tag::SamplingFrequency(OPUS_RATE.into()), Tag::Channels(1)])),
        ]))])))
    }

    /// Starts an element that lasts until the next one of its kind, or the file's end.
    fn open(&mut self, tag: &Tag) -> Result<()> {
        self.tags.write_advanced(tag, WriteOptions::is_unknown_sized_element()).map_err(unwritable)
    }

    fn write(&mut self, tag: &Tag) -> Result<()> {
        self.tags.write(tag).map_err(unwritable)
    }
}

fn unwritable(error: TagWriterError) -> Error {
    Error::Write(std::io::Error::other(error))
}

/// The codec's own header for mono sound
/// (<https://datatracker.ietf.org/doc/html/rfc7845#section-5.1>).
fn opus_head(pre_skip: u32) -> [u8; 19] {
    let mut head = *b"OpusHead\x01\x01\0\0\0\0\0\0\0\0\0";
    head[10..12].copy_from_slice(&(pre_skip as u16).to_le_bytes());
    head[12..16].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    head
}

/// What matters in a file, in order. Ends at its end, or where it can't be understood.
pub(super) struct Demuxer {
    tags: WebmIterator<Take<File>>,
    /// Where in the file reading began.
    first_byte: u64,
    has_track: bool,
    cluster: Option<super::Cluster>,
}

pub(super) enum Element {
    Cluster(super::Cluster),
    Packet {
        position: u64,
        data: Vec<u8>,
        /// Offset of the first byte after it.
        end_offset: u64,
    },
}

impl Demuxer {
    /// Reads from where `file` stands, `first_byte`, which is the start of the file or
    /// of a cluster. Stops at `end`.
    pub(super) fn new(file: File, first_byte: u64, end: u64) -> Self {
        let tags = WebmIterator::new(file.take(end.saturating_sub(first_byte)), &[]);
        Self { tags, first_byte, has_track: false, cluster: None }
    }

    /// Whether the file's header has been read whole.
    pub(super) fn has_track(&self) -> bool {
        self.has_track
    }

    pub(super) fn next(&mut self) -> Result<Option<Element>> {
        loop {
            let tag = match self.tags.next() {
                None => return Ok(None),
                Some(Ok(tag)) => tag,
                Some(Err(TagIteratorError::ReadError { source })) => return Err(Error::Read(source)),
                // Half an element, left by a crash or a full disk, or no WebM at all.
                Some(Err(_)) => return Ok(None),
            };
            let offset = self.first_byte + self.tags.last_emitted_tag_offset() as u64;
            match tag {
                Tag::Tracks(Master::End) => self.has_track = true,
                Tag::Cluster(Master::Start) => {
                    self.cluster = Some(super::Cluster { position: 0, byte_offset: offset });
                }
                Tag::Timestamp(milliseconds) => {
                    let Some(cluster) = &mut self.cluster else { continue };
                    cluster.position = milliseconds.saturating_mul(SAMPLES_PER_MS);
                    return Ok(Some(Element::Cluster(*cluster)));
                }
                Tag::SimpleBlock(mut block) => {
                    let (Some(cluster), Some(since)) = (self.cluster, time_in_cluster(&block)) else { continue };
                    let position = cluster.position.saturating_add_signed(i64::from(since) * SAMPLES_PER_MS as i64);
                    let end_offset = offset + element_length(block.len());
                    block.drain(..BLOCK_HEADER);
                    return Ok(Some(Element::Packet { position, data: block, end_offset }));
                }
                _ => {}
            }
        }
    }
}

/// Track, time and flags, before a block's packet. Simbi puts one packet in each.
const BLOCK_HEADER: usize = 4;

/// When a block starts, in milliseconds. `None` for another track.
fn time_in_cluster(block: &[u8]) -> Option<i16> {
    match *block {
        [track, high, low, _flags, ..] if u64::from(track) == 0x80 | TRACK => Some(i16::from_be_bytes([high, low])),
        _ => None,
    }
}

/// Bytes a block takes up in the file: a one-byte id, its length, and the content.
/// The length is written in 7 bits per byte, all ones being reserved.
fn element_length(content: usize) -> u64 {
    let length_bytes = (1..=8).find(|bytes| (content as u64) < (1 << (7 * bytes)) - 1).unwrap_or(8);
    1 + length_bytes + content as u64
}
