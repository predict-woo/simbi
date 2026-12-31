//! Codex's own interface, in a terminal that looks like the rest of the app.

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div,
};
use simbi_codex::TerminalLaunch;
use simbi_terminal::{ExitStatus, Launch, TerminalColors, TerminalEvent, TerminalTheme, TerminalView};

use crate::ui::Banner;

/// A running Codex. It ends when this is dropped.
pub struct CodexTerminal {
    view: Entity<TerminalView>,
    /// Codex ended in a way that the user has to know about.
    has_failed: bool,
    _subscriptions: [Subscription; 2],
}

/// Codex has ended, because the user quit it.
pub struct Ended;

impl EventEmitter<Ended> for CodexTerminal {}

impl CodexTerminal {
    pub fn open(launch: TerminalLaunch, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let command = Launch::program(launch.program, launch.arguments).directory(launch.directory);
        let command = launch.environment.into_iter().fold(command, |command, (name, value)| command.env(name, value));
        let view = TerminalView::open(&command, theme(cx), window, cx)?;
        Ok(cx.new(|cx| {
            let subscriptions = [
                cx.subscribe(&view, Self::follow),
                cx.observe_global::<Theme>(|this: &mut Self, cx| {
                    let theme = theme(cx);
                    this.view.update(cx, |view, cx| view.set_theme(theme, cx));
                    cx.notify();
                }),
            ];
            Self { view, has_failed: false, _subscriptions: subscriptions }
        }))
    }

    fn follow(&mut self, _: Entity<TerminalView>, event: &TerminalEvent, cx: &mut Context<Self>) {
        match event {
            TerminalEvent::Exited(ExitStatus::Code(0)) => cx.emit(Ended),
            TerminalEvent::Exited(status) => {
                tracing::warn!("codex ended in a terminal: {status:?}");
                // Its last words say why.
                self.has_failed = true;
                cx.notify();
            }
            // The address comes from the agent, or from what it has read.
            TerminalEvent::LinkClicked(address)
                if address.starts_with("https://") || address.starts_with("http://") =>
            {
                cx.open_url(address);
            }
            _ => {}
        }
    }
}

impl Focusable for CodexTerminal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.focus_handle(cx)
    }
}

fn theme(cx: &App) -> TerminalTheme {
    let theme = cx.theme();
    let colors = if theme.mode.is_dark() { TerminalColors::dark() } else { TerminalColors::light() };
    TerminalTheme::new(
        colors
            .background(theme.background)
            .foreground(theme.foreground)
            .cursor(theme.caret)
            .selection(theme.background.blend(theme.selection)),
    )
    .font_size(theme.mono_font_size)
}

impl Render for CodexTerminal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .p_2()
            .gap_2()
            .children(self.has_failed.then(|| Banner::new("Codex ended unexpectedly.")))
            .child(div().flex_1().min_h_0().child(self.view.clone()))
    }
}
