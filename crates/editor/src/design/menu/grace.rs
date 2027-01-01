//! The pointer's way from a row to its submenu: rows it crosses don't take it (Base UI's safePolygon).
//!
//! Base UI's `Menu.SubmenuTrigger` (floating-ui's `useHover` with `delay` 100, `closeDelay` 0 and
//! `safePolygon({ blockPointerEvents: true })`, Base UI 1.9): the pointer resting `SUB_DELAY_MS` on a
//! row opens its submenu (`sub_hover`, `sub_move`). Leaving the open submenu's row towards it, the
//! pointer may cross safePolygon's area: a thin triangle from where it left to the submenu's near
//! edge, and the trough between the row and the submenu (`on_the_way`). While it moves on in there the
//! rows it crosses neither light nor take over: the submenu stays. Back on the row or in the submenu,
//! the way is over; leaving the area, slowing under `SLOW`, or resting `REST_MS` outside the trough,
//! the row it is on has its way. Leaving the row by its far side gives no way at all. A click or a
//! key ends it at once, so the keyboard never waits. The rows' handlers that open or shut a submenu
//! go through `sub_hover` / `sub_move`; the submenu marks where it is with `Popover::submenu` (or
//! `submenu_area`); `MenuItem`'s `submenu` and `open` mark its row.

use crate::design::menu::rows::Rows;
use crate::design::menu::{Act, PAD};
use gpui::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// `delay`: how long the pointer rests on a row before its submenu opens.
pub(crate) const SUB_DELAY_MS: u64 = 100;

/// safePolygon's `CURSOR_SPEED_THRESHOLD`, in points a millisecond: slower, the way is given up.
const SLOW: f32 = 0.1;

/// safePolygon's timeout: resting this long short of the submenu gives the way up.
const REST_MS: u64 = 40;

/// safePolygon's `POLYGON_BUFFER`.
const BUFFER: f32 = 0.5;

struct Grace {
    exit: Point<Pixels>,
    row: Bounds<Pixels>,
    /// Where the pointer last was, and when (the speed).
    last: (Point<Pixels>, std::time::Instant),
    turn: u64,
    /// What the row the pointer reached would have done, kept for when the way ends.
    pending: Option<Act>,
}

thread_local! {
    static GRACE: RefCell<Option<Grace>> = const { RefCell::new(None) };
    static GEN: Cell<u64> = const { Cell::new(0) };
    /// The open submenus as last painted, outermost first: a submenu's row may open one of its own.
    pub(super) static SUB: RefCell<Vec<Bounds<Pixels>>> = const { RefCell::new(vec![]) };
    /// The pointer's last point.
    static LAST: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
    /// The menus drawn, for the row under the pointer (`hovered_row`).
    pub(super) static MENUS: RefCell<Vec<std::rc::Weak<RefCell<Rows>>>> = const { RefCell::new(vec![]) };
    /// The row whose submenu waits out `SUB_DELAY_MS`.
    static RESTING: RefCell<Option<ElementId>> = const { RefCell::new(None) };
}

/// Whether `p` is in safePolygon's trough between `row` and the submenu at `sub` (as tall as the
/// shorter of the two): there the submenu waits however slowly the pointer goes.
fn trough(p: Point<Pixels>, row: Bounds<Pixels>, sub: Bounds<Pixels>) -> bool {
    let (top, bottom) =
        if sub.size.height > row.size.height { (row.top(), row.bottom()) } else { (sub.top(), sub.bottom()) };
    let (a, b) = if sub.center().x > row.center().x {
        (row.right() - px(1.), sub.left() + px(1.))
    } else {
        (sub.right() - px(1.), row.left() + px(1.))
    };
    p.x >= a.min(b) && p.x <= a.max(b) && p.y >= top && p.y <= bottom
}

/// Whether `p` is on the pointer's way from `exit`, where it left `row`, to the submenu at `sub`:
/// the trough, or safePolygon's quadrilateral from just behind `exit` to the submenu's near edge (a
/// triangle when the submenu is the taller).
pub(crate) fn on_the_way(p: Point<Pixels>, exit: Point<Pixels>, row: Bounds<Pixels>, sub: Bounds<Pixels>) -> bool {
    if trough(p, row, sub) {
        return true;
    }
    let f = |v: Pixels| f32::from(v);
    let (x, y) = (f(exit.x), f(exit.y));
    let right = sub.center().x > row.center().x;
    let taller = sub.size.height > row.size.height;
    let from_bottom = y > f(sub.bottom()) - f(sub.size.height) / 2.;
    let off = if taller { BUFFER / 2. } else { BUFFER * 4. };
    let (one, two) = if taller {
        (y + off, y - off)
    } else if from_bottom {
        (y + off, y + off)
    } else {
        (y - off, y - off)
    };
    let (near, far) =
        if right { (f(sub.left()) + BUFFER, f(sub.right())) } else { (f(sub.right()) - BUFFER, f(sub.left())) };
    let (top_x, bottom_x) =
        if from_bottom { (near, if taller { near } else { far }) } else { (if taller { near } else { far }, near) };
    let cx = if right { x - BUFFER } else { x + BUFFER + 1. };
    in_quad((f(p.x), f(p.y)), &[(cx, one), (cx, two), (top_x, f(sub.top())), (bottom_x, f(sub.bottom()))])
}

