//! A terminal window that runs the login shell, or the command line given as an argument:
//!
//! ```sh
//! cargo run -p simbi-terminal --example terminal
//! cargo run -p simbi-terminal --example terminal -- 'htop'
//! ```
//!
//! With `--features driver` and `GPUI_KIT_DRIVER=stdin`, commands on standard input type, click and take screenshots.

use std::error::Error;

use gpui_kit::{
    App, AppContext as _, Bounds, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, TaskExt as _, Window, WindowBounds, WindowOptions,
    component::{ActiveTheme as _, Theme},
    div, px, size,
};
use simbi_terminal::{Launch, TerminalColors, TerminalEvent, TerminalTheme, TerminalView};

struct TerminalWindow {
    terminal: Result<Entity<TerminalView>, simbi_terminal::Error>,
    _subscriptions: Vec<Subscription>,
}

impl TerminalWindow {
    fn new(launch: &Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let terminal = TerminalView::open(launch, theme(cx), window, cx);
        let mut subscriptions = Vec::new();
        if let Ok(terminal) = &terminal {
            window.focus(&terminal.focus_handle(cx), cx);
            subscriptions.push(cx.subscribe_in(terminal, window, Self::terminal_event));
            subscriptions.push(cx.observe_global::<Theme>(|this, cx| {
                let theme = theme(cx);
                if let Ok(terminal) = &this.terminal {
                    terminal.update(cx, |terminal, cx| terminal.set_theme(theme, cx));
                }
                cx.notify();
            }));
        }
        Self { terminal, _subscriptions: subscriptions }
    }

    fn terminal_event(
        &mut self,
        _: &Entity<TerminalView>,
        event: &TerminalEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TerminalEvent::TitleChanged(title) => window.set_window_title(title),
            TerminalEvent::LinkClicked(address)
                if address.starts_with("https://") || address.starts_with("http://") =>
            {
                cx.open_url(address);
            }
            TerminalEvent::Exited(status) => {
                println!("the program ended: {status:?}");
                window.remove_window();
            }
            event => println!("{event:?}"),
        }
    }
}

/// Follows the application's own theme.
fn theme(cx: &App) -> TerminalTheme {
    TerminalTheme::new(if cx.theme().mode.is_dark() { TerminalColors::dark() } else { TerminalColors::light() })
}

impl Render for TerminalWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window = div().size_full().p_2();
        match &self.terminal {
            Ok(terminal) => {
                let background = terminal.read(cx).theme().colors.background;
                window.bg(background).child(terminal.clone())
            }
            Err(error) => window.child(match error.source() {
                Some(source) => format!("{error}: {source}"),
                None => error.to_string(),
            }),
        }
    }
}

fn main() {
    let launch = std::env::args_os().nth(1).map_or_else(Launch::login_shell, Launch::shell_line);
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        simbi_terminal::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(820.), px(520.)), cx))),
            ..WindowOptions::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| TerminalWindow::new(&launch, window, cx)))
            .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
