use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::task::spawn_blocking;
use tokio::time::Instant;

use super::{Devices, Format, Input, InputStatus, Microphone, OpenError, OpenMicrophone};
use crate::webm::{self, AudioFile};
use crate::{MediaError, MediaStream, SAMPLE_RATE, whole_samples_in};

/// Sound to play instead of a device's.
#[derive(Clone, Debug)]
pub struct Clip {
    samples: Arc<[f32]>,
}

impl Clip {
    /// 16 kHz mono samples.
    pub fn new(samples: impl Into<Arc<[f32]>>) -> Self {
        Self { samples: samples.into() }
    }

    /// Decodes an audio or video file, or the `audio.webm` of a note.
    pub async fn load(path: &Path) -> Result<Self, MediaError> {
        if path.extension().is_some_and(|extension| extension == "webm") {
            let path = path.to_owned();
            let samples = spawn_blocking(move || decode_webm(&path)).await.map_err(|error| error.to_string());
            let samples = samples.and_then(|samples| samples.map_err(|error| error.to_string()));
            return samples.map(Self::new).map_err(MediaError::Unreadable);
        }
        let mut stream = MediaStream::open(path);
        let mut samples = Vec::new();
        while let Some(block) = stream.next().await {
            samples.append(&mut block?);
        }
        Ok(Self::new(samples))
    }
}

fn decode_webm(path: &Path) -> webm::Result<Vec<f32>> {
    let mut decoder = AudioFile::open(path)?.decode_from(0)?;
    let mut samples = Vec::new();
    while let Some(mut block) = decoder.next_block(usize::MAX)? {
        samples.append(&mut block.samples);
    }
    Ok(samples)
}

/// How fast a clip is delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Like a device: a second takes a second.
    RealTime,
    /// A second of sound with every read, which makes it about 50 times as fast.
    FullSpeed,
}

/// Clips in place of the Mac's devices. A source without a clip can't be opened, and
/// the recording ends when all its clips have played out.
#[derive(Clone, Debug)]
pub struct ClipDevices {
    pub microphone: Option<Clip>,
    pub system_audio: Option<Clip>,
    pub pace: Pace,
}

impl Devices for ClipDevices {
    fn open_microphone(&self, _microphone: &Microphone) -> Result<OpenMicrophone, OpenError> {
        let clip = self.microphone.as_ref().ok_or(OpenError::NoMicrophone)?;
        Ok(OpenMicrophone { input: Box::new(ClipInput::new(clip, self.pace)), stands_in: false })
    }

    fn open_system_audio(&self) -> Result<Box<dyn Input>, OpenError> {
        let clip = self.system_audio.as_ref().ok_or(OpenError::SystemAudioDenied)?;
        Ok(Box::new(ClipInput::new(clip, self.pace)))
    }
}

struct ClipInput {
    samples: Arc<[f32]>,
    position: usize,
    pace: Pace,
    opened: Instant,
}

impl ClipInput {
    fn new(clip: &Clip, pace: Pace) -> Self {
        Self { samples: clip.samples.clone(), position: 0, pace, opened: Instant::now() }
    }
}

impl Input for ClipInput {
    fn format(&self) -> Format {
        Format { sample_rate: SAMPLE_RATE, channels: 1 }
    }

    fn read(&mut self, sound: &mut Vec<f32>) -> InputStatus {
        let due = match self.pace {
            Pace::RealTime => whole_samples_in(self.opened.elapsed()) as usize,
            Pace::FullSpeed => self.position + whole_samples_in(Duration::from_secs(1)) as usize,
        };
        let end = due.min(self.samples.len());
        sound.extend_from_slice(&self.samples[self.position..end]);
        self.position = end;
        if end == self.samples.len() { InputStatus::Finished } else { InputStatus::Open }
    }
}
