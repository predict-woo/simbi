//! Menus and their submenus under the pointer.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{
    App, Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers, MouseMoveEvent, ParentElement as _,
    Pixels, Point, Render, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _, Styled as _, TestAppContext,
    VisualTestContext, Window, canvas, div, point, px, size,
};

use super::{frames, window_view};
use crate::design::menu::place::{SUB_GAP, SUB_RISE, set_viewport};
use crate::design::menu::{PAD, ROW_H};
use crate::design::{MenuItem, Popover, beside_in, menu_w, sub_move};

const MENU_WINDOW: f32 = 800.;
/// How far a submenu may cover its menu: the menu's padding (`p-1`), and a point of rounding.
const OVERLAP: f32 = 5.;
/// Longer than any menu's entrance (`design::motion`).
const MENU_SETTLE: u64 = 300;

const LONG: [&str; 12] = [
    "long_0", "long_1", "long_2", "long_3", "long_4", "long_5", "long_6", "long_7", "long_8", "long_9", "long_10",
    "long_11",
];

thread_local! {
    /// Where each row was last painted.
    static ROWS: RefCell<HashMap<&'static str, Bounds<Pixels>>> = RefCell::default();
}

struct MenuHost {
    left: f32,
    sub: bool,
    clicked: Vec<&'static str>,
    long: bool,
    shut: bool,
    under: (bool, bool),
}

impl MenuHost {
    /// A row that says where it is painted and that it was clicked.
    fn row(label: &'static str, cx: &mut Context<Self>) -> MenuItem {
        let note = canvas(
            move |b, _, _| {
                ROWS.with(|rows| rows.borrow_mut().insert(label, b));
            },
            |_, _, _, _| {},
        );
        MenuItem::new(label).label(label).child(note.absolute().inset_0()).on_click(cx.listener(move |h, _, _, cx| {
            h.clicked.push(label);
            cx.notify();
        }))
    }

    /// Resting on a row opens the submenu, or shuts it.
    fn opens(on: bool, cx: &mut Context<Self>) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
        sub_move(cx.listener(move |h: &mut Self, _: &MouseMoveEvent, _, cx| {
            if h.sub != on {
                h.sub = on;
                cx.notify();
            }
        }))
    }
}

impl Render for MenuHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.long {
            let rows =
                LONG.iter().enumerate().map(|(i, label)| Self::row(label, cx).disabled(i == 1)).collect::<Vec<_>>();
            let menu = Popover::new("long").menu().w(px(menu_w::SM)).fit(200.).children(rows);
            return div().size_full().child(div().absolute().top(px(20.)).left(px(40.)).child(menu));
        }
        let button = div()
            .id("under")
            .absolute()
            .top(px(20.))
            .left(px(20.))
            .w(px(120.))
            .h(px(32.))
            .on_hover(cx.listener(|h, on: &bool, _, cx| {
                if *on {
                    h.under.1 = true;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|h, _, _, cx| {
                h.under.0 = true;
                cx.notify();
            }));
        if self.shut {
            return div().size_full().child(button);
        }
        let shut = cx.listener(|h: &mut Self, (): &(), _, cx| {
            h.shut = true;
            cx.notify();
        });
        let menu = Popover::new("menu")
            .menu()
            .w(px(menu_w::SM))
            .modal(move |window, cx| shut(&(), window, cx))
            .child(Self::row("alpha", cx).on_mouse_move(Self::opens(false, cx)))
            .child(Self::row("bravo", cx).disabled(true).on_mouse_move(Self::opens(false, cx)))
            .child(Self::row("charlie", cx).submenu(true).open(self.sub).on_mouse_move(Self::opens(true, cx)))
            .child(Self::row("delta", cx).on_mouse_move(Self::opens(false, cx)));
        let sub = self.sub.then(|| {
            let rows = Popover::new("sub")
                .menu()
                .submenu()
                .w(px(menu_w::SM))
                .child(Self::row("xray", cx))
                .child(Self::row("yankee", cx));
            beside_in(menu_w::SM, 2. * ROW_H + PAD - SUB_RISE, SUB_GAP, rows)
        });
        div()
            .size_full()
            .child(button)
            .child(div().absolute().top(px(60.)).left(px(self.left)).child(menu).children(sub))
    }
}

/// The menu the tests open: `alpha`, `bravo` (disabled), `charlie` (opens a submenu of `xray` and
/// `yankee`) and `delta`, over a button the menu covers part of.
struct Opened {
    cx: VisualTestContext,
    host: Entity<MenuHost>,
}

