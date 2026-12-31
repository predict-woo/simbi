//! What Simbi does with notes in the background.
//!
//! [`Jobs`] has one [`NoteJobs`] for every note that was opened since the app started, so that
//! a recording goes on while the user looks at something else.

mod files;
mod importer;
mod note;
mod recorder;
mod summary;
mod title;
mod transcriber;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Subscription};
use simbi_codex::Jobs as Agents;
use simbi_core::NoteFolder;
use simbi_recording::recording::Recording;
use simbi_recording::transcription::Transcription;

pub use files::{AttachedFile, FileState, Files};
pub use importer::Importer;
pub use note::{NoteJobs, NoteJobsEvent};
pub use recorder::{Recorder, RecorderFailure, RecorderState};
pub use summary::{Summary, SummaryState};

use crate::codex::Codex;
use crate::disk::Disk;
use crate::settings::SettingsStore;
use crate::sound::Sound;

/// What the jobs work with.
#[derive(Clone)]
pub struct JobContext {
    /// What Codex does for notes.
    pub agents: Agents,
    pub codex: Entity<Codex>,
    pub settings: Entity<SettingsStore>,
    pub disk: Entity<Disk>,
    pub sound: Sound,
}

/// The jobs of all notes, by the note's path.
pub struct Jobs {
    context: JobContext,
    notes: HashMap<PathBuf, Running>,
}

struct Running {
    jobs: Entity<NoteJobs>,
    _subscriptions: [Subscription; 2],
}

/// A note got a title, and should be renamed to it.
pub struct Titled {
    pub note: PathBuf,
    pub title: String,
}

impl EventEmitter<Titled> for Jobs {}

impl Jobs {
    pub fn new(context: JobContext) -> Self {
        Self { context, notes: HashMap::new() }
    }

    /// The jobs of `note`, which start here if this is the first time anyone asks.
    pub fn of(&mut self, note: &NoteFolder, cx: &mut Context<Self>) -> Entity<NoteJobs> {
        if let Some(running) = self.notes.get(note.path()) {
            return running.jobs.clone();
        }
        let jobs = cx.new(|cx| NoteJobs::new(note.clone(), self.context.clone(), cx));
        let path = note.path().to_owned();
        let titles = cx.subscribe(&jobs, {
            let note = path.clone();
            move |_, _, event, cx| {
                let NoteJobsEvent::Titled(title) = event;
                cx.emit(Titled { note: note.clone(), title: title.clone() });
            }
        });
        let changes = cx.observe(&jobs, |_, _, cx| cx.notify());
        self.notes.insert(path, Running { jobs: jobs.clone(), _subscriptions: [titles, changes] });
        jobs
    }

    /// Whether any sound would be lost if the app were gone right now.
    pub fn is_saving_sound(&self, cx: &App) -> bool {
        self.notes.values().any(|note| note.jobs.read(cx).is_saving_sound(cx))
    }

    /// Why `folder`, a note or a folder with notes in it, can't be moved right now.
    pub fn reason_to_stay(&self, folder: &Path, cx: &App) -> Option<&'static str> {
        self.inside(folder).find_map(|jobs| jobs.read(cx).reason_to_stay(cx))
    }

    /// Lets go of the notes in `folder`, so that it can be moved. Once the future is ready,
    /// nothing writes into them any more. Asking for a note again starts new jobs.
    pub fn retire(&mut self, folder: &Path, cx: &App) -> impl Future<Output = ()> + use<> {
        let transcriptions: Vec<Transcription> =
            self.inside(folder).map(|jobs| jobs.read(cx).transcriber().read(cx).transcription().clone()).collect();
        self.notes.retain(|note, _| !note.starts_with(folder));
        async move {
            for transcription in transcriptions {
                transcription.retire().await;
            }
        }
    }

    /// Ends every recording. The future is ready when all sound is on disk.
    pub fn stop_recordings(&self, cx: &mut App) -> impl Future<Output = ()> + use<> {
        let recorders: Vec<_> = self.notes.values().map(|note| note.jobs.read(cx).recorder().clone()).collect();
        let recordings: Vec<Recording> = recorders
            .iter()
            .filter_map(|recorder| recorder.update(cx, |recorder, _| recorder.take_recording()))
            .collect();
        async move {
            for recording in recordings {
                if let Err(error) = recording.stop().await {
                    tracing::error!("the last recording failed: {error}");
                }
            }
        }
    }

    fn inside(&self, folder: &Path) -> impl Iterator<Item = &Entity<NoteJobs>> {
        self.notes.iter().filter(move |(note, _)| note.starts_with(folder)).map(|(_, running)| &running.jobs)
    }
}

#[cfg(test)]
mod tests;
