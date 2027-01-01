//! The keyboard in a menu: arrows, letters, and into and out of submenus.
//!
//! Radix's DropdownMenu moves the DOM focus through the rows: the focused row is the lit one. Here a
//! keyboard menu's rows (`Popover::keyboard`) each hold a focus handle, out of the tab order; the
//! menu's own handle has the focus when no row does (opened by the pointer). The rows' order, their
//! handles and what → does come from the last frame's check-in (`Rows::now`).

use crate::design::menu::Act;
use crate::design::menu::rows::Shared;
use gpui::*;
use std::cell::{Cell, RefCell};

/// Base UI's `TYPEAHEAD_RESET_MS`.
pub(crate) const TYPEAHEAD_MS: u128 = 500;

thread_local! {
    /// → asked a row for its submenu: the next submenu drawn takes the focus.
    pub(super) static FOCUS_SUB: Cell<bool> = const { Cell::new(false) };
    /// ↑ on its trigger opened the menu: its last row takes the focus, not its first.
    static FOCUS_END: Cell<bool> = const { Cell::new(false) };
    /// What was typed for a row's first letters, and when (Base UI's typeahead: `MenuRoot` passes
    /// `TYPEAHEAD_RESET_MS`, 500, to floating-ui's `useTypeahead`).
    static TYPED: RefCell<(String, Option<std::time::Instant>)> = const { RefCell::new((String::new(), None)) };
}

/// A keyboard menu's state, kept while it is drawn.
pub(super) struct Keys {
    pub(super) handle: FocusHandle,
    pub(super) rows: Shared,
    pub(super) opened: bool,
    pub(super) back: Option<FocusHandle>,
}

/// The menu just opened: it takes the focus (a submenu only for the keyboard; a menu from the pointer
/// leaves it in a page or a field that has the caret), and gives it back once gone (`focus::restore`).
pub(super) fn open_keys(k: &Entity<Keys>, sub: bool, window: &mut Window, cx: &mut App) {
    let keyboard = window.last_input_was_keyboard() || FOCUS_SUB.with(|f| f.get());
    let typing = window.context_stack().iter().any(|c| c.contains("Editor") || c.contains("TextField"));
    if !sub {
        FOCUS_SUB.with(|f| f.set(false));
    }
    if sub && !keyboard || !keyboard && typing {
        return;
    }
    let (handle, rows) = {
        let k = k.read(cx);
        (k.handle.clone(), k.rows.clone())
    };
    let back = window.focused(cx);
    k.update(cx, |k, _| k.back = back.clone());
    crate::design::focus::took(&handle, back, window);
    window.focus(&handle, cx);
    if keyboard {
        FOCUS_SUB.with(|f| f.set(false));
        focus_first_later(&rows, &handle, window);
    }
}

/// Once the menu is drawn (its rows checked in), the focus goes to its first row that isn't disabled.
pub(super) fn focus_first_later(rows: &Shared, handle: &FocusHandle, window: &mut Window) {
    let (rows, handle) = (rows.clone(), handle.clone());
    window.on_next_frame(move |window, cx| {
        if !handle.contains_focused(window, cx)
            && !FOCUS_SUB.with(|f| f.get())
            && window.focused(cx).is_some_and(|f| f.is_rendered(window))
        {
            return;
        }
        let end = FOCUS_END.with(|e| e.replace(false));
        let mut ok = rows.borrow().now.iter().filter_map(|r| r.focus.clone().filter(|_| !r.off)).collect::<Vec<_>>();
        let first = if end { ok.pop() } else { ok.into_iter().next() };
        if let Some(f) = first {
            window.focus(&f, cx);
            window.refresh();
        }
    });
}

/// The row a key moves to from `at` among the rows `on` says may take the focus: with `step` 1 the
/// next, with -1 the previous (round the end), with `i32::MIN` the first, with `i32::MAX` the last;
/// from nowhere ↓ goes to the first and ↑ to the last.
pub(crate) fn next_row(on: &[bool], at: Option<usize>, step: i32) -> Option<usize> {
    let ok: Vec<usize> = on.iter().enumerate().filter(|x| *x.1).map(|x| x.0).collect();
    if ok.is_empty() {
        return None;
    }
    let pos = at.and_then(|a| ok.iter().position(|&i| i == a));
    Some(match (step, pos) {
        (i32::MIN, _) | (1, None) => ok[0],
        (i32::MAX, _) => ok[ok.len() - 1],
        (_, None) => ok[ok.len() - 1],
        (1, Some(p)) => ok[(p + 1) % ok.len()],
        (_, Some(p)) => ok[(p + ok.len() - 1) % ok.len()],
    })
}