impl Opened {
    fn open(cx: &mut TestAppContext, left: f32) -> Self {
        let (host, vcx) = window_view(cx, move |_, _| MenuHost {
            left,
            sub: false,
            clicked: vec![],
            long: false,
            shut: false,
            under: (false, false),
        });
        let mut vcx = vcx.clone();
        vcx.simulate_resize(size(px(MENU_WINDOW), px(600.)));
        vcx.update(|window, _| {
            set_viewport(window);
            window.refresh();
        });
        vcx.run_until_parked();
        let mut m = Opened { cx: vcx, host };
        // past the menu's entrance (it slides in 8pt): rows are read where they settle
        m.rest(MENU_SETTLE);
        m
    }
    fn row(&mut self, label: &str) -> Option<Bounds<Pixels>> {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        let open = {
            let host = self.host.clone();
            self.cx.update(|_, cx| host.read(cx).sub)
        };
        ROWS.with(|rows| rows.borrow().get(label).copied()).filter(|_| open || !matches!(label, "xray" | "yankee"))
    }
    fn move_to(&mut self, p: Point<Pixels>) {
        self.cx.simulate_mouse_move(p, None, Modifiers::default());
        self.cx.run_until_parked();
    }
    fn click(&mut self, p: Point<Pixels>) {
        self.cx.simulate_click(p, Modifiers::default());
        self.cx.run_until_parked();
    }
    fn rest(&mut self, ms: u64) {
        frames(&mut self.cx, ms)
    }
    fn wheel(&mut self, p: Point<Pixels>, dy: f32) {
        self.cx.simulate_event(ScrollEvent {
            position: p,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
        self.cx.run_until_parked();
    }
    fn under(&mut self) -> (bool, bool, bool) {
        let host = self.host.clone();
        self.cx.update(|_, cx| {
            let h = host.read(cx);
            (h.under.0, h.under.1, !h.shut)
        })
    }
    fn open_long(cx: &mut TestAppContext) -> Self {
        let mut m = Self::open(cx, 40.);
        let host = m.host.clone();
        m.cx.update(|_, cx| {
            host.update(cx, |h, cx| {
                h.long = true;
                cx.notify();
            })
        });
        m.rest(16);
        m
    }
    fn clicked(&mut self) -> Vec<&'static str> {
        let host = self.host.clone();
        self.cx.update(|_, cx| host.read(cx).clicked.clone())
    }
}

fn mid(b: Bounds<Pixels>) -> Point<Pixels> {
    b.center()
}

/// A disabled row takes no click.
#[gpui::test]
fn a_disabled_row_takes_no_click(cx: &mut TestAppContext) {
    let mut m = Opened::open(cx, 40.);
    let bravo = m.row("bravo").expect("bravo is drawn");
    m.move_to(mid(bravo));
    m.click(mid(bravo));
    assert!(m.clicked().is_empty(), "a disabled row's click does nothing");
    let alpha = m.row("alpha").expect("alpha is drawn");
    m.move_to(mid(alpha));
    m.click(mid(alpha));
    assert_eq!(m.clicked(), ["alpha"]);
}

/// Base UI's hover intent: resting on a row opens its submenu, beside the menu, its first row level
/// with the row, wherever the row is painted, on the right where there is room.
#[gpui::test]
fn resting_on_a_row_opens_its_submenu_beside_it(cx: &mut TestAppContext) {
    let mut m = Opened::open(cx, 40.);
    let charlie = m.row("charlie").expect("charlie is drawn");
    m.move_to(mid(charlie));
    m.rest(300);
    let xray = m.row("xray").expect("resting on charlie opens its submenu");
    assert!(
        (f32::from(xray.top() - charlie.top())).abs() <= 1.5,
        "the submenu's first row levels with charlie: {xray:?} {charlie:?}"
    );
    // shadcn's `sideOffset=0` off a row `p-1` inside its menu: the submenu overlaps the menu by that
    assert!(xray.left() >= charlie.right() - px(OVERLAP), "on the right of the menu: {xray:?} {charlie:?}");
}

/// A submenu that would leave the window opens on the menu's other side.
#[gpui::test]
fn a_submenu_with_no_room_opens_on_the_other_side(cx: &mut TestAppContext) {
    let mut m = Opened::open(cx, MENU_WINDOW - 240.);
    let charlie = m.row("charlie").expect("charlie is drawn");
    m.move_to(mid(charlie));
    m.rest(300);
    let xray = m.row("xray").expect("resting on charlie opens its submenu");
    assert!(xray.right() <= charlie.left() + px(OVERLAP), "no room on the right: on the left: {xray:?} {charlie:?}");
    assert!(xray.left() >= px(0.), "inside the window");
}

/// On the way to the open submenu the pointer may cross `delta`, which
/// neither takes over nor shuts it; resting on `delta` short of the submenu does.
#[gpui::test]
fn a_submenu_stays_open_on_the_way_to_it(cx: &mut TestAppContext) {
    let mut m = Opened::open(cx, 40.);
    let charlie = m.row("charlie").expect("charlie is drawn");
    m.move_to(mid(charlie));
    m.rest(300);
    let xray = m.row("xray").expect("the submenu opened");
    let delta = m.row("delta").expect("delta is drawn");
    // from charlie's right half, down and right inside safePolygon's triangle (from where the pointer
    // leaves charlie to the submenu's near edge) to the submenu's lower part: most of the way over
    // delta, 20ms a step (under safePolygon's 40ms rest), about 300ms on it (past the 100ms hover delay)
    let a = point(charlie.left() + charlie.size.width * 0.72, charlie.center().y + px(9.));
    let b = point(xray.left() + px(2.), delta.center().y + px(10.));
    let mut over_delta = 0;
    for i in 1..=20 {
        let t = i as f32 / 20.;
        let p = point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        if delta.contains(&p) && !xray.union(&m.row("yankee").unwrap_or(xray)).contains(&p) {
            over_delta += 1;
        }
        // a slow machine takes real time between moves: only the test's clock counts
        std::thread::sleep(std::time::Duration::from_millis(45));
        m.move_to(p);
        m.rest(20);
    }
    assert!(over_delta * 20 > 150, "the way spends long enough over delta to matter: {over_delta} steps");
    assert!(m.row("xray").is_some(), "crossing the way keeps the submenu: {xray:?}");
    let yankee = m.row("yankee").expect("still there");
    m.click(mid(yankee));
    assert_eq!(m.clicked(), ["yankee"]);
    // open again, then go straight down onto delta and rest there: delta takes over
    let mut m = Opened::open(cx, 40.);
    let charlie = m.row("charlie").expect("charlie is drawn");
    m.move_to(mid(charlie));
    m.rest(300);
    assert!(m.row("xray").is_some());
    let delta = m.row("delta").expect("delta is drawn");
    m.move_to(point(delta.left() + px(8.), delta.center().y));
    m.rest(1000);
    assert!(m.row("xray").is_none(), "resting on a sibling away from the submenu shuts it");
}

/// The wheel scrolls a menu with the pointer over a disabled row.
#[gpui::test]
fn the_wheel_over_a_disabled_row_scrolls_the_menu(cx: &mut TestAppContext) {
    let mut m = Opened::open_long(cx);
    let off = m.row("long_1").expect("the disabled row is drawn");
    let before = m.row("long_0").expect("the first row is drawn").top();
    m.move_to(mid(off));
    m.wheel(mid(off), -60.);
    let after = m.row("long_0").map_or(px(-1e6), |b| b.top());
    assert!(after < before - px(20.), "the menu scrolled under the wheel: {before:?} → {after:?}");
}

/// A press outside the menu closes it and goes no further; what
/// is under the pointer neither lights up nor takes the press.
#[gpui::test]
fn a_press_outside_only_closes_the_menu(cx: &mut TestAppContext) {
    let mut m = Opened::open(cx, 300.);
    let at = point(px(80.), px(36.));
    m.move_to(at);
    assert_eq!(m.under(), (false, false, true), "under an open menu nothing lights up");
    m.click(at);
    // the menu gone, the button under the resting pointer may light: only the press must not reach it
    let (clicked, _, open) = m.under();
    assert_eq!((clicked, open), (false, false), "a press outside only closes the menu");
}

/// A menu keeps the fixed width it is given (`menu_w`: 224 / 256 / 288),
/// not its longest label's, nor a width of the library's own: rows of short labels span all of it.
#[gpui::test]
fn a_menu_keeps_the_width_it_is_given(cx: &mut TestAppContext) {
    let mut m = Opened::open(cx, 100.);
    let (a, d) = (m.row("alpha").expect("alpha is drawn"), m.row("delta").expect("delta is drawn"));
    assert_eq!(a.size.width, d.size.width, "every row spans the menu");
    let w = f32::from(a.size.width);
    assert!((224. - 2. * 4. - 2.0..=224.).contains(&w), "a menu of short labels is still 224 wide (row {w})");
}
