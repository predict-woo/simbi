//! The open note: its title, what the user and Codex wrote, and its files.

mod files;
mod snapshot;
mod title;

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, div,
};
use simbi_core::NoteFolder;
use simbi_core::transcript::citation;
use simbi_editor::{COLUMN_WIDTH, Editor, EditorEvent, EditorOptions, PAGE_INSET};

use crate::app::Simbi;
use crate::documents::{Document, Trouble};
use crate::jobs::{NoteJobs, SummaryState};
use crate::library::Library;
use crate::transcript::{Transcript, TranscriptPanel};
use crate::ui::Banner;

use files::FileShelf;
pub use snapshot::NoteSnapshot;
use title::{TitleEvent, TitleField};

/// One note with everything that shows it. It stays the same when the note is renamed or
/// moved, so the user can go on typing.
pub struct NoteView {
    note: NoteFolder,
    library: Entity<Library>,
    jobs: Entity<NoteJobs>,
    title: Entity<TitleField>,
    my_notes: Entity<Document>,
    ai_notes: Entity<Document>,
    files: Entity<FileShelf>,
    transcript: Entity<Transcript>,
    panel: Entity<TranscriptPanel>,
    page: Page,
    _subscriptions: Vec<Subscription>,
    /// Replaced together with the jobs.
    _jobs_subscription: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    MyNotes,
    AiNotes,
}

impl NoteView {
    pub fn new(snapshot: NoteSnapshot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let NoteSnapshot { note, my_notes, ai_notes, transcript } = snapshot;
        let Simbi { disk, library, jobs, .. } = Simbi::global(cx).clone();
        let jobs = jobs.update(cx, |jobs, cx| jobs.of(&note, cx));

        let title = cx.new(|cx| TitleField::new(note.name().as_str().to_owned().into(), window, cx));
        let mut document = |path: PathBuf, text, placeholder: &'static str| {
            let options = EditorOptions {
                folder: note.path().to_owned(),
                placeholder: placeholder.into(),
                is_known_target: |target| citation::parse(target).is_some(),
                ..EditorOptions::default()
            };
            cx.new(|cx| Document::new(path, text, options, &disk, window, cx))
        };
        let my_notes = document(note.note_file(), my_notes, "Write anything");
        let ai_notes = document(note.summary_file(), ai_notes, "");
        let files = cx.new(|cx| FileShelf::new(note.clone(), jobs.read(cx).files().clone(), cx));
        let transcript = cx.new(|cx| Transcript::new(note.clone(), transcript, &disk, cx));
        let panel = cx.new(|cx| TranscriptPanel::new(note.clone(), transcript.clone(), jobs.clone(), window, cx));

