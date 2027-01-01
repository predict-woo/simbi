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
use simbi_core::tree::FileId;

pub use files::{AttachedFile, FileState, Files};
pub use importer::Importer;
pub use note::{NoteJobs, NoteJobsEvent, Unfinished};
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
    /// Finds the note again when someone else moves it.
    id: Option<FileId>,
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
        self.notes.insert(
            path,
            Running { id: FileId::of(note.path()), jobs: jobs.clone(), _subscriptions: [titles, changes] },
        );
        jobs
    }

    /// Whether any sound would be lost if the app were gone right now.
    pub fn is_saving_sound(&self, cx: &App) -> bool {
        self.notes.values().any(|note| note.jobs.read(cx).is_saving_sound(cx))
    }

    /// Whether anything is going on that the user counts on, also without a window.
    pub fn is_working(&self, cx: &App) -> bool {
        self.notes.values().any(|note| note.jobs.read(cx).is_working(cx))
    }

    /// The notes that are being recorded.
    pub fn recorded<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a NoteJobs> {
        self.notes.values().map(|running| running.jobs.read(cx)).filter(|jobs| jobs.recorder().read(cx).is_active())
    }

    /// The note that has been recorded for the longest time, if there are several.
    pub fn recording(&self, cx: &App) -> Option<Entity<NoteJobs>> {
        let elapsed = |jobs: &&Entity<NoteJobs>| {
            let recorder = jobs.read(cx).recorder().read(cx);
            recorder.status().map(|status| status.elapsed)
        };
        let recorded = self.notes.values().map(|running| &running.jobs);
        recorded.filter(|jobs| jobs.read(cx).recorder().read(cx).is_active()).max_by_key(elapsed).cloned()
    }

    /// Why `folder`, a note or a folder with notes in it, can't be moved right now.
    pub fn reason_to_stay(&self, folder: &Path, cx: &App) -> Option<&'static str> {
        self.inside(folder).find_map(|jobs| jobs.read(cx).reason_to_stay(cx))
    }

    /// The notes that have jobs, and what to find them by.
    pub fn places(&self) -> impl Iterator<Item = (&Path, Option<FileId>)> {
        self.notes.iter().map(|(note, running)| (note.as_path(), running.id))
    }

    /// What would be cut off if the note at this path were retired now.
    pub fn unfinished(&self, note: &Path, cx: &App) -> Option<Unfinished> {
        self.notes.get(note)?.jobs.read(cx).unfinished(cx)
    }

    /// Lets go of the notes in `folder`: before it is moved, and at quit. Recordings end. Once
    /// the future is ready, all sound is on disk and nothing writes into the notes any more.
    /// Asking for a note again starts new jobs.
    pub fn retire(&mut self, folder: &Path, cx: &App) -> impl Future<Output = ()> + use<> {
        let retired: Vec<_> =
            self.inside(folder).map(|jobs| jobs.read(cx).transcriber().read(cx).transcription().retire()).collect();
        self.notes.retain(|note, _| !note.starts_with(folder));
        async move {
            for retired in retired {
                retired.await;
            }
        }
    }

    fn inside(&self, folder: &Path) -> impl Iterator<Item = &Entity<NoteJobs>> {
        self.notes.iter().filter(move |(note, _)| note.starts_with(folder)).map(|(_, running)| &running.jobs)
    }
}

#[cfg(test)]
mod tests;
