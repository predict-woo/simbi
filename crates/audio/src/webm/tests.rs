use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use super::*;
use crate::testing::{loudness, tone};

const SECOND: u64 = SAMPLE_RATE as u64;

/// 6 s of a 440 Hz tone and, in a second session, 2 s of 880 Hz, both at half volume.
/// Written by Simbi's Swift app, whose notes have to keep working.
const SWIFT_FILE: &[u8] = include_bytes!("fixtures/swift-app-two-sessions.webm");

struct Folder(TempDir);

impl Folder {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn audio(&self) -> PathBuf {
        self.0.path().join("audio.webm")
    }
}

fn decode(file: &AudioFile, position: u64) -> Vec<Block> {
    let mut decoder = file.decode_from(position).unwrap();
    std::iter::from_fn(|| decoder.next_block(usize::MAX).unwrap()).collect()
}

fn record(mut encoder: Encoder, samples: &[f32]) -> u64 {
    encoder.write(samples).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn two_sessions_read_back_as_one_recording() {
    let folder = Folder::new();
    let path = folder.audio();
    assert_eq!(record(Encoder::create(&path).unwrap(), &tone(3.0)), 3 * SECOND);
    let end = AudioFile::open(&path).unwrap().end();
    assert_eq!(end, 3 * SECOND);
    let second = Encoder::resume(&path, end).unwrap();
    assert!(!second.created_file());
    assert_eq!(record(second, &tone(2.0)), 5 * SECOND);

    let blocks = decode(&AudioFile::open(&path).unwrap(), 0);
    let [Block { position: 0, samples }] = &blocks[..] else { panic!("one block from the start: {}", blocks.len()) };
    assert_eq!(samples.len() as u64, 5 * SECOND);
    assert!(loudness(&samples[samples.len() - 16_000..]) > 0.3);
}

#[test]
fn a_block_of_any_size_is_written_whole() {
    let folder = Folder::new();
    let path = folder.audio();
    let sound = tone(1.01);
    let mut encoder = Encoder::create(&path).unwrap();
    for block in sound.chunks(77) {
        encoder.write(block).unwrap();
    }
    // Padded to whole packets of 20 ms.
    assert_eq!(encoder.finish().unwrap(), 51 * 320);
    let in_pieces = fs::read(&path).unwrap();
    write_clip(&path, &sound).unwrap();
    assert_eq!(fs::read(&path).unwrap(), in_pieces);
}

#[test]
fn decoding_starts_at_the_cluster_with_the_position() {
    let folder = Folder::new();
    let path = folder.audio();
    write_clip(&path, &tone(12.0)).unwrap();
    let file = AudioFile::open(&path).unwrap();
    let positions = file.clusters().iter().map(|cluster| cluster.position).collect::<Vec<_>>();
    assert_eq!(positions, [0, 5 * SECOND, 10 * SECOND]);
    assert!(file.clusters().is_sorted_by_key(|cluster| cluster.byte_offset));

    let blocks = decode(&file, 7 * SECOND);
    assert_eq!((blocks[0].position, blocks[0].end()), (5 * SECOND, 12 * SECOND));
    assert_eq!(decode(&file, 0)[0].position, 0);
    assert_eq!(decode(&file, u64::MAX)[0].position, 10 * SECOND);
}

#[test]
fn decoding_in_steps_gives_the_same_sound() {
    let folder = Folder::new();
    write_clip(&folder.audio(), &tone(3.0)).unwrap();
    let file = AudioFile::open(&folder.audio()).unwrap();
    let mut decoder = file.decode_from(0).unwrap();
    let mut stepwise = Vec::new();
    while let Some(block) = decoder.next_block(1000).unwrap() {
        assert_eq!(block.position, stepwise.len() as u64);
        assert!(block.samples.len() < 1000 + PACKET_SAMPLES);
        stepwise.extend(block.samples);
    }
    assert_eq!(stepwise, decode(&file, 0)[0].samples);
}

#[test]
fn everything_written_is_in_the_file_while_the_recording_runs() {
    let folder = Folder::new();
    let mut encoder = Encoder::create(&folder.audio()).unwrap();
    encoder.write(&tone(2.0)).unwrap();
    let file = AudioFile::open(&folder.audio()).unwrap();
    assert_eq!((file.end(), encoder.position()), (2 * SECOND, 2 * SECOND));
    assert_eq!(decode(&file, 0)[0].samples.len(), 32_000);
}

#[test]
fn a_recording_goes_on_after_a_crash_wherever_the_crash_cut_the_file() {
    let folder = Folder::new();
    let path = folder.audio();
    let mut crashed = Encoder::create(&path).unwrap();
    crashed.write(&tone(5.0)).unwrap();
    let first_cluster = fs::read(&path).unwrap().len();
    crashed.write(&tone(0.1)).unwrap();
    let whole = fs::read(&path).unwrap();

    for size in first_cluster - 60..=whole.len() {
        fs::write(&path, &whole[..size]).unwrap();
        let recovered = AudioFile::open(&path).unwrap().end();
        assert!(recovered >= 5 * SECOND - 320, "file cut at {size} bytes");

        record(Encoder::resume(&path, recovered).unwrap(), &tone(1.0));
        let file = AudioFile::open(&path).unwrap();
        assert_eq!(file.end(), recovered + SECOND, "file cut at {size} bytes");
        let blocks = decode(&file, recovered);
        assert_eq!((blocks[0].position, blocks[0].samples.len()), (recovered, 16_000), "file cut at {size} bytes");
    }
}

#[test]
fn no_cut_or_flipped_byte_makes_reading_panic() {
    let folder = Folder::new();
    let path = folder.audio();
    write_clip(&path, &tone(0.2)).unwrap();
    let whole = fs::read(&path).unwrap();
    let read = |bytes: &[u8]| {
        fs::write(&path, bytes).unwrap();
        let Ok(file) = AudioFile::open(&path) else { return };
        let mut decoder = file.decode_from(0).unwrap();
        while let Ok(Some(_)) = decoder.next_block(1000) {}
    };
    for size in 0..whole.len() {
        read(&whole[..size]);
    }
    for index in 0..whole.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut damaged = whole.clone();
            damaged[index] ^= flip;
            read(&damaged);
        }
    }
}

