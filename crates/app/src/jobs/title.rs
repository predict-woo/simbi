//! Giving a note that still has its default name a title.
//!
//! Only the title is thought of here. Renaming moves the note's folder, so it has to wait
//! until nothing works in there any more; [`super::NoteJobs`] knows when.

use gpui_kit::{Context, Task};
use simbi_codex::Jobs;
use simbi_core::NoteFolder;

#[derive(Default)]
pub struct Titler {
    thinking: Option<Task<()>>,
    title: Option<String>,
}

impl Titler {
    /// Thinks of a title for `note`. Failing only means that the note keeps its name.
    pub fn start(&mut self, jobs: &Jobs, note: NoteFolder, cx: &mut Context<Self>) {
        let jobs = jobs.clone();
        self.title = None;
        self.thinking = Some(cx.spawn(async move |this, cx| {
            let title = jobs.suggest_title(&note).await;
            if let Err(error) = &title {
                tracing::warn!("no title for the note: {error}");
            }
            // The note may have been moved meanwhile, and its name is the user's then.
            _ = this.update(cx, |this, cx| {
                this.thinking = None;
                this.title = title.ok();
                cx.notify();
            });
        }));
    }

    pub fn is_thinking(&self) -> bool {
        self.thinking.is_some()
    }

    /// Whether there is a title that the note doesn't have yet.
    pub fn has_title(&self) -> bool {
        self.title.is_some()
    }

    pub fn take_title(&mut self) -> Option<String> {
        self.title.take()
    }

    /// Forgets the title. More is being said, and it may no longer fit.
    pub fn cancel(&mut self) {
        *self = Self::default();
    }
}
