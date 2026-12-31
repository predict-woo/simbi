//! Takes in what the program writes, without keeping the window from drawing.

use std::{
    future::poll_fn,
    ops::ControlFlow,
    task::Poll,
    time::{Duration, Instant},
};

use async_channel::Receiver;
use gpui_kit::{AsyncApp, ClipboardItem, Context, SharedString, WeakEntity};

use super::{TerminalEvent, TerminalView};
use crate::pty::PtyEvent;

/// How long output is read before the window gets to draw and to take input. A part of a frame at 120 Hz.
const READING_TIME: Duration = Duration::from_millis(4);

/// How long a program may keep an unfinished update to itself, as in Ghostty.
pub(super) const LONGEST_UPDATE: Duration = Duration::from_secs(1);

/// Reads output until the program ends or the view is dropped.
pub(super) async fn read(view: WeakEntity<TerminalView>, events: Receiver<PtyEvent>, cx: &mut AsyncApp) {
    while let Ok(event) = events.recv().await {
        match view.update(cx, |view, cx| view.receive(event, &events, cx)) {
            Ok(ControlFlow::Continue(())) => yield_now().await,
            Ok(ControlFlow::Break(())) | Err(_) => return,
        }
    }
}

/// Lets everything else that waits for the main thread go first.
async fn yield_now() {
    let mut has_yielded = false;
    poll_fn(|cx| {
        if std::mem::replace(&mut has_yielded, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

impl TerminalView {
    /// Reads what the program wrote, for as long as [`READING_TIME`] allows.
    fn receive(&mut self, first: PtyEvent, events: &Receiver<PtyEvent>, cx: &mut Context<Self>) -> ControlFlow<()> {
        let start = Instant::now();
        let mut next = Some(first);
        let mut flow = ControlFlow::Continue(());
        while let Some(event) = next {
            match event {
                PtyEvent::Output(bytes) => self.screen.feed(&bytes),
                PtyEvent::Exited(status) => {
                    self.exit_status = Some(status);
                    flow = ControlFlow::Break(());
                }
            }
            next = if start.elapsed() < READING_TIME { events.try_recv().ok() } else { None };
        }
        self.apply_effects(cx);
        if flow.is_break() {
            // Nobody is left to finish an update.
            self.screen.end_update();
        }
        if self.screen.is_updating() {
            self.await_update(cx);
        } else {
            self.update_timeout = None;
            cx.notify();
        }
        if let Some(status) = &self.exit_status {
            cx.emit(TerminalEvent::Exited(status.clone()));
        }
        flow
    }

    /// Does what the program's output asked for besides drawing.
    pub(super) fn apply_effects(&mut self, cx: &mut Context<Self>) {
        let effects = self.screen.take_effects();
        self.pty.write(effects.replies);
        if let Some(title) = effects.title.map(SharedString::from)
            && self.title.as_ref() != Some(&title)
        {
            self.title = Some(title.clone());
            cx.emit(TerminalEvent::TitleChanged(title));
        }
        if effects.bell {
            cx.emit(TerminalEvent::Bell);
        }
        if let Some(text) = effects.clipboard {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Shows an update that the program does not finish in time.
    fn await_update(&mut self, cx: &mut Context<Self>) {
        if self.update_timeout.is_none() {
            self.update_timeout = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(LONGEST_UPDATE).await;
                // Fails if the view is gone, and then nothing is left to show.
                _ = view.update(cx, |view, cx| {
                    view.update_timeout = None;
                    view.screen.end_update();
                    cx.notify();
                });
            }));
        }
    }
}