#[test]
fn a_note_whose_audio_was_deleted_keeps_its_timeline() {
    let folder = Folder::new();
    let encoder = Encoder::resume(&folder.audio(), 60 * SECOND).unwrap();
    assert!(encoder.created_file());
    assert_eq!(record(encoder, &tone(2.0)), 62 * SECOND);
    assert_eq!(decode(&AudioFile::open(&folder.audio()).unwrap(), 0)[0].position, 60 * SECOND);
}

#[test]
fn a_file_without_any_sound_is_started_over() {
    let folder = Folder::new();
    Encoder::create(&folder.audio()).unwrap().finish().unwrap();
    assert!(AudioFile::open(&folder.audio()).unwrap().is_empty());
    let encoder = Encoder::resume(&folder.audio(), 60 * SECOND).unwrap();
    assert!(encoder.created_file());
    record(encoder, &tone(1.0));
    assert_eq!(AudioFile::open(&folder.audio()).unwrap().end(), 61 * SECOND);
}

#[test]
fn a_file_that_does_not_belong_to_the_timeline_is_left_alone() {
    let folder = Folder::new();
    write_clip(&folder.audio(), &tone(6.0)).unwrap();
    let before = fs::read(folder.audio()).unwrap();
    // Also when the note's records say that nothing was recorded, because they are lost.
    for position in [0, 60 * SECOND] {
        assert!(matches!(Encoder::resume(&folder.audio(), position), Err(Error::TimelineMismatch)));
    }
    assert_eq!(fs::read(folder.audio()).unwrap(), before);
}