/// safePolygon's `isPointInQuadrilateral` (ray casting, edges in order).
fn in_quad(p: (f32, f32), q: &[(f32, f32); 4]) -> bool {
    let mut inside = false;
    for i in 0..4 {
        let ((xi, yi), (xj, yj)) = (q[i], q[(i + 1) % 4]);
        if (yi >= p.1) != (yj >= p.1) && p.0 <= (xj - xi) * (p.1 - yi) / (yj - yi) + xi {
            inside = !inside;
        }
    }
    inside
}

/// The pointer is on its way to a submenu: the rows it crosses wait.
pub(super) fn holding() -> bool {
    GRACE.with(|g| g.borrow().is_some())
}

/// Ends the way; with `run`, the row the pointer reached has its way now.
fn end_grace(run: bool, window: &mut Window, cx: &mut App) {
    let Some(g) = GRACE.with(|g| g.borrow_mut().take()) else { return };
    if let Some(f) = g.pending.filter(|_| run) {
        f(window, cx);
    }
    window.refresh();
}

/// Marks where the open submenu is, for its row's way (`Popover::submenu` adds it).
pub(crate) fn submenu_area() -> impl IntoElement {
    // a few at most: under a popover that isn't a menu nothing clears them. It spans the rows, not the
    // padding round them (a child the box's height would be counted as its content, the padding again
    // on top, and a submenu that fits would scroll): the box is `PAD` more above and below.
    let mark = |b: Bounds<Pixels>| {
        Bounds::new(point(b.origin.x, b.origin.y - px(PAD)), size(b.size.width, b.size.height + px(2. * PAD)))
    };
    canvas(
        move |b, _, _| {
            SUB.with(|s| {
                let mut s = s.borrow_mut();
                if s.len() >= 4 {
                    s.remove(0);
                }
                s.push(mark(b))
            })
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top(px(PAD))
    .bottom(px(PAD))
    .left_0()
    .right_0()
}

/// The open submenu `row` opens: the one beside it, nearest across (a submenu holding the row is
/// the one the row is in, not its own); of two as near, the one painted last.
fn row_sub(row: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    let gap = |s: &Bounds<Pixels>| {
        f32::from(if s.center().x > row.center().x { s.left() - row.right() } else { row.left() - s.right() })
    };
    SUB.with(|s| {
        s.borrow()
            .iter()
            .rev()
            .filter(|s| !s.contains(&row.center()))
            .copied()
            .min_by(|a, b| gap(a).abs().total_cmp(&gap(b).abs()))
    })
}

/// Follows the pointer for the open submenu's row painted at `row`.
pub(super) fn watch_grace(row: Bounds<Pixels>, window: &mut Window) {
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let (p, last) = (ev.position, LAST.with(|l| l.replace(Some(ev.position))));
        let sub = row_sub(row);
        // back on the row, or there: no way to go
        if row.contains(&p) || sub.is_some_and(|s| s.contains(&p)) {
            end_grace(false, window, cx);
            return;
        }
        let Some(sub) = sub else { return };
        // the executor's clock, as the way's timer: a slow machine's test isn't a slow pointer
        let now = cx.background_executor().now();
        let mine = GRACE.with(|g| g.borrow().as_ref().map(|g| (g.row == row, g.exit, g.last)));
        match mine {
            Some((true, exit, (lp, lt))) => {
                let ms = now.duration_since(lt).as_secs_f32() * 1e3;
                let (dx, dy) = (f32::from(p.x - lp.x), f32::from(p.y - lp.y));
                let slow = ms > 0. && (dx * dx + dy * dy).sqrt() < ms * SLOW;
                GRACE.with(|g| {
                    if let Some(g) = g.borrow_mut().as_mut() {
                        g.last = (p, now);
                    }
                });
                // in the trough: no clock, however slow
                if trough(p, row, sub) {
                    GRACE.with(|g| {
                        if let Some(g) = g.borrow_mut().as_mut() {
                            g.turn = GEN.with(|n| {
                                n.set(n.get() + 1);
                                n.get()
                            })
                        }
                    })
                } else if slow || !on_the_way(p, exit, row, sub) {
                    end_grace(true, window, cx)
                } else {
                    let turn = grace_clock(window, cx);
                    GRACE.with(|g| {
                        if let Some(g) = g.borrow_mut().as_mut() {
                            g.turn = turn
                        }
                    })
                }
            }
            Some((false, ..)) => {}
            // just off the row, not by its far side, and on the way: the submenu waits
            None if last.is_some_and(|l| row.contains(&l)) => {
                let right = sub.center().x > row.center().x;
                let far = if right { p.x <= row.left() + px(1.) } else { p.x >= row.right() - px(1.) };
                if far || !on_the_way(p, p, row, sub) {
                    return;
                }
                let turn = grace_clock(window, cx);
                GRACE.with(|g| *g.borrow_mut() = Some(Grace { exit: p, row, last: (p, now), turn, pending: None }));
            }
            None => {}
        }
    });
    // a click or a key: no waiting
    window.on_mouse_event(|_: &MouseDownEvent, phase, _, _| {
        if phase == DispatchPhase::Capture {
            GRACE.with(|g| g.borrow_mut().take());
        }
    });
    window.on_key_event(|_: &KeyDownEvent, phase, _, _| {
        if phase == DispatchPhase::Capture {
            GRACE.with(|g| g.borrow_mut().take());
        }
    });
}