        let subscriptions = vec![
            cx.subscribe_in(&title, window, Self::title_changed),
            cx.subscribe(&my_notes.read(cx).editor().clone(), Self::follow_link),
            cx.subscribe(&ai_notes.read(cx).editor().clone(), Self::follow_link),
            cx.observe(&my_notes, |_, _, cx| cx.notify()),
            cx.observe(&ai_notes, |_, _, cx| cx.notify()),
            cx.observe(&transcript, |_, _, cx| cx.notify()),
        ];
        let page =
            if ai_notes.read(cx).exists() && !jobs.read(cx).is_capturing(cx) { Page::AiNotes } else { Page::MyNotes };
        let jobs_subscription = Self::follow_jobs(&jobs, cx);
        Self {
            note,
            library,
            jobs,
            title,
            my_notes,
            ai_notes,
            files,
            transcript,
            panel,
            page,
            _subscriptions: subscriptions,
            _jobs_subscription: jobs_subscription,
        }
    }

    /// Shows what the user will want to see when a job starts.
    fn follow_jobs(jobs: &Entity<NoteJobs>, cx: &mut Context<Self>) -> Subscription {
        let (mut was_writing, mut was_capturing) = (is_writing(jobs, cx), jobs.read(cx).is_capturing(cx));
        cx.observe(jobs, move |this, jobs, cx| {
            let (is_writing, is_capturing) = (is_writing(&jobs, cx), jobs.read(cx).is_capturing(cx));
            if is_capturing && !was_capturing {
                this.page = Page::MyNotes;
            } else if is_writing && !was_writing {
                this.page = Page::AiNotes;
            }
            // Codex is about to replace the text.
            this.ai_notes.update(cx, |document, cx| document.set_locked(is_writing, cx));
            (was_writing, was_capturing) = (is_writing, is_capturing);
            cx.notify();
        })
    }

    pub fn note(&self) -> &NoteFolder {
        &self.note
    }

    /// The transcript next to the note.
    pub fn panel(&self) -> &Entity<TranscriptPanel> {
        &self.panel
    }

    /// The note is at another path now.
    pub fn moved(&mut self, note: NoteFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.title.update(cx, |title, cx| title.set_title(note.name().as_str().to_owned().into(), window, cx));
        self.my_notes.update(cx, |document, cx| document.moved(note.note_file(), cx));
        self.ai_notes.update(cx, |document, cx| document.moved(note.summary_file(), cx));
        self.transcript.update(cx, |transcript, _| transcript.moved(note.clone()));

        let jobs = Simbi::global(cx).jobs.clone();
        self.jobs = jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
        self._jobs_subscription = Self::follow_jobs(&self.jobs, cx);
        let files = self.jobs.read(cx).files().clone();
        self.files.update(cx, |shelf, cx| shelf.moved(note.clone(), files, cx));
        self.panel.update(cx, |panel, cx| panel.moved(note.clone(), self.jobs.clone(), cx));
        self.note = note;
        cx.notify();
    }

    /// Asks for a title, as for a note that was just created.
    pub fn edit_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.title.update(cx, |title, cx| title.edit(window, cx));
    }

    fn title_changed(
        &mut self,
        _: &Entity<TitleField>,
        event: &TitleEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TitleEvent::Entered(title) => {
                self.library.update(cx, |library, cx| library.rename(self.note.path(), title, cx));
            }
            TitleEvent::Left => {
                let editor = self.document(cx).read(cx).editor().focus_handle(cx);
                window.focus(&editor, cx);
            }
        }
    }

    /// A `[[12:34]]` in the text leads to that place in the transcript.
    fn follow_link(&mut self, _: Entity<Editor>, event: &EditorEvent, cx: &mut Context<Self>) {
        if let EditorEvent::TargetClicked(target) = event
            && let Some(position) = citation::parse(target)
        {
            self.panel.update(cx, |panel, cx| panel.go_to(position, cx));
            cx.emit(NoteViewEvent::TranscriptWanted);
        }
    }

    /// Whether there are AI notes, or there is something to say about them.
    fn has_ai_page(&self, cx: &App) -> bool {
        self.ai_notes.read(cx).exists() || !matches!(self.jobs.read(cx).summary().read(cx).state(), SummaryState::Idle)
    }

    fn page(&self, cx: &App) -> Page {
        if self.has_ai_page(cx) { self.page } else { Page::MyNotes }
    }

    fn document(&self, cx: &App) -> &Entity<Document> {
        match self.page(cx) {
            Page::MyNotes => &self.my_notes,
            Page::AiNotes => &self.ai_notes,
        }
    }

    fn write_summary(&mut self, from_scratch: bool, cx: &mut Context<Self>) {
        self.jobs.update(cx, |jobs, cx| {
            if jobs.can_write_summary(cx) {
                jobs.write_summary(from_scratch, cx);
            }
        });
    }
}

pub enum NoteViewEvent {
    /// The user clicked something that is shown in the transcript.
    TranscriptWanted,
}

impl EventEmitter<NoteViewEvent> for NoteView {}

fn is_writing(jobs: &Entity<NoteJobs>, cx: &App) -> bool {
    jobs.read(cx).summary().read(cx).is_writing()
}

