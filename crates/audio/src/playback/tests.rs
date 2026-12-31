use std::path::PathBuf;
use std::time::Instant;

use tempfile::TempDir;

use super::*;
use crate::testing::{loudness, tone};
use crate::webm::{Encoder, write_clip};

/// A playback whose engine only computes what would be heard.
struct Silent {
    playback: Playback,
    _folder: TempDir,
}

fn silent(write: impl FnOnce(&PathBuf)) -> Silent {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("audio.webm");
    write(&path);
    Silent { playback: Playback::open_with(&path, Output::Offline).unwrap(), _folder: folder }
}

/// Renders like a device would, but 50 times as fast, until `done`. That leaves the
/// thread that decodes enough time to keep ahead.
fn render_until(playback: &Playback, mut done: impl FnMut(&[f32]) -> bool) {
    let started = Instant::now();
    while !done(&playback.engine.render(1600)) {
        assert!(started.elapsed() < Duration::from_secs(10), "it doesn't get there");
        thread::sleep(Duration::from_millis(2));
    }
}

fn is_tone(sound: &[f32]) -> bool {
    loudness(sound) > 0.2
}

#[test]
fn a_recording_is_heard_from_the_middle_to_its_end() {
    let mut silent = silent(|path| write_clip(path, &tone(8.0)).unwrap());
    let playback = &mut silent.playback;
    assert_eq!(playback.duration(), Duration::from_secs(8));
    let playing = playback.is_playing();
    playback.play_from(Duration::from_secs(1)).unwrap();
    assert!(*playing.borrow());
    render_until(playback, is_tone);
    let position = playback.position();
    assert!(position >= Duration::from_secs(1) && position < Duration::from_secs(8));

    let mut heard = 0;
    render_until(playback, |sound| {
        heard += sound.iter().filter(|sample| sample.abs() > 0.001).count();
        !*playing.borrow()
    });
    // More than the four seconds that are handed over ahead.
    assert!(heard > 6 * 16_000, "{heard} samples");
    assert_eq!(playback.position(), playback.duration());
}

#[test]
fn muted_it_plays_on_without_a_sound() {
    let mut silent = silent(|path| write_clip(path, &tone(3.0)).unwrap());
    let playback = &mut silent.playback;
    playback.mute();
    playback.play_from(Duration::ZERO).unwrap();
    render_until(playback, |sound| {
        assert_eq!(loudness(sound), 0.0);
        playback.position() > Duration::from_secs(1)
    });
}

#[test]
fn a_pause_keeps_the_position() {
    let mut silent = silent(|path| write_clip(path, &tone(3.0)).unwrap());
    let playback = &mut silent.playback;
    assert_eq!(playback.position(), Duration::ZERO);
    playback.play_from(Duration::ZERO).unwrap();
    render_until(playback, is_tone);
    render_until(playback, |_| playback.position() > Duration::from_secs(1));
    playback.pause();
    let position = playback.position();
    assert!(position > Duration::from_secs(1));
    assert!(!*playback.is_playing().borrow());
    playback.pause();
    assert_eq!(playback.position(), position);
    playback.play_from(position).unwrap();
    render_until(playback, is_tone);
    assert!(playback.position() >= position);
}

#[test]
fn jumping_around_quickly_ends_up_at_the_last_position() {
    let mut silent = silent(|path| write_clip(path, &tone(3.0)).unwrap());
    let playback = &mut silent.playback;
    for step in 0..50 {
        playback.play_from(Duration::from_secs(step % 3)).unwrap();
    }
    playback.play_from(Duration::from_millis(2500)).unwrap();
    assert!(*playback.is_playing().borrow());
    assert_eq!(playback.position(), Duration::from_millis(2500));
    // Nothing of the jumps before is left: half a second is all there is to hear.
    let playing = playback.is_playing();
    let mut heard = 0;
    render_until(playback, |sound| {
        heard += sound.iter().filter(|sample| sample.abs() > 0.001).count();
        !*playing.borrow()
    });
    assert!(heard <= 8000 + 1600, "{heard} samples");
}

#[test]
fn a_lost_output_device_stops_it_until_it_is_played_again() {
    let mut silent = silent(|path| write_clip(path, &tone(3.0)).unwrap());
    let playback = &mut silent.playback;
    playback.play_from(Duration::ZERO).unwrap();
    render_until(playback, is_tone);
    let position = playback.position();
    playback.engine.lose_device();
    assert!(!*playback.is_playing().borrow());
    assert_eq!(playback.position(), position);
    playback.play_from(position).unwrap();
    render_until(playback, is_tone);
    assert!(*playback.is_playing().borrow());
}

#[test]
fn time_that_is_missing_in_the_file_is_skipped() {
    let mut silent = silent(|path| {
        write_clip(path, &tone(1.0)).unwrap();
        let mut second = Encoder::resume(path, 5 * 16_000).unwrap();
        second.write(&tone(2.0)).unwrap();
        second.finish().unwrap();
    });
    let playback = &mut silent.playback;
    playback.play_from(Duration::ZERO).unwrap();
    render_until(playback, is_tone);
    let mut positions = Vec::new();
    render_until(playback, |_| {
        positions.push(playback.position());
        !*playback.is_playing().borrow()
    });
    assert!(positions.is_sorted());
    let missing = Duration::from_millis(1100)..Duration::from_millis(4900);
    assert!(!positions.iter().any(|position| missing.contains(position)), "{positions:?}");
}

#[test]
fn playing_from_the_end_or_an_empty_file_ends_at_once() {
    let mut full = silent(|path| write_clip(path, &tone(1.0)).unwrap());
    let mut empty = silent(|path| write_clip(path, &[]).unwrap());
    for playback in [&mut full.playback, &mut empty.playback] {
        playback.play_from(Duration::from_secs(60)).unwrap();
        render_until(playback, |_| !*playback.is_playing().borrow());
        assert_eq!(playback.position(), playback.duration());
    }
}

#[test]
fn a_playback_can_be_opened_on_one_thread_and_used_on_another() {
    fn is_send<T: Send>() {}
    is_send::<Playback>();
    let missing = Playback::open_with(Path::new("/nowhere/audio.webm"), Output::Offline);
    assert!(matches!(missing, Err(PlaybackError::File(webm::Error::Read(_)))));
}
