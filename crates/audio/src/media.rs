use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::mpsc as std_mpsc;
use std::thread;

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderAudioMixOutput, AVAssetReaderStatus, AVAssetTrack, AVMediaTypeAudio, AVURLAsset,
};
use objc2_avf_audio::{
    AVFormatIDKey, AVLinearPCMBitDepthKey, AVLinearPCMIsBigEndianKey, AVLinearPCMIsFloatKey,
    AVLinearPCMIsNonInterleaved, AVNumberOfChannelsKey, AVSampleRateKey,
};
use objc2_core_audio_types::kAudioFormatLinearPCM;
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString, NSURL};
use objc2_uniform_type_identifiers::{UTType, UTTypeAudiovisualContent};
use tokio::sync::mpsc;

use crate::SAMPLE_RATE;

/// What a file attached to a note is, going by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    /// Audio or video that can be imported.
    Supported,
    /// Audio or video that AVFoundation can't read, such as WebM and Ogg.
    Unsupported,
    /// Anything else.
    Document,
}

impl MediaKind {
    pub fn of(file_name: &str) -> Self {
        let Some(extension) = Path::new(file_name).extension() else { return Self::Document };
        let extension = extension.to_string_lossy().to_lowercase();
        if ["webm", "mkv", "ogg", "oga", "opus"].contains(&extension.as_str()) {
            return Self::Unsupported;
        }
        // SAFETY: a valid string, and a constant of the framework.
        let is_media = unsafe {
            UTType::typeWithFilenameExtension(&NSString::from_str(&extension))
                .is_some_and(|file_type| file_type.conformsToType(UTTypeAudiovisualContent))
        };
        if is_media { Self::Supported } else { Self::Document }
    }
}

/// The text is for the user.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MediaError {
    #[error("The file can't be read.")]
    Unreadable(String),
    #[error("The file has no audio.")]
    NoAudio,
}

/// Blocks decoded ahead, each less than a second long.
const AHEAD: usize = 4;

/// The sound of an audio or video file as 16 kHz mono blocks, all its tracks mixed.
/// It is decoded as fast as it is read, so hours of audio don't pile up in memory.
#[derive(Debug)]
pub struct MediaStream(mpsc::Receiver<Result<Vec<f32>, MediaError>>);

impl MediaStream {
    /// Starts decoding. What is wrong with the file comes out of
    /// [`MediaStream::next`].
    pub fn open(path: &Path) -> Self {
        let (blocks, receiver) = mpsc::channel(AHEAD);
        let failed = blocks.clone();
        let path = path.to_owned();
        // A thread for every file: AVFoundation decodes on a few shared threads of its
        // own, and blocking those many times over would make files wait for each other.
        let decode = move || {
            if let Err(error) = autoreleasepool(|_| decode(path, &blocks)) {
                _ = blocks.blocking_send(Err(error));
            }
        };
        if let Err(error) = thread::Builder::new().name("media-decoder".into()).spawn(decode) {
            // The channel is empty, so there is room.
            _ = failed.try_send(Err(MediaError::Unreadable(error.to_string())));
        }
        Self(receiver)
    }

    /// The next block; `None` after the last one or an error.
    pub async fn next(&mut self) -> Option<Result<Vec<f32>, MediaError>> {
        self.0.recv().await
    }
}

/// Blocks from somewhere else, such as a test.
impl From<mpsc::Receiver<Result<Vec<f32>, MediaError>>> for MediaStream {
    fn from(blocks: mpsc::Receiver<Result<Vec<f32>, MediaError>>) -> Self {
        Self(blocks)
    }
}

/// Sends everything there is, or stops early when nobody listens any more.
fn decode(path: PathBuf, blocks: &mpsc::Sender<Result<Vec<f32>, MediaError>>) -> Result<(), MediaError> {
    let (reader, output) = open(&path)?;
    loop {
        // Every buffer comes with temporary objects that would pile up otherwise.
        let block = autoreleasepool(|_| {
            // SAFETY: the reader is reading, and this is its only output.
            unsafe { output.copyNextSampleBuffer() }.map(|buffer| samples(&buffer))
        });
        match block {
            Some(samples) if samples.is_empty() => {}
            Some(samples) => {
                if blocks.blocking_send(Ok(samples)).is_err() {
                    return Ok(());
                }
            }
            None => break,
        }
    }
    // SAFETY: no conditions.
    let (status, error) = unsafe { (reader.status(), reader.error()) };
    if status == AVAssetReaderStatus::Failed { Err(unreadable(error.as_deref())) } else { Ok(()) }
}

