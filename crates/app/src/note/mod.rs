//! The open note: its title, what the user and Codex wrote, and its files.

mod files;
mod links;
mod snapshot;
mod title;

use std::mem;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, div, text,
};
use simbi_core::NoteFolder;
use simbi_core::transcript::citation;
use simbi_editor::{
    CurrentMoment, LinkTarget, LinkTargets, MarkdownPage, PAGE_INSET, PAGE_WIDTH, PageEvent, PageOptions,
};

use crate::app::Simbi;
use crate::documents::{Document, trouble_banner};
use crate::jobs::{NoteJobs, Summary, SummaryState};
use crate::library::Library;
use crate::transcript::{Transcript, TranscriptPanel, turn_to_recording};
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
    /// What the jobs were doing when they were last looked at.
    activity: Activity,
    _subscriptions: Vec<Subscription>,
    /// Replaced together with the jobs.
    _jobs_subscription: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    MyNotes,
    AiNotes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Activity {
    is_listening: bool,
    is_writing: bool,
}

impl Activity {
    fn of(jobs: &Entity<NoteJobs>, cx: &App) -> Self {
        Self { is_listening: jobs.read(cx).is_listening(cx), is_writing: is_writing(jobs, cx) }
    }
}

impl NoteView {
    pub fn new(snapshot: NoteSnapshot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let NoteSnapshot { note, my_notes, ai_notes, transcript } = snapshot;
        let Simbi { disk, library, jobs, codex, .. } = Simbi::global(cx).clone();
        let jobs = jobs.update(cx, |jobs, cx| jobs.of(&note, cx));

        let title = cx.new(|cx| TitleField::new(note.name().as_str().to_owned().into(), window, cx));
        let transcript = cx.new(|cx| Transcript::new(note.clone(), transcript, &disk, cx));
        let panel = cx.new(|cx| TranscriptPanel::new(&note, transcript.clone(), jobs.clone(), window, cx));
        let current_moment: CurrentMoment = Rc::new({
            let panel = panel.clone();
            move |cx| panel.read(cx).moment(cx).map(|moment| citation::render(moment).into())
        });
        let link_targets: LinkTargets = Rc::new({
            let this = cx.weak_entity();
            move |cx| this.upgrade().map(|this| this.read(cx).other_notes(cx)).unwrap_or_default()
        });
        let mut document = |path: PathBuf, text, label: &'static str| {
            let options = PageOptions {
                label: label.into(),
                is_known_target: |target| citation::parse(target).is_some(),
                current_moment: Some(current_moment.clone()),
                link_targets: Some(link_targets.clone()),
                ..PageOptions::default()
            };
            cx.new(|cx| Document::new(path, text, options, &disk, window, cx))
        };
        let my_notes = document(note.note_file(), my_notes, "My notes");
        let ai_notes = document(note.summary_file(), ai_notes, "AI notes");
        let files = cx.new(|cx| FileShelf::new(note.clone(), jobs.read(cx).files().clone(), cx));
        let subscriptions = vec![
            cx.subscribe_in(&title, window, Self::title_changed),
            cx.subscribe_in(&my_notes.read(cx).editor().clone(), window, Self::page_event),
            cx.subscribe_in(&ai_notes.read(cx).editor().clone(), window, Self::page_event),
            cx.observe(&my_notes, |_, _, cx| cx.notify()),
            cx.observe(&ai_notes, |_, _, cx| cx.notify()),
            cx.observe(&transcript, |_, _, cx| cx.notify()),
            cx.observe(&codex, |_, _, cx| cx.notify()),
        ];
        let activity = Activity::of(&jobs, cx);
        ai_notes.update(cx, |document, cx| document.set_locked(activity.is_writing, cx));
        let page = if ai_notes.read(cx).exists() && !activity.is_listening { Page::AiNotes } else { Page::MyNotes };
        let jobs_subscription = cx.observe_in(&jobs, window, |this, _, window, cx| this.jobs_changed(window, cx));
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
            activity,
            _subscriptions: subscriptions,
            _jobs_subscription: jobs_subscription,
        }
    }

    /// Shows what the user will want to see when a job starts.
    fn jobs_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Activity::of(&self.jobs, cx);
        let before = mem::replace(&mut self.activity, now);
        if now.is_listening && !before.is_listening {
            self.show(Page::MyNotes, window, cx);
        } else if now.is_writing && !before.is_writing && !self.my_notes.read(cx).is_being_edited(cx) {
            self.show(Page::AiNotes, window, cx);
        }
        self.ai_notes.update(cx, |document, cx| {
            // Codex is about to replace the text.
            document.set_locked(now.is_writing, cx);
            if before.is_writing && !now.is_writing {
                document.read(cx);
            }
        });
        cx.notify();
    }

    /// Turns to `page`. If the user was in the text of the other one, they are in this one now.
    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let was_in_text = self.editor(cx).contains_focused(window, cx);
        self.page = page;
        if was_in_text {
            window.focus(&self.editor(cx), cx);
        }
        cx.notify();
    }

    /// The text that is shown.
    fn editor(&self, cx: &App) -> FocusHandle {
        self.document(cx).read(cx).editor().focus_handle(cx)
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
        self.transcript.update(cx, |transcript, cx| transcript.moved(note.clone(), cx));

        let jobs = Simbi::global(cx).jobs.clone();
        self.jobs = jobs.update(cx, |jobs, cx| jobs.of(&note, cx));
        self._jobs_subscription =
            cx.observe_in(&self.jobs, window, |this, _, window, cx| this.jobs_changed(window, cx));
        self.jobs_changed(window, cx);
        let files = self.jobs.read(cx).files().clone();
        self.files.update(cx, |shelf, cx| shelf.moved(note.clone(), files, cx));
        self.panel.update(cx, |panel, cx| panel.moved(&note, self.jobs.clone(), cx));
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
            TitleEvent::Typed(title) => {
                self.library.update(cx, |library, _| library.set_typed_name(self.note.path(), title.clone()));
            }
            TitleEvent::Entered(title) => {
                self.library.update(cx, |library, cx| library.rename(self.note.path(), title, cx));
            }
            TitleEvent::Left => window.focus(&self.editor(cx), cx),
        }
    }

    fn page_event(&mut self, _: &Entity<MarkdownPage>, event: &PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PageEvent::Changed | PageEvent::Save => {}
            PageEvent::TargetClicked(target) => match citation::parse(target) {
                Some(position) => {
                    turn_to_recording(window, cx);
                    self.panel.update(cx, |panel, cx| panel.go_to(position, cx));
                    cx.emit(NoteViewEvent::TranscriptWanted);
                }
                None => links::open_named(target, window, cx),
            },
            PageEvent::FileClicked(path) => links::open_file(path, window, cx),
            PageEvent::FilesAdded(files) => {
                self.files.update(cx, |shelf, cx| shelf.attach(files.clone(), cx));
            }
            PageEvent::AppLinkClicked(link) => links::ask_to_open(link.clone(), window, cx),
        }
    }

    /// What `@` offers a link to.
    fn other_notes(&self, cx: &App) -> Vec<LinkTarget> {
        let library = self.library.read(cx);
        links::other_notes(library.tree(), library.home().root(), self.note.path())
    }

    /// Whether there are AI notes, or there is something to say about them.
    fn has_ai_page(&self, cx: &App) -> bool {
        let ai_notes = self.ai_notes.read(cx);
        ai_notes.exists()
            || !matches!(self.jobs.read(cx).summary().read(cx).state(), SummaryState::Idle)
            // They have just been written.
            || (self.page == Page::AiNotes && ai_notes.is_being_read())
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
            .on_click(cx.listener(|this, index, window, cx| {
                // The keyboard goes on from the tab it chose. A click only turns the page.
                if !window.last_input_was_keyboard() {
                    window.blur(cx);
                }
                this.show(if *index == Page::AiNotes as usize { Page::AiNotes } else { Page::MyNotes }, window, cx);
            }));
        let can_start_over = page == Page::AiNotes && !jobs.is_listening(cx);
        let row = h_flex()
            .flex_wrap()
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
            .when(!Simbi::global(cx).codex.read(cx).is_connected(), |button| {
                button.tooltip("Codex writes them, once you are signed in to ChatGPT")
            })
            .on_click(cx.listener(move |this, _, _, cx| this.write_summary(from_scratch, cx)))
    }

    fn render_summary_failure(&self, cx: &mut Context<Self>) -> Option<Banner> {
        let jobs = self.jobs.read(cx);
        let has_failed = matches!(jobs.summary().read(cx).state(), SummaryState::Failed);
        (self.page(cx) == Page::AiNotes && has_failed).then(|| {
            let summary = jobs.summary().clone();
            let banner = Banner::new("AI notes couldn't be written.")
                .on_dismiss(move |cx| summary.update(cx, Summary::forget_failure));
            banner.when(jobs.can_write_summary(cx), |banner| {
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
                // Stands in for the text that is about to be there.
                .track_focus(&self.editor(cx))
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .text_sm()
                .child(Spinner::new())
                .child(text!("Writing your AI notes"))
                .child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(text!("They are made from the transcript and your own notes.")),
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
    div().w_full().max_w(PAGE_WIDTH + PAGE_INSET * 2.).mx_auto().px(PAGE_INSET)
}

impl Render for NoteView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let banners = [trouble_banner(self.document(cx), cx), self.render_summary_failure(cx)];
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