/// A new turn of the way's clock: unless the pointer moves on (a newer turn), the way ends
/// `REST_MS` from now.
fn grace_clock(window: &mut Window, cx: &mut App) -> u64 {
    let turn = GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let w = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(REST_MS)).await;
        let _ = w.update(cx, |_, window, cx| {
            if GRACE.with(|g| g.borrow().as_ref().is_some_and(|g| g.turn == turn)) {
                end_grace(true, window, cx)
            }
        });
    })
    .detach();
    turn
}

/// Keeps `f` for when the way ends if the pointer is on its way to a submenu; false if it isn't.
fn hold(f: Act) -> bool {
    GRACE.with(|g| g.borrow_mut().as_mut().map(|g| g.pending = Some(f)).is_some())
}

/// The menu row under the pointer, among the menus drawn.
fn hovered_row(window: &Window) -> Option<ElementId> {
    MENUS.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|w| w.strong_count() > 0);
        m.iter()
            .filter_map(|w| w.upgrade())
            .find_map(|r| r.borrow().now.iter().find(|x| x.hit.is_hovered(window)).map(|x| x.id.clone()))
    })
}

/// `f` once the pointer has rested `SUB_DELAY_MS` on the row it is on now (Base UI's `delay`; at
/// once off a menu's rows); then, if it is on its way to a submenu, when that way ends.
fn after_rest(f: Act, window: &mut Window, cx: &mut App) {
    let Some(row) = hovered_row(window) else { return f(window, cx) };
    if RESTING.with(|r| r.borrow().as_ref() == Some(&row)) {
        return;
    }
    RESTING.with(|r| *r.borrow_mut() = Some(row.clone()));
    let w = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(SUB_DELAY_MS)).await;
        let _ = w.update(cx, |_, window, cx| {
            if RESTING.with(|r| r.borrow().as_ref() != Some(&row)) {
                return;
            }
            RESTING.with(|r| r.borrow_mut().take());
            if hovered_row(window).as_ref() != Some(&row) {
                return;
            }
            if !hold(f.clone()) {
                f(window, cx)
            }
        });
    })
    .detach();
}

/// `sub_hover` for an `on_mouse_move` handler.
pub(crate) fn sub_move(
    f: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
    let f = Rc::new(f);
    move |ev, window, cx| {
        let (g, e) = (f.clone(), ev.clone());
        let run: Act = Rc::new(move |window, cx| g(&e, window, cx));
        if hold(run.clone()) {
            return;
        }
        after_rest(run, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::on_the_way;

    use gpui::{Bounds, Pixels, point, px, size};

    fn way(exit: (f32, f32), row: Bounds<Pixels>, sub: Bounds<Pixels>, p: (f32, f32)) -> bool {
        on_the_way(point(px(p.0), px(p.1)), point(px(exit.0), px(exit.1)), row, sub)
    }

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn the_way_to_a_submenu_on_the_right() {
        // a row 204..396 at y 100..132, left by its right edge at y 116; the submenu (sideOffset 0 off the row) at 396..596, 97..297
        let (row, sub) = (b(204., 100., 192., 32.), b(396., 97., 200., 200.));
        assert!(way((396., 116.), row, sub, (396.5, 116.)), "the trough between them");
        assert!(way((390., 116.), row, sub, (393., 140.)), "down towards the submenu's bottom corner");
        assert!(way((390., 116.), row, sub, (395., 105.)), "up towards its top corner");
        assert!(!way((390., 116.), row, sub, (380., 160.)), "back under the row");
        assert!(!way((390., 116.), row, sub, (395., 60.)), "above the submenu");
        assert!(!way((390., 116.), row, sub, (391., 200.)), "straight down: off the triangle");
    }

    #[test]
    fn the_way_to_a_submenu_on_the_left() {
        // the page width case: a row 604..796 at y 50..82, left by its left edge; the submenu at 404..604, 47..171
        let (row, sub) = (b(604., 50., 192., 32.), b(404., 47., 200., 124.));
        assert!(way((604., 52.), row, sub, (604., 52.)), "the trough");
        assert!(way((610., 60.), row, sub, (605., 100.)), "down-left towards the submenu's bottom corner");
        assert!(!way((610., 60.), row, sub, (620., 60.)), "back over the row");
        assert!(!way((700., 82.), row, sub, (700., 110.)), "straight down to 阅读模式");
        assert!(!way((610., 60.), row, sub, (605., 20.)), "above the submenu");
    }
}