#[test]
fn a_damaged_file_is_only_replaced_when_nothing_was_recorded() {
    let folder = Folder::new();
    fs::write(folder.audio(), "not a recording").unwrap();
    assert!(matches!(Encoder::resume(&folder.audio(), SECOND), Err(Error::Damaged)));
    assert_eq!(fs::read(folder.audio()).unwrap(), b"not a recording");
    assert!(Encoder::resume(&folder.audio(), 0).unwrap().created_file());
}

#[test]
fn a_long_file_is_never_replaced_even_if_none_of_it_can_be_read() {
    let folder = Folder::new();
    let path = folder.audio();
    write_clip(&path, &tone(60.0)).unwrap();
    let whole = fs::read(&path).unwrap();
    let first_cluster = AudioFile::open(&path).unwrap().clusters()[0].byte_offset as usize;
    for damaged in [0, first_cluster] {
        let mut bytes = whole.clone();
        bytes[damaged..damaged + 8].fill(0);
        fs::write(&path, &bytes).unwrap();
        for position in [0, 60 * SECOND] {
            assert!(Encoder::resume(&path, position).is_err(), "damaged at {damaged}, resumed at {position}");
            assert!(fs::read(&path).unwrap() == bytes);
        }
    }
}

#[test]
fn a_session_that_must_not_have_happened_is_cut_off() {
    let folder = Folder::new();
    let path = folder.audio();
    write_clip(&path, &tone(7.0)).unwrap();
    let before = fs::read(&path).unwrap();
    record(Encoder::resume(&path, 7 * SECOND).unwrap(), &tone(6.0));
    let mut file = AudioFile::open(&path).unwrap();
    file.cut_from(7 * SECOND).unwrap();
    assert_eq!(file.end(), 7 * SECOND);
    assert_eq!(fs::read(&path).unwrap(), before);
    file.cut_from(7 * SECOND).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn a_jump_in_the_timeline_starts_a_new_block() {
    let folder = Folder::new();
    let path = folder.audio();
    write_clip(&path, &tone(1.0)).unwrap();
    record(Encoder::resume(&path, 3 * SECOND).unwrap(), &tone(1.0));
    let blocks = decode(&AudioFile::open(&path).unwrap(), 0);
    let spans = blocks.iter().map(|block| (block.position, block.end())).collect::<Vec<_>>();
    assert_eq!(spans, [(0, SECOND), (3 * SECOND, 4 * SECOND)]);
}

#[test]
fn a_recording_of_the_swift_app_reads_and_goes_on() {
    let folder = Folder::new();
    let path = folder.audio();
    fs::write(&path, SWIFT_FILE).unwrap();
    let file = AudioFile::open(&path).unwrap();
    let positions = file.clusters().iter().map(|cluster| cluster.position).collect::<Vec<_>>();
    assert_eq!(positions, [0, 5 * SECOND, 6 * SECOND]);
    assert_eq!(file.end(), 8 * SECOND);
    let sound = &decode(&file, 0)[0].samples;
    assert_eq!(sound.len(), 8 * 16_000);
    assert!(sound[1000..].chunks(16_000).all(|second| (0.3..0.4).contains(&loudness(second))));

    record(Encoder::resume(&path, 8 * SECOND).unwrap(), &tone(1.0));
    assert!(fs::read(&path).unwrap().starts_with(SWIFT_FILE));
    let file = AudioFile::open(&path).unwrap();
    assert_eq!(file.end(), 9 * SECOND);
    // Nothing but the new cluster follows.
    assert_eq!(file.clusters().last().unwrap().byte_offset, SWIFT_FILE.len() as u64);

    // Also after a crash of the Swift app.
    fs::write(&path, &SWIFT_FILE[..SWIFT_FILE.len() - 5]).unwrap();
    let recovered = AudioFile::open(&path).unwrap().end();
    assert_eq!(recovered, 8 * SECOND - 320);
    record(Encoder::resume(&path, recovered).unwrap(), &tone(1.0));
    assert_eq!(decode(&AudioFile::open(&path).unwrap(), 0).last().unwrap().end(), recovered + SECOND);
}
