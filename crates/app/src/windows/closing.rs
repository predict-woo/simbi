//! What closing a window leads to. The main window takes the others along. With the last one Simbi
//! leaves the Dock and goes on in the menu bar, where it notices meetings. If the user doesn't want
//! that, it ends, as soon as nothing is going on in the notes any more.

use gpui_kit::{ActivationPolicy, App};

use super::{Slot, Subject, Windows};
use crate::app::Simbi;
use crate::documents::Documents;

/// What becomes of Simbi now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Presence {
    /// It has windows, or something to finish.
    Dock,
    MenuBar,
    Over,
}

pub fn init(cx: &mut App) {
    cx.on_window_closed(|cx, window| {
        let closed = cx.default_global::<Windows>().closed(window);
        // Whoever closed it may be about to open the next one.
        cx.defer(move |cx| {
            if closed == Some(Subject::Main) {
                close_all(cx);
            }
            settle(cx);
        });
    })
    .detach();
}

/// Notices the end of work that goes on without a window, and that the user wants it otherwise.
pub fn follow_work(simbi: &Simbi, cx: &mut App) {
    cx.observe(&simbi.jobs, |_, cx| quit_if_over(cx)).detach();
    cx.observe(&simbi.library, |_, cx| quit_if_over(cx)).detach();
    cx.observe(&simbi.settings, |_, cx| settle(cx)).detach();
}

/// A window is about to open, which needs the Dock and the menus.
pub(super) fn come_forward(cx: &mut App) {
    cx.set_activation_policy(ActivationPolicy::Regular);
    cx.activate(true);
}

fn close_all(cx: &mut App) {
    Documents::save_all(cx);
    let open: Vec<_> = cx.default_global::<Windows>().0.values().filter_map(Slot::window).collect();
    for window in open {
        if let Err(error) = window.update(cx, |_, window, _| window.remove_window()) {
            tracing::error!("a window can't be closed: {error}");
        }
    }
}

fn settle(cx: &mut App) {
    match presence(cx) {
        Presence::Dock => cx.set_activation_policy(ActivationPolicy::Regular),
        Presence::MenuBar => cx.set_activation_policy(ActivationPolicy::Accessory),
        Presence::Over => cx.quit(),
    }
}

fn quit_if_over(cx: &mut App) {
    if presence(cx) == Presence::Over {
        cx.quit();
    }
}

pub(super) fn presence(cx: &App) -> Presence {
    if cx.try_global::<Windows>().is_some_and(|windows| !windows.0.is_empty()) {
        return Presence::Dock;
    }
    // Without a notes folder there is nothing to go on with.
    let Some(simbi) = cx.try_global::<Simbi>() else { return Presence::Over };
    if simbi.settings.read(cx).current().stays_in_menu_bar {
        Presence::MenuBar
    } else if simbi.jobs.read(cx).is_working(cx) || simbi.library.read(cx).is_moving() {
        Presence::Dock
    } else {
        Presence::Over
    }
}
