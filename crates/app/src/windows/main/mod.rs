//! The main window: the notes on the left, the open note on its sheet of paper, and its
//! transcript on the right.

mod account;
mod columns;
mod empty;
mod footer;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{ResizableState, ResizeHandleState, h_resizable, resizable_panel};
use gpui_kit::component::{ActiveTheme as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, Styled as _, Subscription, Task, Window, div, px, size,
};
use simbi_core::NoteFolder;
use simbi_core::tree::NodeKind;

use columns::{PAPER_MIN, SIDEBAR_WIDTH, SideColumns, TRANSCRIPT_WIDTH, WINDOW_MIN};
use footer::Footer;

use crate::app::Simbi;
use crate::documents::Documents;
use crate::jobs::Recorder;
use crate::library::{Library, LibraryEvent, Move, Sidebar};
use crate::menus::{NewFolder, NewNote, PlayPause, ShowChats, SkipBack, SkipForward, ToggleSidebar, ToggleTranscript};
use crate::note::{NoteSnapshot, NoteView, NoteViewEvent};
use crate::transcript::{Player, turn_to_recording};
use crate::ui::icon_button;
use crate::windows::{Shape, Subject, frame, placement, show, show_chats};

/// Brings the main window to the front, and opens it if it was closed.
pub fn show_main(cx: &mut App) {
    let min_size = size(WINDOW_MIN, px(460.));
    let place = placement::load(&Simbi::global(cx).defaults, min_size, cx);
    let shape = Shape { place, ..Shape::new("Simbi", size(px(1180.), px(760.)), min_size) };
    show(Subject::Main, shape, cx, |window, cx| cx.new(|cx| MainWindow::new(window, cx)));
}

/// Creates a note and shows it, also when Simbi has no windows.
pub fn show_new_note(cx: &mut App) -> Option<NoteFolder> {
    show_main(cx);
    let library = Simbi::global(cx).library.clone();
    library.update(cx, |library, cx| library.create_note(None, cx))
}

/// Creates a note, shows it and starts to record into it.
pub fn record_new_note(cx: &mut App) {
    let Some(note) = show_new_note(cx) else { return };
    let jobs = Simbi::global(cx).jobs.clone().update(cx, |jobs, cx| jobs.of(&note, cx));
    let recorder = jobs.read(cx).recorder().clone();
    recorder.update(cx, Recorder::start);
}

struct MainWindow {
    library: Entity<Library>,
    sidebar: Entity<Sidebar>,
    footer: Entity<Footer>,
    note: Option<Entity<NoteView>>,
    /// The note the user picked last is being read. The one before it stays until then.
    loading: Option<Task<()>>,
    is_sidebar_shown: bool,
    is_transcript_shown: bool,
    columns: Entity<ResizableState>,
    _subscriptions: Vec<Subscription>,
    _note_subscription: Option<Subscription>,
}

impl MainWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let library = Simbi::global(cx).library.clone();
        let sidebar = cx.new(|cx| Sidebar::new(library.clone(), cx));
        window.focus(&sidebar.focus_handle(cx), cx);
        let subscriptions = vec![
            cx.subscribe_in(&library, window, Self::library_event),
            cx.observe(&library, |_, _, cx| cx.notify()),
            // Closing the window enters a title that is being typed.
            cx.on_release(|this, cx| this.library.update(cx, Library::apply_typed_name)),
            cx.observe_window_bounds(window, |_, window, cx| placement::save(&Simbi::global(cx).defaults, window, cx)),
        ];
        let mut this = Self {
            library,
            sidebar,
            footer: cx.new(Footer::new),
            note: None,
            loading: None,
            is_sidebar_shown: true,
            is_transcript_shown: true,
            columns: cx.new(|_| ResizableState::default()),
            _subscriptions: subscriptions,
            _note_subscription: None,
        };
        // The window may be opened again while a note is still open.
        this.load(window, cx);
        this
    }

    fn library_event(
        &mut self,
        _: &Entity<Library>,
        event: &LibraryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            LibraryEvent::Opened => self.load(window, cx),
            LibraryEvent::Moved(moved) => self.follow(moved, window, cx),
            LibraryEvent::Failed(failure) => {
                let failure = failure.clone();
                window.open_alert_dialog(cx, move |alert, _, _| {
                    alert.title(failure.title.clone()).description(failure.reason.clone())
                });
            }
        }
    }

    /// Reads the item that is open now and shows it.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Documents::save_all(cx);
        let node = self.library.read(cx).open_node().filter(|node| matches!(node.kind, NodeKind::Note));
        let Some(note) = node.map(|node| NoteFolder::new(&node.path)) else {
            (self.note, self.loading) = (None, None);
            cx.notify();
            return;
        };
        let reading = cx.background_spawn(async move { NoteSnapshot::read(note) });
        self.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let snapshot = reading.await;
            // The window may be closed by now.
            _ = this.update_in(cx, |this, window, cx| this.show_note(snapshot, window, cx));
        }));
    }

    fn show_note(&mut self, snapshot: NoteSnapshot, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = None;
        let note = cx.new(|cx| NoteView::new(snapshot, window, cx));
        self._note_subscription = Some(cx.subscribe(&note, |this, _, event, cx| match event {
            NoteViewEvent::TranscriptWanted => {
                this.is_transcript_shown = true;
                cx.notify();
            }
        }));
        if self.library.update(cx, |library, _| library.wants_name()) {
            note.update(cx, |note, cx| note.edit_title(window, cx));
        }
        self.note = Some(note);
        cx.notify();
    }

    fn follow(&mut self, moved: &Move, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            // It may have been read from its old place.
            self.load(window, cx);
        } else if let Some(note) = &self.note {
            note.update(cx, |note, cx| {
                if let Some(path) = moved.apply(note.note().path()) {
                    note.moved(NoteFolder::new(path), window, cx);
                }
            });
        }
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.is_sidebar_shown = !self.is_sidebar_shown;
        cx.notify();
    }

    fn toggle_transcript(&mut self, _: &ToggleTranscript, _: &mut Window, cx: &mut Context<Self>) {
        self.is_transcript_shown = !self.is_transcript_shown;
        cx.notify();
    }

    /// Does with the recording of the open note what a key asks for. Without a recording the key
    /// goes on to whoever else wants it.
    fn control_player(
        &mut self,
        act: fn(&mut Player, &mut Context<Player>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.note.as_ref().map(|note| note.read(cx).panel());
        let Some(player) = panel.and_then(|panel| panel.read(cx).player(cx)) else { return cx.propagate() };
        if self.sidebar.focus_handle(cx).is_focused(window) {
            turn_to_recording(window, cx);
        }
        player.update(cx, act);
    }

    fn chat(&mut self, _: &ShowChats, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(note) = &self.note {
            let note = note.read(cx).note().clone();
            show_chats(&note, cx);
        }
    }

    fn new_folder(&mut self, _: &NewFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.is_sidebar_shown = true;
        self.sidebar.update(cx, |sidebar, cx| sidebar.create_folder(None, window, cx));
        cx.notify();
    }
}

