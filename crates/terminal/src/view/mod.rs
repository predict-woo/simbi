//! The terminal as a gpui view: it owns the engine and the program, and connects them to a window.

use std::time::Duration;

use async_channel::Receiver;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, ElementInputHandler, Entity, EventEmitter, FocusHandle, Focusable, Hitbox,
    HitboxBehavior, InteractiveElement as _, IntoElement, KeyBinding, NoAction, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Subscription, Task, Window, actions, canvas, div, fill,
};

use crate::{
    Error,
    composition::Composition,
    glyphs::GlyphCache,
    keys::{KeyInput, OptionKey},
    launch::Launch,
    metrics::CellMetrics,
    paint::Painter,
    pty::{ExitStatus, Pty, PtyEvent},
    screen::{Cursor, CursorShape, Screen},
    scrollbar::Scrollbar,
    theme::TerminalTheme,
};

mod input;
mod output;
mod pointer;

use pointer::Pointer;

actions!(
    terminal,
    [
        /// Copies the selected text.
        Copy,
        /// Sends the text on the clipboard to the program.
        Paste,
        /// Selects everything, the scrollback included.
        SelectAll
    ]
);

const KEY_CONTEXT: &str = "Terminal";

const BLINK_INTERVAL: Duration = Duration::from_millis(600);

/// Binds the keys for copy, paste and select all in terminals. Call it once, when the app starts.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        // Windows use these to move the focus. In a terminal they belong to the program.
        KeyBinding::new("tab", NoAction, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", NoAction, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-c", Copy, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-v", Paste, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-a", SelectAll, Some(KEY_CONTEXT)),
    ]);
}

/// What a terminal tells its host.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TerminalEvent {
    TitleChanged(SharedString),
    /// The program rang the bell. Whether that makes a sound or shows a badge is up to the host.
    Bell,
    /// A link was clicked with the Command key held. The address comes from the program's output, so the host decides
    /// which kinds of addresses it is willing to open.
    LinkClicked(SharedString),
    /// The program ended. What it printed stays on screen.
    Exited(ExitStatus),
}

/// A program running in a terminal. Dropping the view closes the terminal, which ends the program.
pub struct TerminalView {
    focus: FocusHandle,
    screen: Screen,
    pty: Pty,
    title: Option<SharedString>,
    exit_status: Option<ExitStatus>,

    theme: TerminalTheme,
    /// Unknown until they are measured for the current theme and display.
    metrics: Option<CellMetrics>,
    glyphs: GlyphCache,
    /// Where the terminal was last laid out in the window.
    area: Bounds<Pixels>,

    /// Whether what is typed goes to this terminal: it has the focus, and its window is the active one.
    is_focused: bool,
    option_key: OptionKey,
    /// The key that was pressed last, while the system decides what text it types.
    typing: Option<KeyInput>,
    composition: Option<Composition>,
    pointer: Pointer,
    blink: Option<Blink>,

    /// Runs while the program keeps an update to itself, to show it if it is never finished.
    update_timeout: Option<Task<()>>,
    _output: Task<()>,
    _subscriptions: Vec<Subscription>,
}

