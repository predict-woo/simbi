//! The main window: the notes on the left, the open note on its sheet of paper, and its
//! transcript on the right.

use std::path::Path;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{ResizableState, ResizeHandleState, h_resizable, resizable_panel};
use gpui_kit::component::{ActiveTheme as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, Focusable as _, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Task, Window, WindowBounds, WindowOptions, div,
    px, size,
};
use simbi_core::NoteFolder;
use simbi_core::tree::NodeKind;

use crate::app::Simbi;
use crate::documents::Documents;
use crate::library::{Library, LibraryEvent, Sidebar};
use crate::menus::{CloseWindow, Minimize, NewFolder, NewNote, ToggleSidebar, ToggleTranscript, Zoom};
use crate::note::{NoteSnapshot, NoteView, NoteViewEvent};
use crate::ui::icon_button;

/// The main window, while it is open.
struct Main(AnyWindowHandle);

impl Global for Main {}

/// Brings the main window to the front, and opens it if it was closed.
pub fn show(cx: &mut App) {
    if let Some(Main(window)) = cx.try_global::<Main>()
        && window.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        return;
    }
    let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(720.), px(460.))),
        ..TitleBar::window_options()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| MainWindow::new(window, cx)));
    cx.spawn(async move |cx| match opened.await {
        Ok((window, _)) => cx.update(|cx| cx.set_global(Main(window))),
        Err(error) => tracing::error!("the main window can't be opened: {error}"),
    })
    .detach();
}

struct MainWindow {
    library: Entity<Library>,
    sidebar: Entity<Sidebar>,
    note: Option<Entity<NoteView>>,
    /// The note the user picked last is being read. The one before it stays until then.
    loading: Option<Task<()>>,
    /// The next note to be shown was just created, and asks for a title.
    is_new_note: bool,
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
        window.on_window_should_close(cx, |_, cx| {
            Documents::save_all(cx);
            true
        });
        let subscriptions =
            vec![cx.subscribe_in(&library, window, Self::library_event), cx.observe(&library, |_, _, cx| cx.notify())];
        let mut this = Self {
            library,
            sidebar,
            note: None,
            loading: None,
            is_new_note: false,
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
            LibraryEvent::Created => self.is_new_note = true,
            LibraryEvent::Moved(path) => self.moved(path, window, cx),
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
        if std::mem::take(&mut self.is_new_note) {
            note.update(cx, |note, cx| note.edit_title(window, cx));
        }
        self.note = Some(note);
        cx.notify();
    }

    fn moved(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            // It was read from its old place.
            self.load(window, cx);
        } else if let Some(note) = &self.note {
            note.update(cx, |note, cx| note.moved(NoteFolder::new(path), window, cx));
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
        TitleBar::new()
            .border_0()
            .bg(cx.theme().sidebar)
            .child(h_flex().gap_1().child(sidebar).child(new_note))
            .child(h_flex().pr_2().gap_1().when(self.note.is_some(), |actions| actions.child(transcript)))
    }

    fn render_paper(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().size_full().pb_2().px_1().child(
            div()
                .size_full()
                .rounded(theme.radius_lg)
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .children(self.note.clone()),
        )
    }
}

impl Render for MainWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (desk, ink) = (theme.sidebar, theme.foreground);
        let transcript = self.note.as_ref().map(|note| note.read(cx).panel().clone());
        let is_transcript_shown = self.is_transcript_shown && transcript.is_some();
        let columns = h_resizable("columns")
            .with_state(&self.columns)
            // The paper's own edge separates the columns. A line shows only where it can be moved.
            .with_handle_appearance(Rc::new(|handle, _, cx| {
                let is_idle = handle.state() == ResizeHandleState::Idle;
                Some(div().size_full().when(!is_idle, |line| line.bg(cx.theme().ring)).into_any_element())
            }))
            .child(
                resizable_panel()
                    .size(px(232.))
                    .size_range(px(180.)..px(400.))
                    .fixed()
                    .visible(self.is_sidebar_shown)
                    .child(self.sidebar.clone()),
            )
            .child(resizable_panel().child(self.render_paper(cx)))
            .child(
                resizable_panel()
                    .size(px(360.))
                    .size_range(px(280.)..px(640.))
                    .fixed()
                    .visible(is_transcript_shown)
                    .children(transcript),
            );
        v_flex()
            .id("main")
            .key_context("Main")
            .size_full()
            .bg(desk)
            .text_color(ink)
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_transcript))
            .on_action(cx.listener(Self::new_folder))
            .on_action(|_: &CloseWindow, window, cx| {
                Documents::save_all(cx);
                window.remove_window();
            })
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .child(self.render_title_bar(cx))
            .child(div().flex_1().min_h_0().child(columns))
    }
}