fn open(path: &Path) -> Result<(Retained<AVAssetReader>, Retained<AVAssetReaderAudioMixOutput>), MediaError> {
    let url = NSURL::from_file_path(path).ok_or_else(|| MediaError::Unreadable("not a path".into()))?;
    // SAFETY: a file URL and no options.
    let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
    let tracks = audio_tracks(&asset)?;
    if tracks.is_empty() {
        return Err(MediaError::NoAudio);
    }
    // SAFETY: the tracks belong to the asset, the settings are ones that the output
    // accepts, and nothing has been read yet.
    unsafe {
        let reader = AVAssetReader::assetReaderWithAsset_error(&asset).map_err(|error| unreadable(Some(&error)))?;
        let output = AVAssetReaderAudioMixOutput::assetReaderAudioMixOutputWithAudioTracks_audioSettings(
            &tracks,
            Some(&settings()),
        );
        if !reader.canAddOutput(&output) {
            return Err(unreadable(None));
        }
        reader.addOutput(&output);
        if !reader.startReading() {
            return Err(unreadable(reader.error().as_deref()));
        }
        Ok((reader, output))
    }
}

/// Blocks until AVFoundation has looked into the file.
fn audio_tracks(asset: &AVURLAsset) -> Result<Retained<NSArray<AVAssetTrack>>, MediaError> {
    struct Answer(Result<Retained<NSArray<AVAssetTrack>>, MediaError>);
    // SAFETY: the array never changes, and AVFoundation gives it away.
    unsafe impl Send for Answer {}

    let (sender, answer) = std_mpsc::channel();
    let block = RcBlock::new(move |tracks: *mut NSArray<AVAssetTrack>, error: *mut NSError| {
        // SAFETY: each is null or an object that is valid during the call.
        let (tracks, error) = unsafe { (Retained::retain(tracks), error.as_ref()) };
        _ = sender.send(Answer(tracks.ok_or_else(|| unreadable(error))));
    });
    // SAFETY: a constant of the framework, and a block that may run on any thread.
    unsafe {
        let audio = AVMediaTypeAudio.expect("AVFoundation has this constant since macOS 10.7");
        asset.loadTracksWithMediaType_completionHandler(audio, &block);
    }
    drop(block);
    answer.recv().map_or_else(|_| Err(unreadable(None)), |answer| answer.0)
}

/// 16 kHz mono floats.
fn settings() -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: constants of the framework.
    let keys = unsafe {
        [
            AVFormatIDKey,
            AVSampleRateKey,
            AVNumberOfChannelsKey,
            AVLinearPCMBitDepthKey,
            AVLinearPCMIsFloatKey,
            AVLinearPCMIsNonInterleaved,
            AVLinearPCMIsBigEndianKey,
        ]
    }
    .map(|key| key.expect("AVFAudio has these constants since macOS 10.7"));
    let values = [
        NSNumber::new_u32(kAudioFormatLinearPCM),
        NSNumber::new_u32(SAMPLE_RATE),
        NSNumber::new_u32(1),
        NSNumber::new_u32(32),
        NSNumber::new_bool(true),
        NSNumber::new_bool(false),
        NSNumber::new_bool(false),
    ];
    NSDictionary::from_slices(&keys, &values.each_ref().map(|value| -> &AnyObject { value }))
}

fn samples(buffer: &CMSampleBuffer) -> Vec<f32> {
    // SAFETY: `samples` has room for all whole samples in the data, which are 32-bit
    // floats because of `settings`.
    unsafe {
        let Some(data) = buffer.data_buffer() else { return Vec::new() };
        let mut samples = vec![0.0_f32; data.data_length() / size_of::<f32>()];
        let destination = NonNull::from(samples.as_mut_slice()).cast::<c_void>();
        let status = data.copy_data_bytes(0, size_of_val(samples.as_slice()), destination);
        if status == 0 { samples } else { Vec::new() }
    }
}

