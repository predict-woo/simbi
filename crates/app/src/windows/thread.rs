//! Watching a Codex thread that Simbi started, and taking part in it.

use gpui_kit::component::button::Button;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Task, Window, div, px, size,
};
use simbi_codex::{TerminalLaunch, ThreadHold};
use simbi_core::NoteFolder;

use super::terminal::{CodexTerminal, Ended};
use super::{Shape, Subject, frame, sheet, show, title_bar};
use crate::app::Simbi;
use crate::ui::Banner;

#[derive(Clone)]
pub struct ShownThread {
    pub id: String,
    pub title: SharedString,
    pub note: NoteFolder,
    /// The thread is for one job, and is archived when neither the job nor a window needs it.
    /// Others stay open for the next time.
    pub is_one_off: bool,
}

/// Brings the window for a thread to the front, or opens one.
pub fn show_thread(thread: ShownThread, cx: &mut App) {
    let shape =
        Shape { title: thread.title.clone(), size: size(px(680.), px(640.)), min_size: size(px(480.), px(420.)) };
    show(Subject::Thread(thread.id.clone()), shape, cx, |window, cx| cx.new(|cx| ThreadView::new(thread, window, cx)));
}

struct ThreadView {
    thread: ShownThread,
    state: State,
    _hold: Option<ThreadHold>,
}

enum State {
    Connecting { _task: Task<()> },
    Shown { terminal: Entity<CodexTerminal>, _ended: Subscription },
    Failed,
}

impl ThreadView {
    fn new(thread: ShownThread, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let server = Simbi::global(cx).codex.read(cx).server().clone();
        // It has to be held before the terminal connects to it.
        let hold = thread.is_one_off.then(|| server.hold(&thread.id));
        let state = Self::connect(&thread, window, cx);
        Self { thread, state, _hold: hold }
    }

    fn connect(thread: &ShownThread, window: &mut Window, cx: &mut Context<Self>) -> State {
        let codex = Simbi::global(cx).codex.read(cx);
        let (installation, server) = (codex.installation().clone(), codex.server().clone());
        let (id, note) = (thread.id.clone(), thread.note.clone());
        let task = cx.spawn_in(window, async move |this, cx| {
            let launch = TerminalLaunch::viewer(&installation, &server, &id, &note).await;
            // The window may be closed by now.
            _ = this.update_in(cx, |this, window, cx| {
                this.state = launch
                    .map_err(anyhow::Error::from)
                    .and_then(|launch| Self::open(launch, window, cx))
                    .unwrap_or_else(|error| {
                        tracing::error!("a thread can't be shown: {error:?}");
                        State::Failed
                    });
                cx.notify();
            });
        });
        State::Connecting { _task: task }
    }

    fn open(launch: TerminalLaunch, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<State> {
        let terminal = CodexTerminal::open(launch, window, cx)?;
        window.focus(&terminal.focus_handle(cx), cx);
        let ended = cx.subscribe_in(&terminal, window, |_, _, _: &Ended, window, _| window.remove_window());
        Ok(State::Shown { terminal, _ended: ended })
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state = Self::connect(&self.thread, window, cx);
        cx.notify();
    }

    fn render_state(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.state {
            State::Connecting { .. } => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(h_flex().gap_2().text_sm().child(Spinner::new()).child("Connecting to Codex…"))
                .into_any_element(),
            State::Shown { terminal, .. } => terminal.clone().into_any_element(),
            State::Failed => div()
                .p_4()
                .child(
                    Banner::new("The thread can't be opened. Check that ChatGPT is installed and signed in.").action(
                        Button::new("retry")
                            .outline()
                            .label("Try again")
                            .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx))),
                    ),
                )
                .into_any_element(),
        }
    }
}

impl Render for ThreadView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.render_state(cx);
        frame("thread", cx).child(title_bar(self.thread.title.clone(), cx)).child(sheet(content, cx))
    }
}
