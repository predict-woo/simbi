//! The app's windows. Each shows one thing, and nothing is shown by two of them.

mod chats;
mod closing;
mod inspector;
mod main;
mod meeting;
mod placement;
mod recording_panel;
mod settings;
mod setup;
mod terminal;
mod text;
mod thread;

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::component::{ActiveTheme as _, TitleBar, h_flex};
use gpui_kit::{
    AnyWindowHandle, App, Bounds, Context, Div, Entity, FocusHandle, FontWeight, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, Size, Stateful, Styled as _, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowId, WindowOptions, div,
};

use simbi_core::Home;
use simbi_meetings::App as MeetingApp;

use crate::app::{Foundation, Simbi};
use crate::documents::Documents;
use crate::library::{Library, LibraryEvent, Move};
use crate::menus::{self, CloseWindow, Minimize, Zoom};
use crate::tray;
use placement::Place;

pub use chats::show_chats;
pub use closing::init;
pub use inspector::show_inspector;
pub use main::{record_new_note, show_main, show_new_note};
pub use recording_panel::{Closed, RECORDING_PANEL, RecordingPanel, open_recording_panel};
pub use settings::show_settings;
pub use setup::show_setup;
pub use text::{ShownText, show_text};
pub use thread::{ShownThread, show_thread};

/// What a window shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Subject {
    Main,
    Settings,
    Setup,
    /// The chats about the note at this path.
    Chats(PathBuf),
    /// How the recording of the note at this path comes about.
    Inspector(PathBuf),
    /// A Codex thread.
    Thread(String),
    /// A Markdown file on its own.
    Text(PathBuf),
}

impl Subject {
    fn moved(self, moved: &Move) -> Self {
        match self {
            Self::Chats(note) => Self::Chats(moved.apply(&note).unwrap_or(note)),
            Self::Inspector(note) => Self::Inspector(moved.apply(&note).unwrap_or(note)),
            Self::Text(file) => Self::Text(moved.apply(&file).unwrap_or(file)),
            Self::Main | Self::Settings | Self::Setup | Self::Thread(_) => self,
        }
    }
}

/// The windows that are open.
#[derive(Default)]
struct Windows(HashMap<Subject, Slot>);

enum Slot {
    Opening,
    Open(AnyWindowHandle),
}

impl Slot {
    fn window(&self) -> Option<AnyWindowHandle> {
        match self {
            Self::Opening => None,
            Self::Open(window) => Some(*window),
        }
    }
}

impl Global for Windows {}

impl Windows {
    /// Forgets the window, and says what it showed.
    fn closed(&mut self, closed: WindowId) -> Option<Subject> {
        let is_closed = |slot: &Slot| slot.window().is_some_and(|window| window.window_id() == closed);
        let subject = self.0.iter().find_map(|(subject, slot)| is_closed(slot).then(|| subject.clone()))?;
        self.0.remove(&subject);
        Some(subject)
    }
}

/// What Simbi is, in one sentence.
const TAGLINE: &str = "Notes that record, transcribe, and think alongside you.";

/// Brings Simbi to the front: its main window, or the setup as long as that isn't done.
pub fn show_first(cx: &mut App) {
    if cx.has_global::<Simbi>() { show_main(cx) } else { show_setup(cx) }
}

/// Opens the notes folder and the main window.
pub fn start(foundation: Foundation, home: Home, cx: &mut App) {
    let made_up_meeting = foundation.flags.preview.as_ref().and_then(|preview| preview.meeting.clone());
    let simbi = Simbi::new(foundation, home, cx);
    menus::init_for_notes(cx);
    follow_moves(&simbi.library, cx);
    simbi.open_home(cx);
    show_main(cx);
    // Not any earlier: reading the notes without a window would look like the end.
    closing::follow_work(&simbi, cx);
    tray::install(cx);
    meeting::follow_meetings(&simbi.meetings, cx);
    simbi.meetings.update(cx, |meetings, cx| match made_up_meeting {
        Some(app) => meetings.offer(MeetingApp::with_id(&app), cx),
        None => meetings.watch(cx),
    });
}

/// Keeps track of what the windows show when it is renamed or moved.
fn follow_moves(library: &Entity<Library>, cx: &mut App) {
    cx.subscribe(library, |_, event, cx| {
        if let LibraryEvent::Moved(moved) = event {
            let windows = cx.default_global::<Windows>();
            windows.0 = windows.0.drain().map(|(subject, slot)| (subject.moved(moved), slot)).collect();
        }
    })
    .detach();
}

