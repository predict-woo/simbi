//! How the controls answer the pointer and the keys, in windows of their own.

mod button;
mod field;
mod menu;
mod scroll;
mod tooltip;

use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, Render, TestAppContext, VisualTestContext, Window};

/// A window showing the view `build` makes, under the root every window of the app has.
pub(super) fn window_view<V: Render + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> (Entity<V>, VisualTestContext) {
    crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| build(window, cx)))
}

/// `ms` of the test's clock a frame (16ms) at a time, each frame drawn: what opens on the way (a
/// submenu, a tooltip) is born on time and its entrance runs as on screen.
pub(super) fn frames(cx: &mut VisualTestContext, ms: u64) {
    let mut left = ms;
    loop {
        let step = left.min(16);
        cx.executor().advance_clock(Duration::from_millis(step));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        if left <= 16 {
            break;
        }
        left -= 16;
    }
}
