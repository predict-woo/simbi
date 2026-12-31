use std::ops::Range;
use std::sync::Arc;

use simbi_audio::webm::Encoder;
use simbi_audio::{MediaError, MediaStream};
use simbi_core::FileName;
use simbi_core::transcript::Entry;
use tokio::runtime::Handle;
use tokio::sync::watch;

use super::spool::Spool;
use super::{ImportError, ImportStage};
use crate::blocks::{self, Span};
use crate::grid::{FRAME_SAMPLES, SAMPLE_RATE, samples_time};
use crate::speech::{Detectors, FileListener, Frame};
use crate::transcription::timeline::{StageError, Timeline};
use crate::transcription::{Item, Retired};

/// The part of an import that is undone unless it is completed: from the file to cues
/// that wait for their upload.
///
/// It encodes audio and runs the models, so it blocks.
pub(super) struct Job {
    pub file: FileName,
    pub media: MediaStream,
    pub stage: watch::Sender<ImportStage>,
}

/// An import that a crash can't undo any more.
pub(super) struct Prepared {
    pub timeline: Timeline,
    /// Where it starts in the note's audio.
    pub base_samples: u64,
    /// What it adds to the transcript, between the marks of the session.
    pub items: Vec<Item>,
    pub cues: Range<u32>,
}

/// How many samples the models hear at a time.
const BLOCK: usize = 10 * SAMPLE_RATE;

impl Job {
    /// Dropping the timeline is what undoes everything.
    pub fn run(mut self, mut timeline: Timeline, detectors: Detectors) -> Result<Prepared, ImportError> {
        if let Err(error) = timeline.begin_import(&self.file) {
            timeline.import_failed(&self.file);
            return Err(self.write_error(error));
        }
        let mut audio = self.decode(&mut timeline)?;
        self.stage.send_replace(ImportStage::IdentifyingSpeakers);
        let frames = self.listen(&timeline, &mut audio, detectors)?;
        let base_samples = timeline.state.total_samples;
        let first = timeline.state.next_cue_index;
        let mut cues = first..first;
        let items = self.cut(&timeline, &mut audio, &frames, &mut cues)?;
        timeline.complete_import(audio.len() as u64, cues.len() as u32).map_err(|error| self.write_error(error))?;
        Ok(Prepared { timeline, base_samples, items, cues })
    }

    fn decode(&mut self, timeline: &mut Timeline) -> Result<Spool, ImportError> {
        let base = timeline.state.total_samples;
        let open = Encoder::resume(&timeline.note.audio_file(), base);
        let mut encoder = open.map_err(|error| self.write_error(error))?;
        // From here on the file may hold some of the import.
        timeline.import_writes_audio().map_err(|error| self.write_error(error))?;
        let mut audio = Spool::new().map_err(|error| self.write_error(error))?;
        let mut retired = timeline.retired();
        let runtime = Handle::current();
        while let Some(block) = runtime.block_on(next_block(&mut self.media, &mut retired))? {
            let block = block.map_err(|error| match error {
                MediaError::NoAudio => ImportError::NoAudio(self.file.clone()),
                MediaError::Unreadable(_) => ImportError::Unreadable(self.file.clone()),
            })?;
            encoder.write(&block).map_err(|error| self.write_error(error))?;
            audio.write(&block).map_err(|error| self.write_error(error))?;
            self.stage.send_replace(ImportStage::Analyzing { decoded: samples_time(audio.len() as u64) });
        }
        if audio.len() == 0 {
            return Err(ImportError::NoAudio(self.file.clone()));
        }
        encoder.finish().map_err(|error| self.write_error(error))?;
        Ok(audio)
    }

    fn listen(&self, timeline: &Timeline, audio: &mut Spool, detectors: Detectors) -> Result<Vec<Frame>, ImportError> {
        let failed = |error| ImportError::Analysis(self.file.clone(), Arc::new(error));
        let mut listener = FileListener::new(detectors);
        for start in (0..audio.len()).step_by(BLOCK) {
            check(timeline)?;
            let block = audio.read(start..audio.len().min(start + BLOCK)).map_err(|error| self.write_error(error))?;
            listener.push(&block).map_err(failed)?;
        }
        listener.finish().map_err(failed)
    }

    /// Saves the audio of every cue. Its end is `cues.end`.
    fn cut(
        &self,
        timeline: &Timeline,
        audio: &mut Spool,
        frames: &[Frame],
        cues: &mut Range<u32>,
    ) -> Result<Vec<Item>, ImportError> {
        let base = timeline.state.total_samples;
        let length = audio.len();
        // The file may end within the last frame.
        let samples = |frames: &Range<usize>| frames.start * FRAME_SAMPLES..length.min(frames.end * FRAME_SAMPLES);
        let time = |sample: usize| samples_time(base + sample as u64);
        let mut items = Vec::new();
        for span in blocks::divide(frames) {
            check(timeline)?;
            items.push(match span {
                Span::Gap(frames) => {
                    let gap = samples(&frames);
                    Item::Entry(Entry::Gap { start: time(gap.start), end: time(gap.end) })
                }
                Span::Block(block) => {
                    let part = samples(&block.frames);
                    let sound = audio.read(part.clone()).map_err(|error| self.write_error(error))?;
                    let place = base + part.start as u64..base + part.end as u64;
                    let staged = timeline.stage(cues.end, place, block.speaker, &sound);
                    cues.end += 1;
                    Item::Segment(staged.map_err(|error| self.write_error(error))?)
                }
            });
        }
        Ok(items)
    }

    fn write_error(&self, error: impl Into<StageError>) -> ImportError {
        ImportError::Write(self.file.clone(), Arc::new(error.into()))
    }
}

async fn next_block(
    media: &mut MediaStream,
    retired: &mut watch::Receiver<bool>,
) -> Result<Option<Result<Vec<f32>, MediaError>>, Retired> {
    tokio::select! {
        biased;
        _ = retired.wait_for(|retired| *retired) => Err(Retired),
        block = media.next() => Ok(block),
    }
}

/// The note may have to move at any time.
fn check(timeline: &Timeline) -> Result<(), Retired> {
    if *timeline.retired().borrow() { Err(Retired) } else { Ok(()) }
}