/// A blinking cursor. It exists only while there is one to see, so an idle terminal wakes up for nothing else.
struct Blink {
    is_shown: bool,
    _task: Task<()>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalView {
    /// Starts a program in a new terminal, to be shown in `window`.
    pub fn open(
        launch: &Launch,
        theme: TerminalTheme,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Entity<Self>, Error> {
        // The terminal has no place in the window yet. The window's own size is the best guess, so that a program which
        // draws once at the start seldom has to draw again.
        let metrics = CellMetrics::measure(&theme, window);
        let size = metrics.grid_size(window.viewport_size());
        let screen = Screen::new(size, &theme.colors)?;
        let (pty, events) = Pty::spawn(launch, size)?;
        Ok(cx.new(|cx| Self::new(screen, pty, events, theme, window, cx)))
    }

    fn new(
        screen: Screen,
        pty: Pty,
        events: Receiver<PtyEvent>,
        theme: TerminalTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let view = cx.weak_entity();
        let subscriptions = vec![
            cx.on_focus(&focus, window, Self::update_focus),
            cx.on_blur(&focus, window, Self::update_focus),
            cx.observe_window_activation(window, Self::update_focus),
            cx.on_keyboard_layout_change(move |cx| {
                let option_key = OptionKey::for_layout(cx.keyboard_layout().id());
                // The subscription ends with the view, so this only fails while the view is being dropped.
                _ = view.update(cx, |view, _| view.option_key = option_key);
            }),
        ];
        Self {
            focus,
            screen,
            pty,
            title: None,
            exit_status: None,
            theme,
            metrics: None,
            glyphs: GlyphCache::default(),
            area: Bounds::default(),
            is_focused: false,
            option_key: OptionKey::for_layout(cx.keyboard_layout().id()),
            typing: None,
            composition: None,
            pointer: Pointer::default(),
            blink: None,
            update_timeout: None,
            _output: cx.spawn(async move |view, cx| output::read(view, events, cx).await),
            _subscriptions: subscriptions,
        }
    }

    /// The title the program has set.
    pub fn title(&self) -> Option<&SharedString> {
        self.title.as_ref()
    }

    /// How the program ended, once it has.
    pub fn exit_status(&self) -> Option<&ExitStatus> {
        self.exit_status.as_ref()
    }

    pub fn theme(&self) -> &TerminalTheme {
        &self.theme
    }

    pub fn set_theme(&mut self, theme: TerminalTheme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.pty.write(self.screen.set_colors(&theme.colors));
        self.theme = theme;
        self.metrics = None;
        cx.notify();
    }

    fn update_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_focused = self.focus.is_focused(window) && window.is_window_active();
        if self.is_focused != is_focused {
            self.is_focused = is_focused;
            self.pty.write(self.screen.encode_focus(is_focused));
            cx.notify();
        }
    }

    /// Fits the terminal into its place in the window, and tells the program if that changes the size of the grid.
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Hitbox {
        let scale = window.scale_factor();
        let metrics = self.metrics.filter(|metrics| metrics.scale == scale).unwrap_or_else(|| {
            self.glyphs.clear();
            CellMetrics::measure(&self.theme, window)
        });
        self.metrics = Some(metrics);
        self.area = Bounds::new(window.pixel_snap_point(bounds.origin), bounds.size);
        let size = metrics.grid_size(bounds.size);
        // A view that is hidden by giving it no space keeps its size, or its text would be wrapped to nothing.
        if size != self.screen.size() && !bounds.is_empty() {
            self.screen.resize(size);
            self.pty.resize(size);
            self.apply_effects(cx);
        }
        self.pointer.link = self.link_under_pointer(window);
        window.insert_hitbox(self.area, HitboxBehavior::Normal)
    }

    fn paint(&mut self, hitbox: &Hitbox, window: &mut Window, cx: &mut Context<Self>) {
        window.set_cursor_style(self.pointer_style(window), hitbox);
        let Some(metrics) = self.metrics else { return };
        let scrollbar = self.visible_scrollbar();

        let frame = self.screen.frame();
        let cursor = frame.cursor.filter(|_| self.exit_status.is_none());
        let can_blink = self.is_focused && cursor.is_some_and(|cursor| cursor.blinking);
        if !can_blink {
            self.blink = None;
        } else if self.blink.is_none() {
            self.blink = Some(Blink::start(cx));
        }
        let is_shown = self.blink.as_ref().is_none_or(|blink| blink.is_shown);
        let shape = |cursor: Cursor| if self.is_focused { cursor.shape } else { CursorShape::HollowBlock };
        let composed = self.composition.as_ref().zip(frame.cursor).map(|(composition, cursor)| {
            let origin = self.area.origin + metrics.cell_origin(cursor.position());
            composition.layout(origin, self.area, &self.theme, frame.foreground, &metrics, window)
        });
        let thumb = frame.foreground.opacity(0.35);
        Painter {
            frame,
            theme: &self.theme,
            metrics: &metrics,
            glyphs: &mut self.glyphs,
            bounds: self.area,
            cursor: cursor.filter(|_| is_shown).map(|cursor| Cursor { shape: shape(cursor), ..cursor }),
            composed: composed.as_ref(),
            link: self.pointer.link.as_ref(),
        }
        .paint(window, cx);
        if let Some(scrollbar) = scrollbar {
            let bounds = scrollbar.thumb();
            window.paint_quad(fill(bounds, thumb).corner_radii(bounds.size.width / 2.));
        }
        window.handle_input(&self.focus, ElementInputHandler::new(self.area, cx.entity()), cx);
    }

    /// The scrollbar, if there is more than fits on screen.
    fn scrollbar(&self) -> Option<Scrollbar> {
        self.screen.scroll_position().map(|position| Scrollbar::new(position, self.area))
    }
}

impl Blink {
    fn start(cx: &mut Context<TerminalView>) -> Self {
        let task = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let blinked = view.update(cx, |view, cx| {
                    if let Some(blink) = &mut view.blink {
                        blink.is_shown = !blink.is_shown;
                        cx.notify();
                    }
                });
                if blinked.is_err() {
                    return;
                }
            }
        });
        Self { is_shown: true, _task: task }
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let painted = view.clone();
        let terminal = canvas(
            move |bounds, window, cx| view.update(cx, |view, cx| view.layout(bounds, window, cx)),
            move |_, hitbox, window, cx| {
                painted.update(cx, |view, cx| view.paint(&hitbox, window, cx));
                pointer::listen(&painted, &hitbox, window);
            },
        );
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste_clipboard))
            .on_action(cx.listener(Self::select_all))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_drop(cx.listener(Self::drop_files))
            .child(terminal.size_full())
    }
}

#[cfg(test)]
mod tests;
