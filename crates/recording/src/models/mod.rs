//! The two models recordings and imports need: getting them, loading them, lending
//! them out.

mod bundle;
mod pool;
mod store;

use std::sync::Arc;
use std::time::Duration;

use simbi_coreml::{ComputeUnits, Model};
use simbi_diarizer::{StreamingDiarizer, StreamingMode};
use tokio::sync::watch;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, interval};

use bundle::Bundle;
pub(crate) use pool::Borrowed;
use pool::{Loader, Pool, Progress};
pub use store::ModelStore;
use store::StoreError;

use crate::speech::{Detectors, NemotronSpeakers, SileroVoice};

/// How much of the way the download is. The rest is macOS compiling the model for the
/// Neural Engine, about a minute once per macOS version.
const DOWNLOAD: f64 = 0.6;

/// The speech models of this process. Clones share them.
#[derive(Clone)]
pub struct SpeechModels(Source);

#[derive(Clone)]
enum Source {
    CoreMl(Pool<CoreMl>),
    #[cfg(feature = "testing")]
    Scripted(crate::speech::scripted::Script),
}

/// How far the speech models are.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ModelStatus {
    /// Nobody asked for them yet.
    #[default]
    Idle,
    /// `fraction` never goes back.
    Preparing { fraction: f64, step: PreparationStep },
    /// A recording can start right away.
    Ready,
    /// Asking for them again tries again.
    Failed(SpeechModelError),
}

impl ModelStatus {
    const STARTING: Self = Self::Preparing { fraction: 0.0, step: PreparationStep::Starting };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationStep {
    Starting,
    Downloading,
    /// macOS compiles the model for this Mac. It doesn't tell how far it is, so the
    /// fraction is a guess and no time should be estimated from it.
    Optimizing,
}

/// The text is for the user.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpeechModelError {
    #[error("Couldn't download the speaker model. Check your connection, then try again.")]
    Download(String),
    #[error("Couldn't save the speaker model. Check that your disk has free space, then try again.")]
    Save(String),
    #[error("Couldn't load the speaker model. Try again, or restart Simbi if it keeps failing.")]
    Load(String),
}

impl SpeechModels {
    /// Loads nothing yet. Has to be called on a tokio runtime.
    pub fn new(store: ModelStore) -> Self {
        Self(Source::CoreMl(Pool::new(CoreMl(store))))
    }

    /// Models that are always ready and hear the same in every recording: which speaker is
    /// talking in a frame, and whether there is a voice in a voice chunk.
    #[cfg(feature = "testing")]
    pub fn scripted(speaker: fn(usize) -> Option<usize>, voice: fn(usize) -> bool) -> Self {
        Self(Source::Scripted(crate::speech::scripted::Script::new(speaker, voice)))
    }

    pub fn status(&self) -> watch::Receiver<ModelStatus> {
        match &self.0 {
            Source::CoreMl(pool) => pool.status(),
            #[cfg(feature = "testing")]
            Source::Scripted(_) => watch::channel(ModelStatus::Ready).1,
        }
    }

    /// Downloads and loads the models in the background, if they aren't there yet. The
    /// app does this at launch, so that Record doesn't have to wait.
    pub fn warm_up(&self) {
        match &self.0 {
            Source::CoreMl(pool) => pool.warm_up(),
            #[cfg(feature = "testing")]
            Source::Scripted(_) => {}
        }
    }

    /// The models for one recording or import. Waits for them if need be, and tries to
    /// get them again if that failed before.
    pub fn check_out(&self) -> impl Future<Output = Result<Detectors, SpeechModelError>> + Send + use<> {
        let source = self.0.clone();
        async move {
            match source {
                Source::CoreMl(pool) => {
                    let (voice, speakers) = pool.check_out().await?;
                    let voice = SileroVoice::new(voice).map_err(|error| SpeechModelError::Load(error.to_string()))?;
                    Ok(Detectors { voice: Box::new(voice), speakers: Box::new(NemotronSpeakers::new(speakers)) })
                }
                #[cfg(feature = "testing")]
                Source::Scripted(script) => Ok(script.detectors()),
            }
        }
    }
}

struct CoreMl(ModelStore);

impl Loader for CoreMl {
    type Voice = Arc<Model>;
    type Speakers = StreamingDiarizer;

    async fn load(&self, progress: &Progress) -> Result<(Arc<Model>, StreamingDiarizer), SpeechModelError> {
        let (speakers, voice) = (Bundle::speakers(), Bundle::voice());
        let total = (speakers.size() + voice.size()) as f64;
        let report = |bytes: u64| {
            let fraction = DOWNLOAD * bytes as f64 / total;
            progress.report(ModelStatus::Preparing { fraction, step: PreparationStep::Downloading });
        };
        let voice_folder = self.0.install(&voice, report).await?;
        let speakers_folder = self.0.install(&speakers, |bytes| report(voice.size() + bytes)).await?;

        let mut loading = spawn_blocking(move || {
            let failed = |error: &dyn std::error::Error| SpeechModelError::Load(error.to_string());
            let voice = Model::load(&voice_folder.join(Bundle::VOICE_MODEL), ComputeUnits::CpuAndNeuralEngine, None)
                .map_err(|error| failed(&error))?;
            let mut speakers =
                StreamingDiarizer::load(&speakers_folder, StreamingMode::LowLatency).map_err(|error| failed(&error))?;
            speakers.warm_up().map_err(|error| failed(&error))?;
            Ok((Arc::new(voice), speakers))
        });
        let started = Instant::now();
        let mut ticks = interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                loaded = &mut loading => {
                    return loaded.unwrap_or_else(|panic| Err(SpeechModelError::Load(panic.to_string())));
                }
                _ = ticks.tick() => progress.report(ModelStatus::Preparing {
                    fraction: optimized(started.elapsed()),
                    step: PreparationStep::Optimizing,
                }),
            }
        }
    }

    fn reset(speakers: &mut StreamingDiarizer) {
        speakers.reset();
    }
}

/// Comes ever closer to the end without getting there, so that it never looks stuck.
fn optimized(elapsed: Duration) -> f64 {
    DOWNLOAD + (0.99 - DOWNLOAD) * (1.0 - (-elapsed.as_secs_f64() / 25.0).exp())
}

impl From<StoreError> for SpeechModelError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Disk(_) => Self::Save(error.to_string()),
            StoreError::Download { .. } | StoreError::WrongFile { .. } => Self::Download(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimizing_starts_where_the_download_ends_and_never_arrives() {
        assert!((optimized(Duration::ZERO) - DOWNLOAD).abs() < 1e-9);
        let seconds: Vec<_> = (0..600).map(|second| optimized(Duration::from_secs(second))).collect();
        assert!(seconds.is_sorted() && seconds.iter().all(|fraction| *fraction < 0.991));
    }
}