/// How a window starts out.
struct Shape {
    title: SharedString,
    size: Size<Pixels>,
    min_size: Size<Pixels>,
    /// In the middle of the screen without one.
    place: Option<Place>,
}

impl Shape {
    fn new(title: impl Into<SharedString>, size: Size<Pixels>, min_size: Size<Pixels>) -> Self {
        Self { title: title.into(), size, min_size, place: None }
    }
}

/// Brings the window for `subject` to the front, or else opens one with what `build` makes.
fn show<V: Render>(
    subject: Subject,
    shape: Shape,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    closing::come_forward(cx);
    let windows = &mut cx.default_global::<Windows>().0;
    match windows.get(&subject) {
        Some(Slot::Opening) => {}
        Some(Slot::Open(window)) => {
            let window = *window;
            // A window can't be reached from its own event handlers, and this may well be one.
            cx.defer(move |cx| {
                if let Err(error) = window.update(cx, |_, window, _| window.activate_window()) {
                    tracing::error!("a window can't be brought to the front: {error}");
                }
            });
        }
        None => {
            windows.insert(subject.clone(), Slot::Opening);
            cx.defer(move |cx| open(subject, shape, cx, build));
        }
    }
}

fn open<V: Render>(
    subject: Subject,
    shape: Shape,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    let (display_id, bounds) = match shape.place {
        Some(Place { display, bounds }) => (Some(display), bounds),
        None => (None, Bounds::centered(None, shape.size, cx)),
    };
    let options = WindowOptions {
        display_id,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(shape.min_size),
        titlebar: Some(TitlebarOptions { title: Some(shape.title), ..TitleBar::title_bar_options() }),
        ..TitleBar::window_options()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        window.on_window_should_close(cx, |_, cx| {
            Documents::save_all(cx);
            true
        });
        build(window, cx)
    });
    cx.spawn(async move |cx| {
        let opened = opened.await;
        cx.update(|cx| {
            let windows = &mut cx.default_global::<Windows>().0;
            match opened {
                Ok((window, _)) => _ = windows.insert(subject, Slot::Open(window)),
                Err(error) => {
                    tracing::error!("a window can't be opened: {error}");
                    windows.remove(&subject);
                }
            }
        });
    })
    .detach();
}

/// The key context of a window while nothing in particular has its focus.
pub const IDLE: &str = "Idle";

/// Has the focus of a window while nothing else in it does. Commands go to what has the focus,
/// and from there outwards, so without any they would not arrive at all.
struct Fallback {
    focus: FocusHandle,
    _subscription: Subscription,
}

impl Fallback {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        if window.focused(cx).is_none() {
            window.focus(&focus, cx);
        }
        let subscription = cx.on_focus_lost(window, |this, window, cx| window.focus(&this.focus, cx));
        Self { focus, _subscription: subscription }
    }
}

/// The outermost element of every window, with the commands every window has.
fn frame(id: &'static str, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let fallback = window.use_keyed_state("fallback", cx, Fallback::new).read(cx).focus.clone();
    let theme = cx.theme();
    div()
        .id(id)
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.sidebar)
        .text_color(theme.foreground)
        .on_action(|_: &CloseWindow, window, cx| {
            Documents::save_all(cx);
            window.remove_window();
        })
        .on_action(|_: &Minimize, window, _| window.minimize_window())
        .on_action(|_: &Zoom, window, _| window.zoom_window())
        // Without a size, so that no click ends up here.
        .child(div().key_context(IDLE).track_focus(&fallback))
}

/// The title of a window other than the main one.
fn title_bar(title: impl Into<SharedString>, cx: &App) -> TitleBar {
    let title = div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(title.into());
    TitleBar::new().border_0().bg(cx.theme().sidebar).child(h_flex().min_w_0().pl_1().child(title))
}

/// A sheet of paper that fills the window below its title bar.
fn sheet(content: impl IntoElement, cx: &App) -> Div {
    let theme = cx.theme();
    div().flex_1().min_h_0().px_2().pb_2().child(
        div()
            .size_full()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(content),
    )
}

#[cfg(test)]
mod tests;