fn unreadable(error: Option<&NSError>) -> MediaError {
    let reason = error.map(|error| error.localizedDescription().to_string());
    MediaError::Unreadable(reason.unwrap_or_else(|| "AVFoundation refused it".into()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use tempfile::TempDir;

    use super::*;
    use crate::testing::{loudness, sine};

    /// Two seconds of a tone on both channels, converted by macOS's own tool.
    fn convert(folder: &TempDir, arguments: &[&str], name: &str) -> PathBuf {
        let source = folder.path().join("source.wav");
        fs::write(&source, wav(&sine(440.0, 44_100, 2.0), 44_100)).unwrap();
        let path = folder.path().join(name);
        let status = Command::new("/usr/bin/afconvert").args(arguments).arg(&source).arg(&path).status().unwrap();
        assert!(status.success());
        path
    }

    /// The simplest file with sound: a header and 16-bit samples, here in stereo.
    fn wav(sound: &[f32], sample_rate: u32) -> Vec<u8> {
        let data = sound.iter().flat_map(|sample| [(sample * 32_767.0) as i16; 2]).flat_map(i16::to_le_bytes);
        let data = data.collect::<Vec<_>>();
        let mut file = Vec::new();
        file.extend(b"RIFF");
        file.extend((36 + data.len() as u32).to_le_bytes());
        file.extend(b"WAVEfmt ");
        file.extend(16_u32.to_le_bytes());
        for field in [1_u16, 2] {
            file.extend(field.to_le_bytes());
        }
        file.extend(sample_rate.to_le_bytes());
        file.extend((sample_rate * 4).to_le_bytes());
        for field in [4_u16, 16] {
            file.extend(field.to_le_bytes());
        }
        file.extend(b"data");
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(data);
        file
    }

    async fn decode_all(path: &Path) -> Result<Vec<f32>, MediaError> {
        let mut stream = MediaStream::open(path);
        let mut samples = Vec::new();
        while let Some(block) = stream.next().await {
            samples.extend(block?);
        }
        Ok(samples)
    }

    #[tokio::test]
    async fn audio_files_become_16_khz_mono_of_the_same_length() {
        let folder = tempfile::tempdir().unwrap();
        let wav = convert(&folder, &["-f", "WAVE", "-d", "LEI16@44100", "-c", "2"], "tone.wav");
        // The same container as videos have.
        let m4a = convert(&folder, &["-f", "m4af", "-d", "aac"], "tone.m4a");
        for path in [wav, m4a] {
            let samples = decode_all(&path).await.unwrap();
            assert!(samples.len().abs_diff(32_000) < 3200, "{} samples in {path:?}", samples.len());
            // AVFoundation adds the channels up so that their energy stays the same.
            let expected = loudness(&sine(440.0, SAMPLE_RATE, 1.0)) * 2.0_f32.sqrt();
            let loudness = loudness(&samples[4000..28_000]);
            assert!((loudness - expected).abs() < 0.01, "{loudness} in {path:?}");
        }
    }

    #[tokio::test]
    async fn more_files_than_there_are_cores_can_be_decoded_at_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = convert(&folder, &["-f", "WAVE", "-d", "LEI16@44100", "-c", "2"], "tone.wav");
        let files = thread::available_parallelism().unwrap().get() * 2;
        let mut streams = (0..files).map(|_| MediaStream::open(&path)).collect::<Vec<_>>();
        // All of them are under way before the first one is read to its end.
        for stream in &mut streams {
            assert!(!stream.next().await.unwrap().unwrap().is_empty());
        }
        for mut stream in streams {
            while let Some(block) = stream.next().await {
                block.unwrap();
            }
        }
    }

    #[tokio::test]
    async fn files_without_readable_sound_say_so() {
        let folder = tempfile::tempdir().unwrap();
        let text = folder.path().join("not-audio.mp4");
        fs::write(&text, "plain text").unwrap();
        assert!(matches!(decode_all(&text).await, Err(MediaError::Unreadable(_))));
        assert!(matches!(decode_all(&folder.path().join("missing.wav")).await, Err(MediaError::Unreadable(_))));
    }

    #[test]
    fn files_are_told_apart_by_their_names() {
        for name in ["talk.mp4", "voice.m4a", "song.wav", "clip.mov", "audio.MP3"] {
            assert_eq!(MediaKind::of(name), MediaKind::Supported, "{name}");
        }
        for name in ["video.webm", "video.mkv", "audio.ogg", "audio.OPUS"] {
            assert_eq!(MediaKind::of(name), MediaKind::Unsupported, "{name}");
        }
        for name in ["notes.pdf", "README", "photo.png", ""] {
            assert_eq!(MediaKind::of(name), MediaKind::Document, "{name}");
        }
    }
}
