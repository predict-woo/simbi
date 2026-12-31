//! What Simbi does with notes in the background.
//!
//! [`Jobs`] has one [`NoteJobs`] for every note that was opened since the app started, so that
//! a recording goes on while the user looks at something else.

mod files;
mod note;
mod summary;
mod title;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Subscription};
use simbi_core::NoteFolder;

pub use files::{AttachedFile, FileState, Files};
pub use note::{NoteJobs, NoteJobsEvent};
pub use summary::SummaryState;

use crate::codex::Codex;
use crate::disk::Disk;
use crate::settings::SettingsStore;

/// What the jobs work with.
#[derive(Clone)]
pub struct JobContext {
    pub codex: Entity<Codex>,
    pub settings: Entity<SettingsStore>,
    pub disk: Entity<Disk>,
}

/// The jobs of all notes, by the note's path.
pub struct Jobs {
    context: JobContext,
    notes: HashMap<PathBuf, Running>,
}

struct Running {
    jobs: Entity<NoteJobs>,
    _titles: Subscription,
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
        self.notes.insert(path, Running { jobs: jobs.clone(), _titles: titles });
        jobs
    }

    /// Why `folder`, a note or a folder with notes in it, can't be moved right now.
    pub fn reason_to_stay(&self, folder: &Path, cx: &App) -> Option<&'static str> {
        self.inside(folder).find_map(|jobs| jobs.read(cx).reason_to_stay(cx))
    }

    /// Lets go of the notes in `folder`, which is somewhere else now.
    pub fn retire(&mut self, folder: &Path) {
        self.notes.retain(|note, _| !note.starts_with(folder));
    }

    fn inside(&self, folder: &Path) -> impl Iterator<Item = &Entity<NoteJobs>> {
        self.notes.iter().filter(move |(note, _)| note.starts_with(folder)).map(|(_, running)| &running.jobs)
    }
}

#[cfg(test)]
mod tests;
