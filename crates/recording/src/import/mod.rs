//! Importing an audio or video file as a session of a note.

mod job;
mod spool;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use simbi_audio::{MediaKind, MediaStream};
use simbi_codex::{FixerStatus, TranscriptFixer};
use simbi_core::FileName;
use tokio::sync::watch;
use tokio::task::spawn_blocking;

use crate::models::SpeechModelError;
use crate::speech::{Detectors, ModelError};
use crate::transcription::timeline::{StageError, Timeline};
use crate::transcription::{CueEvent, Hold, Retired, Transcription};
use job::{Job, Prepared};

/// An import that is running. It goes on without this handle.
///
/// The file is read where it is and never copied. Until all of its cues are cut, a
/// failure or a quit leaves the note as it was, and the file has to be imported again.
/// From then on nothing is lost: [`Transcription::open`] goes on with it.
#[derive(Debug)]
pub struct Import {
    file: FileName,
    stage: watch::Receiver<ImportStage>,
}

#[derive(Clone, Debug, Default)]
pub enum ImportStage {
    /// A recording or another import has to end first.
    #[default]
    Waiting,
    /// The sound is being decoded and written into `audio.webm`, which must not be
    /// played meanwhile.
    Analyzing {
        /// So much of it is done.
        decoded: Duration,
    },
    /// `audio.webm` is complete.
    IdentifyingSpeakers,
    Transcribing {
        done: usize,
        total: usize,
        /// Why nothing moves.
        hold: Option<Hold>,
    },
    /// Everything is in the transcript, and the fixer reviews it.
    Fixing,
    Finished,
    Failed(ImportError),
}

/// Why a file couldn't be imported. The text is for the user.
#[derive(Clone, Debug, thiserror::Error)]
pub enum ImportError {
    #[error("This format is not supported. Choose an audio or video file.")]
    Unsupported,
    #[error("{0} could not be decoded. Choose an audio or video file.")]
    Unreadable(FileName),
    #[error("{0} has no audio to import.")]
    NoAudio(FileName),
    #[error(transparent)]
    Models(#[from] SpeechModelError),
    #[error("Importing {0} failed. Try again.")]
    Analysis(FileName, #[source] Arc<ModelError>),
    #[error("Importing {0} failed. {1}")]
    Write(FileName, Arc<StageError>),
    #[error(transparent)]
    Retired(#[from] Retired),
    #[error("Importing {0} failed because of an error in Simbi.")]
    Bug(FileName),
}

impl Import {
    /// Imports `file` as soon as nothing else is added to the note. Has to be called on
    /// a tokio runtime.
    ///
    /// `models` is usually
    /// [`SpeechModels::check_out`](crate::models::SpeechModels::check_out), and `fixer`
    /// reviews the transcript in the end. Without one there is no
    /// [`ImportStage::Fixing`].
    pub fn start(
        transcription: &Transcription,
        file: &Path,
        models: impl Future<Output = Result<Detectors, SpeechModelError>> + Send + 'static,
        fixer: Option<TranscriptFixer>,
    ) -> Self {
        let name = FileName::of(file);
        if MediaKind::of(name.as_str()) != MediaKind::Supported {
            let (_, stage) = watch::channel(ImportStage::Failed(ImportError::Unsupported));
            return Self { file: name, stage };
        }
        let file = file.to_owned();
        Self::run(transcription, name, move || MediaStream::open(&file), models, fixer)
    }

    fn run(
        transcription: &Transcription,
        file: FileName,
        media: impl FnOnce() -> MediaStream + Send + 'static,
        models: impl Future<Output = Result<Detectors, SpeechModelError>> + Send + 'static,
        fixer: Option<TranscriptFixer>,
    ) -> Self {
        let (sender, stage) = watch::channel(ImportStage::Waiting);
        let transcription = transcription.clone();
        let name = file.clone();
        tokio::spawn(async move {
            let result = import(&transcription, name, media, models, fixer, &sender).await;
            sender.send_replace(match result {
                Ok(()) => ImportStage::Finished,
                Err(error) => {
                    tracing::error!("an import failed: {error:?}");
                    ImportStage::Failed(error)
                }
            });
        });
        Self { file, stage }
    }

    pub fn file(&self) -> &FileName {
        &self.file
    }

    pub fn stage(&self) -> watch::Receiver<ImportStage> {
        self.stage.clone()
    }

    /// Returns when it is over.
    pub async fn finished(&self) -> Result<(), ImportError> {
        let over = |stage: &ImportStage| matches!(stage, ImportStage::Finished | ImportStage::Failed(_));
        match self.stage.clone().wait_for(over).await.map(|stage| stage.clone()) {
            Ok(ImportStage::Failed(error)) => Err(error),
            Ok(_) => Ok(()),
            Err(_) => Err(ImportError::Bug(self.file.clone())),
        }
    }
}

async fn import(
    transcription: &Transcription,
    file: FileName,
    media: impl FnOnce() -> MediaStream,
    models: impl Future<Output = Result<Detectors, SpeechModelError>>,
    fixer: Option<TranscriptFixer>,
    stage: &watch::Sender<ImportStage>,
) -> Result<(), ImportError> {
    let timeline = transcription.claim_for_import().await?;
    stage.send_replace(ImportStage::Analyzing { decoded: Duration::ZERO });
    let detectors = match models_unless_retired(&timeline, models).await {
        Ok(detectors) => detectors,
        Err(error) => {
            timeline.import_failed(&file);
            return Err(error);
        }
    };
    let job = Job { file: file.clone(), media: media(), stage: stage.clone() };
    let prepared = spawn_blocking(move || job.run(timeline, detectors));
    let Prepared { timeline, base_samples, items, cues } =
        prepared.await.map_err(|_| ImportError::Bug(file.clone()))??;

    let total = cues.len();
    stage.send_replace(ImportStage::Transcribing { done: 0, total, hold: None });
    let mut events = transcription.follow();
    timeline.add_import(base_samples, items, file);
    drop(timeline);
    let mut status = transcription.status();
    let (mut done, mut shown) = (0, (0, None));
    while done < total {
        tokio::select! {
            event = events.recv() => match event {
                // Others may belong to a recording that has begun since.
                Some(CueEvent::Written { cue }) if cues.contains(&cue) => done += 1,
                Some(_) => continue,
                None => return Err(Retired.into()),
            },
            Ok(()) = status.changed() => {}
        }
        let hold = status.borrow_and_update().hold;
        if std::mem::replace(&mut shown, (done, hold)) != (done, hold) {
            stage.send_replace(ImportStage::Transcribing { done, total, hold });
        }
    }

    if let Some(fixer) = fixer
        && let Some(last) = cues.last()
    {
        stage.send_replace(ImportStage::Fixing);
        let mut status = fixer.status();
        transcription.fix_with(fixer, Some(last));
        // Fails when another fixer has taken over.
        _ = status.wait_for(|status| *status == FixerStatus::Done).await;
    }
    Ok(())
}

async fn models_unless_retired(
    timeline: &Timeline,
    models: impl Future<Output = Result<Detectors, SpeechModelError>>,
) -> Result<Detectors, ImportError> {
    let mut retired = timeline.retired();
    tokio::select! {
        detectors = models => Ok(detectors?),
        // They may take minutes to download.
        _ = retired.wait_for(|retired| *retired) => Err(Retired.into()),
    }
}

#[cfg(test)]
mod tests;
