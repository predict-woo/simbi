//! What closing a window leads to. The main window takes the others along, and with the last one
//! Simbi ends, as soon as nothing is going on in the notes any more.

use gpui_kit::App;

use super::{Subject, Windows};
use crate::app::Simbi;
use crate::documents::Documents;

pub fn init(cx: &mut App) {
    cx.on_window_closed(|cx, window| {
        let closed = cx.default_global::<Windows>().closed(window);
        // Whoever closed it may be about to open the next one.
        cx.defer(move |cx| {
            if closed == Some(Subject::Main) {
                close_all(cx);
            }
            quit_if_over(cx);
        });
    })
    .detach();
}

/// Notices the end of work that goes on without a window.
pub fn follow_work(simbi: &Simbi, cx: &mut App) {
    cx.observe(&simbi.jobs, |_, cx| quit_if_over(cx)).detach();
    cx.observe(&simbi.library, |_, cx| quit_if_over(cx)).detach();
}

fn close_all(cx: &mut App) {
    Documents::save_all(cx);
    for window in cx.windows() {
        if let Err(error) = window.update(cx, |_, window, _| window.remove_window()) {
            tracing::error!("a window can't be closed: {error}");
        }
    }
}

fn quit_if_over(cx: &mut App) {
    if is_over(cx) {
        cx.quit();
    }
}

/// Whether nobody is looking any more, and nothing would be cut off.
pub(super) fn is_over(cx: &App) -> bool {
    let has_windows = cx.try_global::<Windows>().is_some_and(|windows| !windows.0.is_empty());
    let is_working = cx
        .try_global::<Simbi>()
        .is_some_and(|simbi| simbi.jobs.read(cx).is_working(cx) || simbi.library.read(cx).is_moving());
    !has_windows && !is_working
}
