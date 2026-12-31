//! The caret's blinking.

use std::time::Duration;

use gpui_kit::*;

const INTERVAL: Duration = Duration::from_millis(530);

/// Whether the caret shows. It stays on while the person types or moves it.
#[derive(Default)]
pub(super) struct Blink {
    visible: bool,
    timer: Option<Task<()>>,
}

impl Blink {
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.visible = true;
        self.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(INTERVAL).await;
                let toggled = this.update(cx, |this, cx| {
                    this.visible = !this.visible;
                    cx.notify();
                });
                if toggled.is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    /// Shows the caret for a full interval again, if it is blinking at all.
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        if self.timer.is_some() {
            self.start(cx);
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.timer = None;
        cx.notify();
    }
}
