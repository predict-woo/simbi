//! Everything that works on one note, and what one part means for the others.

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Subscription};
use simbi_core::{NoteFolder, Transcript, operations};

use super::JobContext;
use super::files::Files;
use super::importer::{Importer, ImporterEvent};
use super::recorder::{Recorder, RecorderEvent};
use super::summary::{Summary, SummaryEnded};
use super::title::Titler;
use super::transcriber::{Transcribed, Transcriber};
use crate::app::Foundation;
use crate::documents::Documents;

/// The jobs of one note. They go on when the note is closed, and end when it is moved.
pub struct NoteJobs {
    note: NoteFolder,
    context: JobContext,
    transcriber: Entity<Transcriber>,
    recorder: Entity<Recorder>,
    importer: Entity<Importer>,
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

/// What was going on in a note and doesn't pick itself up again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unfinished {
    Recording,
    AiNotes,
}

impl NoteJobs {
    pub fn new(note: NoteFolder, context: JobContext, cx: &mut Context<Self>) -> Self {
        let transcriber = cx.new(|cx| Transcriber::new(note.clone(), &context.sound, cx));
        let transcription = transcriber.read(cx).transcription().clone();
        let recorder = cx.new(|_| Recorder::new(note.clone(), context.clone(), transcription.clone()));
        let importer = cx.new(|_| Importer::new(note.clone(), context.clone(), transcription));
        let is_made_up = Foundation::global(cx).flags.preview.as_ref().is_some_and(|preview| preview.summary_loading);
        let summary = cx.new(|_| if is_made_up { Summary::made_up(note.clone()) } else { Summary::new(note.clone()) });
        let titler = cx.new(|_| Titler::default());
        let files = cx.new(|cx| Files::new(note.clone(), context.clone(), cx));
        let subscriptions = vec![
            cx.subscribe(&transcriber, |this, _, _: &Transcribed, cx| this.transcript_ended(cx)),
            cx.subscribe(&recorder, |this, _, event, cx| match event {
                RecorderEvent::Changed => this.sound_changed(cx),
                RecorderEvent::SessionEnded => this.transcriber.update(cx, Transcriber::wait_for_end),
            }),
            cx.subscribe(&importer, |this, _, event, cx| match event {
                ImporterEvent::Changed => this.sound_changed(cx),
                ImporterEvent::Imported => this.transcriber.update(cx, Transcriber::wait_for_end),
            }),
            cx.subscribe(&summary, |this, _, _: &SummaryEnded, cx| this.summary_ended(cx)),
            cx.observe(&transcriber, |this, _, cx| this.changed(cx)),
            cx.observe(&summary, |this, _, cx| this.changed(cx)),
            cx.observe(&titler, |this, _, cx| this.changed(cx)),
            cx.observe(&files, |this, _, cx| this.changed(cx)),
        ];
        Self {
            note,
            context,
            transcriber,
            recorder,
            importer,
            summary,
            titler,
            files,
            is_summary_outdated: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn note(&self) -> &NoteFolder {
        &self.note
    }

    pub fn transcriber(&self) -> &Entity<Transcriber> {
        &self.transcriber
    }

    pub fn recorder(&self) -> &Entity<Recorder> {
        &self.recorder
    }

    pub fn importer(&self) -> &Entity<Importer> {
        &self.importer
    }

    pub fn summary(&self) -> &Entity<Summary> {
        &self.summary
    }

    pub fn files(&self) -> &Entity<Files> {
        &self.files
    }

    /// Whether more is about to be said, so that it is too early for conclusions.
    pub fn is_listening(&self, cx: &App) -> bool {
        self.recorder.read(cx).is_active() || self.importer.read(cx).is_active()
    }

    /// Whether a recording is running, or an imported file isn't part of the note's audio yet.
    pub fn is_saving_sound(&self, cx: &App) -> bool {
        self.recorder.read(cx).is_active() || self.importer.read(cx).is_writing_audio()
    }

    /// Whether anything is going on that leads somewhere by itself. What only waits, for a
    /// connection for example, goes on with the next launch just as well.
    pub fn is_working(&self, cx: &App) -> bool {
        self.reason_to_stay(cx).is_some()
            || self.transcriber.read(cx).is_working()
            || self.recorder.read(cx).is_fixing()
            || self.titler.read(cx).is_working()
    }

    /// Why the note can't be moved right now. The user would lose something.
    pub fn reason_to_stay(&self, cx: &App) -> Option<&'static str> {
        let files = self.files.read(cx);
        if self.recorder.read(cx).is_active() {
            Some("It is being recorded. Stop the recording first.")
        } else if self.importer.read(cx).is_active() {
            Some("A file is being imported into it. Wait for the import to finish.")
        } else if self.summary.read(cx).is_writing() {
            Some("Its AI notes are being written. Try again in a moment.")
        } else if files.is_copying() {
            Some("Files are being added to it. Try again in a moment.")
        } else if files.is_converting() {
            Some("Its files are being converted. Try again in a moment.")
        } else {
            None
        }
    }

    pub fn unfinished(&self, cx: &App) -> Option<Unfinished> {
        if self.recorder.read(cx).is_active() {
            // The AI notes follow by themselves.
            Some(Unfinished::Recording)
        } else {
            self.summary.read(cx).is_writing().then_some(Unfinished::AiNotes)
        }
    }

    /// Goes on with what the jobs before these had to break off.
    pub fn resume(&mut self, unfinished: Unfinished, cx: &mut Context<Self>) {
        match unfinished {
            Unfinished::Recording => self.recorder.update(cx, Recorder::start),
            Unfinished::AiNotes => self.write_summary(false, cx),
        }
    }

    fn sound_changed(&mut self, cx: &mut Context<Self>) {
        if self.is_listening(cx) {
            // The title may no longer fit in the end.
            self.titler.update(cx, |titler, _| titler.cancel());
        }
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        // Renaming moves the folder that all of them work in.
        if self.titler.read(cx).has_title()
            && !self.recorder.read(cx).is_fixing()
            && self.reason_to_stay(cx).is_none()
            && let Some(title) = self.titler.update(cx, |titler, _| titler.take_title())
        {
            cx.emit(NoteJobsEvent::Titled(title));
        }
    }
}

/// AI notes and the title.
impl NoteJobs {
    /// Draws the conclusions, once everything that was said is in the transcript.
    pub(super) fn transcript_ended(&mut self, cx: &mut Context<Self>) {
        let has_cues = Transcript::load(&self.note.transcript_file()).is_ok_and(|transcript| transcript.has_cues());
        if !has_cues || self.is_listening(cx) || !self.context.codex.read(cx).is_connected() {
            return;
        }
        let settings = self.context.settings.read(cx).current().clone();
        if settings.ai_notes_enabled {
            self.write_summary(false, cx);
        }
        if settings.note_title_enabled && operations::is_default_note_name(self.note.name().as_str()) {
            let (agents, note) = (self.context.agents.clone(), self.note.clone());
            self.titler.update(cx, |titler, cx| titler.start(agents, note, cx));
        }
    }

    /// Whether AI notes can be written at the user's request.
    pub fn can_write_summary(&self, cx: &App) -> bool {
        !self.summary.read(cx).is_writing()
            && !self.is_listening(cx)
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
        let agents = self.context.agents.clone();
        self.summary.update(cx, |summary, cx| summary.start(agents, from_scratch, cx));
    }

    fn summary_ended(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.is_summary_outdated) && self.can_write_summary(cx) {
            self.write_summary(false, cx);
        }
    }

    /// Whether to offer writing the first AI notes, once something was said.
    pub fn offers_summary(&self, cx: &App) -> bool {
        !self.is_listening(cx) && self.context.settings.read(cx).current().ai_notes_enabled
    }
}