/// The next row after `at` whose label starts with `typed` (any case), round the end; a repeated
/// single letter cycles through the rows starting with it.
pub(crate) fn typed_row(labels: &[Option<&str>], at: Option<usize>, typed: &str) -> Option<usize> {
    let n = labels.len();
    if n == 0 || typed.is_empty() {
        return None;
    }
    let t = typed.to_lowercase();
    // one letter pressed again: the next one; a longer prefix may stay where it is
    let start = at.map_or(0, |a| if t.chars().count() == 1 { a + 1 } else { a });
    (0..n).map(|k| (start + k) % n).find(|&i| labels[i].is_some_and(|l| l.to_lowercase().starts_with(&t)))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn menu_key(
    ev: &KeyDownEvent,
    rows: &Shared,
    handle: &FocusHandle,
    sub: bool,
    close: &Act,
    k: &Entity<Keys>,
    window: &mut Window,
    cx: &mut App,
) {
    let (key, m) = (ev.keystroke.key.as_str(), &ev.keystroke.modifiers);
    if m.platform || m.control || m.alt {
        return;
    }
    let (on, at, opens, labels) = {
        let r = rows.borrow();
        let focused = r.now.iter().position(|x| x.focus.as_ref().is_some_and(|f| f.is_focused(window)));
        // the lit row (the pointer's, or the keyboard's), else the focused one
        let at = r.lit.as_ref().and_then(|l| r.now.iter().position(|x| &x.id == l)).or(focused);
        (
            r.now.iter().map(|x| x.focus.is_some() && !x.off).collect::<Vec<_>>(),
            at,
            at.and_then(|i| r.now[i].opens.clone()),
            r.now.iter().map(|x| x.label.clone()).collect::<Vec<_>>(),
        )
    };
    let go = |i: Option<usize>, window: &mut Window, cx: &mut App| {
        let f = i.and_then(|i| rows.borrow().now.get(i).and_then(|r| r.focus.clone()));
        if let Some(f) = f {
            rows.borrow_mut().pointer = false;
            window.focus(&f, cx);
            window.refresh();
        }
    };
    let back = |window: &mut Window, cx: &mut App| {
        if let Some(b) = k.read(cx).back.clone() {
            window.focus(&b, cx);
        }
    };
    match key {
        "down" => go(next_row(&on, at, 1), window, cx),
        "up" => go(next_row(&on, at, -1), window, cx),
        // no PageUp / PageDown: Base UI's menus leave them be
        "home" => go(next_row(&on, at, i32::MIN), window, cx),
        "end" => go(next_row(&on, at, i32::MAX), window, cx),
        "right" => match opens {
            Some(f) => {
                if let Some(i) = at {
                    go(Some(i), window, cx);
                }
                FOCUS_SUB.with(|s| s.set(true));
                f(window, cx);
                window.refresh();
            }
            None => return,
        },
        "left" if sub => {
            back(window, cx);
            close(window, cx);
        }
        "escape" => {
            if sub {
                back(window, cx);
            }
            close(window, cx);
        }
        // a row focused clicks on the key's release (GPUI); the key goes no further
        "enter" | "space" => {
            if !rows.borrow().now.iter().any(|x| x.focus.as_ref().is_some_and(|f| f.is_focused(window)))
                && !handle.is_focused(window)
            {
                return;
            }
        }
        "tab" => {}
        _ => {
            let Some(ch) = ev.keystroke.key_char.as_deref().filter(|c| c.chars().count() == 1 && !c.trim().is_empty())
            else {
                return;
            };
            // the executor's clock: a test's simulated time, the wall's in the app
            let now = cx.background_executor().now();
            let typed = TYPED.with(|t| {
                let mut t = t.borrow_mut();
                if t.1.is_none_or(|at| now.duration_since(at).as_millis() > TYPEAHEAD_MS) {
                    t.0.clear();
                }
                t.0.push_str(ch);
                t.1 = Some(now);
                t.0.clone()
            });
            let labels: Vec<Option<&str>> =
                labels.iter().zip(&on).map(|(l, ok)| l.as_deref().filter(|_| *ok)).collect();
            match typed_row(&labels, at, &typed) {
                Some(i) => go(Some(i), window, cx),
                None => return,
            }
        }
    }
    cx.stop_propagation();
}

#[cfg(test)]
mod tests {
    use super::{next_row, typed_row};

    #[test]
    fn arrows_skip_disabled_rows_and_wrap() {
        let on = [true, false, true, true];
        assert_eq!(next_row(&on, None, 1), Some(0), "↓ from the menu itself: the first row");
        assert_eq!(next_row(&on, None, -1), Some(3), "↑ from the menu itself: the last row");
        assert_eq!(next_row(&on, Some(0), 1), Some(2), "past the disabled one");
        assert_eq!(next_row(&on, Some(3), 1), Some(0), "round the end");
        assert_eq!(next_row(&on, Some(0), -1), Some(3));
        assert_eq!(next_row(&on, Some(1), 1), Some(0), "from a disabled row the pointer lit: as from nowhere");
        assert_eq!(next_row(&on, Some(2), i32::MIN), Some(0));
        assert_eq!(next_row(&on, Some(0), i32::MAX), Some(3));
        assert_eq!(next_row(&[false, false], None, 1), None);
    }

    #[test]
    fn letters_find_rows() {
        let l = [Some("Rename"), Some("Copy"), Some("Refresh"), None, Some("Delete")];
        assert_eq!(typed_row(&l, None, "r"), Some(0));
        assert_eq!(typed_row(&l, Some(0), "r"), Some(2), "the same letter again: the next");
        assert_eq!(typed_row(&l, Some(2), "r"), Some(0), "round the end");
        assert_eq!(typed_row(&l, Some(0), "ref"), Some(2), "a longer prefix");
        assert_eq!(typed_row(&l, Some(2), "d"), Some(4));
        assert_eq!(typed_row(&l, None, "x"), None);
    }
}
