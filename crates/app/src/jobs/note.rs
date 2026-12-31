//! Everything that works on one note, and what one part means for the others.

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Subscription};
use simbi_core::{NoteFolder, Transcript, operations};

use super::JobContext;
use super::files::Files;
use super::summary::{Summary, SummaryEnded};
use super::title::Titler;
use crate::documents::Documents;

/// The jobs of one note. They go on when the note is closed, and end when it is moved.
pub struct NoteJobs {
    note: NoteFolder,
    context: JobContext,
    summary: Entity<Summary>,
    titler: Entity<Titler>,
    files: Entity<Files>,
    /// More was said while the AI notes were being written.
    is_summary_outdated: bool,
    _subscriptions: Vec<Subscription>,
}

pub enum NoteJobsEvent {
    /// There is a title for the note, and nothing is in the way of renaming it.
    Titled(String),
}

impl EventEmitter<NoteJobsEvent> for NoteJobs {}

impl NoteJobs {
    pub fn new(note: NoteFolder, context: JobContext, cx: &mut Context<Self>) -> Self {
        let summary = cx.new(|_| Summary::new(note.clone()));
        let titler = cx.new(|_| Titler::default());
        let files = cx.new(|cx| Files::new(note.clone(), context.codex.clone(), &context.disk, cx));
        let subscriptions = vec![
            cx.subscribe(&summary, |this, _, _: &SummaryEnded, cx| this.summary_ended(cx)),
            cx.observe(&summary, |this, _, cx| this.changed(cx)),
            cx.observe(&titler, |this, _, cx| this.changed(cx)),
            cx.observe(&files, |this, _, cx| this.changed(cx)),
        ];
        Self { note, context, summary, titler, files, is_summary_outdated: false, _subscriptions: subscriptions }
    }

    pub fn summary(&self) -> &Entity<Summary> {
        &self.summary
    }

    pub fn files(&self) -> &Entity<Files> {
        &self.files
    }

    /// Whether sound is coming in.
    pub fn is_capturing(&self, _cx: &App) -> bool {
        false
    }

    /// Why the note can't be moved right now. The user would lose something.
    pub fn reason_to_stay(&self, cx: &App) -> Option<&'static str> {
        let files = self.files.read(cx);
        if self.summary.read(cx).is_writing() {
            Some("Its AI notes are being written. Try again in a moment.")
        } else if files.is_copying() {
            Some("Files are being added to it. Try again in a moment.")
        } else if files.is_converting() {
            Some("Its files are being converted. Try again in a moment.")
        } else {
            None
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.titler.read(cx).has_title()
            && self.reason_to_stay(cx).is_none()
            && let Some(title) = self.titler.update(cx, |titler, _| titler.take_title())
        {
            cx.emit(NoteJobsEvent::Titled(title));
        }
    }
}

/// AI notes and the title.
impl NoteJobs {
    /// Everything that was said is in the transcript now.
    pub fn transcript_ended(&mut self, cx: &mut Context<Self>) {
        let has_cues = Transcript::load(&self.note.transcript_file()).is_ok_and(|transcript| transcript.has_cues());
        if !has_cues || self.is_capturing(cx) || !self.context.codex.read(cx).is_connected() {
            return;
        }
        let settings = self.context.settings.read(cx).current().clone();
        if settings.ai_notes_enabled {
            self.write_summary(false, cx);
        }
        if settings.note_title_enabled && operations::is_default_note_name(self.note.name().as_str()) {
            let (jobs, note) = (self.context.codex.read(cx).jobs().clone(), self.note.clone());
            self.titler.update(cx, |titler, cx| titler.start(&jobs, note, cx));
        }
    }

    /// Whether AI notes can be written at the user's request.
    pub fn can_write_summary(&self, cx: &App) -> bool {
        !self.summary.read(cx).is_writing()
            && !self.is_capturing(cx)
            && self.context.codex.read(cx).is_connected()
            && self.context.settings.read(cx).current().ai_notes_enabled
    }

    /// Brings the AI notes up to date, or starts over and drops what is there.
    pub fn write_summary(&mut self, from_scratch: bool, cx: &mut Context<Self>) {
        if self.summary.read(cx).is_writing() {
            self.is_summary_outdated = true;
            return;
        }
        Documents::save_all(cx);
        let jobs = self.context.codex.read(cx).jobs().clone();
        self.summary.update(cx, |summary, cx| summary.start(&jobs, from_scratch, cx));
    }

    fn summary_ended(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.is_summary_outdated) && self.can_write_summary(cx) {
            self.write_summary(false, cx);
        }
    }

    /// Whether to offer writing the first AI notes, once something was said.
    pub fn offers_summary(&self, cx: &App) -> bool {
        !self.is_capturing(cx) && self.context.settings.read(cx).current().ai_notes_enabled
    }
}