/// Drawing.
impl MainWindow {
    fn render_title_bar(&self, cx: &App) -> impl IntoElement {
        let new_note = icon_button("new-note", IconName::SquarePen, "New note")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(NewNote), cx));
        let sidebar = icon_button("toggle-sidebar", IconName::PanelLeft, "Show or hide the sidebar")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx));
        let transcript = icon_button("toggle-transcript", IconName::PanelRight, "Show or hide the transcript")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleTranscript), cx));
        let chat = icon_button("chat", IconName::MessageSquare, "Chat about this note")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowChats), cx));
        TitleBar::new()
            .border_0()
            .bg(cx.theme().sidebar)
            .child(h_flex().gap_1().child(sidebar).child(new_note))
            .child(h_flex().pr_2().gap_1().when(self.note.is_some(), |actions| actions.child(chat).child(transcript)))
    }

    fn render_paper(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // The sidebar keeps its own distance.
        div().size_full().pb_2().pr_1().when(!self.is_sidebar_shown, |desk| desk.pl_1()).child(
            div().size_full().rounded(theme.radius_lg).border_1().border_color(theme.border).bg(theme.background).map(
                |paper| match &self.note {
                    Some(note) => paper.child(note.clone()),
                    // Something is about to be there.
                    None if self.loading.is_some() => paper,
                    None => paper.child(empty::render(cx)),
                },
            ),
        )
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let transcript = self.note.as_ref().map(|note| note.read(cx).panel().clone());
        let is_transcript_shown = self.is_transcript_shown && transcript.is_some();
        // The widths the user gave the columns. They have them again once there is room.
        let sidebar_width = self.columns.read(cx).sizes().first().copied().unwrap_or(SIDEBAR_WIDTH);
        let sides = SideColumns::in_window(
            window.viewport_size().width,
            self.is_sidebar_shown.then_some(sidebar_width),
            is_transcript_shown,
        );
        let columns = h_resizable("columns")
            .with_state(&self.columns)
            // The paper's own edge separates the columns. A line shows only where it can be moved.
            .with_handle_appearance(Rc::new(|handle, _, cx| {
                let is_idle = handle.state() == ResizeHandleState::Idle;
                Some(div().size_full().when(!is_idle, |line| line.bg(cx.theme().ring)).into_any_element())
            }))
            .child(
                resizable_panel()
                    .size(SIDEBAR_WIDTH)
                    .size_range(sides.sidebar)
                    .fixed()
                    .visible(self.is_sidebar_shown)
                    .child(
                        v_flex()
                            .size_full()
                            .child(div().flex_1().min_h_0().child(self.sidebar.clone()))
                            .child(self.footer.clone()),
                    ),
            )
            .child(resizable_panel().size_range(PAPER_MIN..Pixels::MAX).child(self.render_paper(cx)))
            .child(
                resizable_panel()
                    .size(TRANSCRIPT_WIDTH)
                    .size_range(sides.transcript)
                    .fixed()
                    .visible(is_transcript_shown)
                    .children(transcript),
            );
        frame("main", window, cx)
            .key_context("Main")
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_transcript))
            .on_action(cx.listener(|this, _: &PlayPause, window, cx| this.control_player(Player::toggle, window, cx)))
            .on_action(cx.listener(|this, _: &SkipBack, window, cx| this.control_player(Player::skip_back, window, cx)))
            .on_action(
                cx.listener(|this, _: &SkipForward, window, cx| this.control_player(Player::skip_forward, window, cx)),
            )
            .on_action(cx.listener(Self::new_folder))
            .on_action(cx.listener(Self::chat))
            .child(self.render_title_bar(cx))
            .child(div().flex_1().min_h_0().child(columns))
    }
}
