//! What the two models hear, frame by frame: whether someone speaks, and who.

mod file_listener;
mod listener;
#[cfg(any(test, feature = "testing"))]
pub(crate) mod scripted;
mod speakers;
mod voice;

pub(crate) use file_listener::FileListener;
pub(crate) use listener::Listener;
pub use speakers::NemotronSpeakers;
pub use voice::SileroVoice;

/// As many people as the speaker model tells apart.
pub const SPEAKERS: usize = 8;

/// How many frames the certain answers for a frame lag behind its start, at most.
pub const LATENCY: usize = 14;

/// The speaker model answers for so many frames at once.
pub const BURST: usize = 9;

/// From here on a speaker counts as talking.
pub const ACTIVE: f32 = 0.5;

/// How likely each speaker is talking during one frame. Speakers are numbered from 0,
/// in the order in which a session first hears them.
pub type Probabilities = [f32; SPEAKERS];

/// What both models say about one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub voice: bool,
    pub speakers: Probabilities,
}

impl Frame {
    /// The speaker who is heard best, if anyone is. The first one wins a tie.
    ///
    /// This ignores `voice` on purpose: where one speaker ends and the next begins is
    /// the speaker model's business alone.
    pub fn dominant(&self) -> Option<usize> {
        let talking = self.speakers.iter().copied().enumerate().filter(|(_, probability)| *probability >= ACTIVE);
        talking.reduce(|best, next| if next.1 > best.1 { next } else { best }).map(|(speaker, _)| speaker)
    }
}

/// Tells voices from everything else.
pub trait VoiceDetector: Send {
    /// Takes the next samples and returns one verdict for each chunk of
    /// [`VOICE_CHUNK_SAMPLES`](crate::grid::VOICE_CHUNK_SAMPLES) they complete.
    fn push(&mut self, samples: &[f32]) -> Result<Vec<bool>, ModelError>;
}

/// Tells speakers apart.
pub trait SpeakerDetector: Send {
    /// Takes the next samples and returns the frames that are now certain. They lag
    /// up to [`LATENCY`] frames behind the audio and come in bursts, but none is left out.
    fn push(&mut self, samples: &[f32]) -> Result<Vec<Probabilities>, ModelError>;

    /// Ends the audio and returns the frames that are left.
    fn finish(&mut self) -> Result<Vec<Probabilities>, ModelError>;
}

/// The models for one session or one imported file, at its beginning. Dropping them
/// makes them available to the next.
pub struct Detectors {
    pub voice: Box<dyn VoiceDetector>,
    pub speakers: Box<dyn SpeakerDetector>,
}

/// A model gave no answer.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error(transparent)]
    Voice(#[from] simbi_coreml::Error),
    #[error(transparent)]
    Speakers(#[from] simbi_diarizer::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dominant(speakers: &[f32]) -> Option<usize> {
        let mut frame = Frame::default();
        frame.speakers[..speakers.len()].copy_from_slice(speakers);
        frame.dominant()
    }

    #[test]
    fn the_dominant_speaker_is_the_most_likely_one_who_talks() {
        assert_eq!(dominant(&[0.1, 0.2, 0.3]), None);
        assert_eq!(dominant(&[0.2, 0.6, 0.8]), Some(2));
        assert_eq!(dominant(&[0.0, 0.5]), Some(1), "the threshold itself counts");
        assert_eq!(dominant(&[0.0, 0.7, 0.7]), Some(1), "the first of two equals");
    }
}