/// Drawing.
impl NoteView {
    /// The two pages, once there are two, and what can be done about the AI notes.
    fn render_pages(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let jobs = self.jobs.read(cx);
        if !self.has_ai_page(cx) {
            let has_speech = self.transcript.read(cx).content().has_speech();
            return (has_speech && jobs.offers_summary(cx)).then(|| {
                h_flex().child(self.summary_button("Write AI notes", false, cx).outline()).into_any_element()
            });
        }
        let page = self.page(cx);
        let pages = TabBar::new("pages")
            .segmented()
            .small()
            .selected_index(page as usize)
            .child(Tab::new().label("My notes"))
            .child(Tab::new().label("AI notes"))
            .on_click(cx.listener(|this, index, _, cx| {
                this.page = if *index == Page::AiNotes as usize { Page::AiNotes } else { Page::MyNotes };
                cx.notify();
            }));
        let can_start_over = page == Page::AiNotes && !jobs.is_capturing(cx);
        let row = h_flex()
            .gap_2()
            .child(pages)
            .when(can_start_over, |row| row.child(self.summary_button("Write again", true, cx).ghost()));
        Some(row.into_any_element())
    }

    fn summary_button(&self, label: &'static str, from_scratch: bool, cx: &mut Context<Self>) -> Button {
        let jobs = self.jobs.read(cx);
        let is_writing = is_writing(&self.jobs, cx);
        Button::new("write-summary")
            .small()
            .icon(Icon::new(IconName::Sparkles))
            .label(if is_writing { "Writing…" } else { label })
            .loading(is_writing)
            .disabled(!is_writing && !jobs.can_write_summary(cx))
            .on_click(cx.listener(move |this, _, _, cx| this.write_summary(from_scratch, cx)))
    }

    fn render_trouble(&self, cx: &mut Context<Self>) -> Option<Banner> {
        let trouble = self.document(cx).read(cx).trouble()?;
        let document = self.document(cx).clone();
        let button = |id: &'static str, label: &'static str, action: fn(&mut Document, &mut Context<Document>)| {
            let document = document.clone();
            Button::new(id).label(label).outline().on_click(move |_, _, cx| document.update(cx, action))
        };
        Some(match trouble {
            Trouble::Conflict => Banner::new("This file changed outside Simbi while you were editing it.")
                .action(button("take-file", "Use that version", Document::take_file))
                .action(button("keep-edits", "Keep mine", Document::keep_edits)),
            Trouble::SaveFailed => Banner::new("Your latest changes aren't saved. Check that the disk has free space.")
                .action(button("save", "Try again", Document::save)),
            Trouble::Unreadable => Banner::new("This file can't be read as text, so Simbi leaves it alone."),
        })
    }

    fn render_summary_failure(&self, cx: &mut Context<Self>) -> Option<Banner> {
        let jobs = self.jobs.read(cx);
        let has_failed = matches!(jobs.summary().read(cx).state(), SummaryState::Failed);
        (self.page(cx) == Page::AiNotes && has_failed).then(|| {
            Banner::new("AI notes couldn't be written.").when(jobs.can_write_summary(cx), |banner| {
                banner.action(
                    Button::new("retry-summary")
                        .label("Try again")
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| this.write_summary(false, cx))),
                )
            })
        })
    }

    fn render_document(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_first_summary =
            matches!(self.jobs.read(cx).summary().read(cx).state(), SummaryState::Writing { is_first: true, .. });
        if self.page(cx) == Page::AiNotes && is_first_summary {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .text_sm()
                .child(Spinner::new())
                .child("Writing your AI notes")
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child("They are made from the transcript and your own notes."),
                )
                .into_any_element();
        }
        div()
            .size_full()
            .when(self.document(cx).read(cx).is_locked(), |page| page.opacity(0.6))
            .child(self.document(cx).read(cx).editor().clone())
            .into_any_element()
    }
}

/// A row that lines up with the text of the note.
fn column() -> Div {
    div().w_full().max_w(COLUMN_WIDTH + PAGE_INSET * 2.).mx_auto().px(PAGE_INSET)
}

impl Render for NoteView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let banners = [self.render_trouble(cx), self.render_summary_failure(cx)];
        v_flex()
            .id("note")
            .size_full()
            .child(column().pt_6().child(self.title.clone()))
            .children(self.render_pages(cx).map(|pages| column().pt_2().child(pages)))
            .children(banners.into_iter().flatten().map(|banner| column().pt_3().child(banner)))
            .child(div().flex_1().min_h_0().child(self.render_document(cx)))
            .child(self.files.clone())
    }
}
