//! When a tooltip shows, when it goes, and where it is.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels,
    Point, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext, VisualTestContext, Window, canvas,
    div, point, px, size,
};

use super::{frames, window_view};
use crate::design::focus;
use crate::design::tooltip::{TIP_AT, TipExt as _};

const TIP_WINDOW: (f32, f32) = (600., 400.);

/// A trigger at `.0` and a plain stop after it, under the window's focus root (`.2`, focused first).
struct TipHost(Point<Pixels>, Rc<Cell<Option<Bounds<Pixels>>>>, FocusHandle);
impl Render for TipHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let at = self.1.clone();
        let trigger = div()
            .id("trigger")
            .absolute()
            .left(self.0.x)
            .top(self.0.y)
            .w(px(32.))
            .h(px(32.))
            .on_click(|_, _, _| {})
            .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0());
        let trigger = focus::control(trigger, 4., false, window, cx).tip("Rename", None);
        let next = focus::control(
            div().id("next").absolute().left(px(10.)).top(px(180.)).w(px(32.)).h(px(32.)).on_click(|_, _, _| {}),
            4.,
            false,
            window,
            cx,
        );
        div().id("tip-host").track_focus(&self.2).size_full().child(trigger).child(next)
    }
}

struct Labelled {
    host: Entity<TipHost>,
    cx: VisualTestContext,
    at: Rc<Cell<Option<Bounds<Pixels>>>>,
}
impl Labelled {
    fn open(cx: &mut TestAppContext, p: Point<Pixels>) -> Self {
        let at = Rc::new(Cell::new(None));
        let (v, vcx) = {
            let at = at.clone();
            window_view(cx, move |_, cx| TipHost(p, at, cx.focus_handle()))
        };
        let mut vcx = vcx.clone();
        vcx.simulate_resize(size(px(TIP_WINDOW.0), px(TIP_WINDOW.1)));
        let host = v.read_with(&vcx, |h, _| h.2.clone());
        vcx.update(|window, cx| window.focus(&host, cx));
        vcx.run_until_parked();
        let mut t = Labelled { host: v, cx: vcx, at };
        t.rest(16);
        t
    }
    fn trigger(&mut self) -> Bounds<Pixels> {
        self.at.get().expect("the trigger is drawn")
    }
    fn move_to(&mut self, p: Point<Pixels>) {
        self.cx.simulate_mouse_move(p, None, Modifiers::default());
        self.cx.run_until_parked();
    }
    fn press(&mut self, p: Point<Pixels>) {
        self.cx.simulate_click(p, Modifiers::default());
        self.cx.run_until_parked();
    }
    fn rest(&mut self, ms: u64) {
        frames(&mut self.cx, ms)
    }
    fn tab(&mut self, back: bool) {
        self.cx.simulate_keystrokes(if back { "shift-tab" } else { "tab" });
        self.cx.run_until_parked();
    }
    fn shown(&mut self) -> bool {
        self.bubble().is_some()
    }
    /// The bubble on screen, where it is painted.
    fn bubble(&mut self) -> Option<Bounds<Pixels>> {
        TIP_AT.set(None);
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        TIP_AT.get()
    }
}

/// A pressed trigger's tooltip stays hidden until the pointer leaves
/// it — no label over the menu the press opened — and shows again on the next visit.
#[gpui::test]
fn a_pressed_triggers_tooltip_stays_away_until_the_pointer_comes_back(cx: &mut TestAppContext) {
    let mut t = Labelled::open(cx, point(px(40.), px(40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(1500);
    assert!(t.shown(), "resting on the trigger shows its tooltip");
    t.press(b.center());
    t.rest(1500);
    assert!(!t.shown(), "after a press, with the pointer still on it, it stays hidden");
    t.move_to(b.center() + point(px(1.), px(0.)));
    t.rest(1500);
    assert!(!t.shown(), "moving on the trigger doesn't bring it back");
    t.move_to(point(b.right() + px(60.), b.center().y));
    t.rest(300);
    t.move_to(b.center());
    t.rest(1500);
    assert!(t.shown(), "left and come back: it shows again");
}

/// shadcn's `TooltipProvider` `delayDuration = 0`: the bubble is there as soon as the pointer is;
/// it goes when the pointer does.
#[gpui::test]
fn a_tooltip_comes_and_goes_with_the_pointer(cx: &mut TestAppContext) {
    let mut t = Labelled::open(cx, point(px(40.), px(40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(50);
    assert!(t.shown(), "no delay before it shows");
    t.move_to(point(b.right() + px(200.), b.bottom() + px(200.)));
    t.rest(500);
    assert!(!t.shown(), "away from the trigger it goes");
}

/// A trigger the keyboard's ring reaches (Tab) shows its tooltip, the pointer elsewhere;
/// the ring going on takes it away.
#[gpui::test]
fn a_tooltip_follows_the_keyboard(cx: &mut TestAppContext) {
    let mut t = Labelled::open(cx, point(px(200.), px(40.)));
    let b = t.trigger();
    t.move_to(point(px(10.), px(TIP_WINDOW.1 - 10.)));
    t.rest(100);
    assert!(!t.shown(), "nothing hovered, nothing focused: no tooltip");
    t.tab(false);
    t.rest(300);
    let tip = t.bubble().expect("Tab onto the trigger shows its tooltip");
    assert!(tip.top() >= b.bottom(), "below its trigger: {tip:?} {b:?}");
    t.tab(false);
    t.rest(300);
    assert!(!t.shown(), "Tab on past it: gone");
    t.tab(true);
    t.rest(300);
    assert!(t.shown(), "⇧Tab back: shown again");
}

/// The chrome's tooltip (`TipExt::tip`): below its trigger, centred on it, `sideOffset` 4 off it
/// (the arrow in between); where there is no room below, above.
#[gpui::test]
fn a_tooltip_sits_below_or_above_when_there_is_no_room(cx: &mut TestAppContext) {
    let mut t = Labelled::open(cx, point(px(200.), px(40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(300);
    let tip = t.bubble().expect("shown");
    let gap = f32::from(tip.top() - b.bottom());
    assert!((2. ..=8.).contains(&gap), "below the trigger, about 4pt off: {gap} ({tip:?} {b:?})");
    assert!(f32::from(tip.center().x - b.center().x).abs() <= 1.5, "centred on it: {tip:?} {b:?}");
    let mut t = Labelled::open(cx, point(px(200.), px(TIP_WINDOW.1 - 40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(300);
    let tip = t.bubble().expect("shown");
    let gap = f32::from(b.top() - tip.bottom());
    assert!((2. ..=8.).contains(&gap), "no room below: above, about 4pt off: {gap} ({tip:?} {b:?})");
    assert!(tip.bottom() <= px(TIP_WINDOW.1) && tip.top() >= px(0.), "inside the window");
}

/// A trigger that listens for the pointer itself: its tooltip shows and its own listener hears.
/// (One listener an element: two stopped a debug build, and a release build lost the first.)
struct TipAndHover(bool);
impl Render for TipAndHover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .id("both")
                .absolute()
                .left(px(100.))
                .top(px(100.))
                .size(px(30.))
                .tip("Both", None)
                .on_hover(cx.listener(|t, on: &bool, _, _| t.0 = *on)),
        )
    }
}

#[gpui::test]
fn a_tooltip_leaves_the_triggers_own_hover_listener(cx: &mut TestAppContext) {
    let (host, vcx) = window_view(cx, |_, _| TipAndHover(false));
    let mut vcx = vcx.clone();
    vcx.simulate_resize(size(px(600.), px(400.)));
    vcx.run_until_parked();
    frames(&mut vcx, 16);
    let at = |p, vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_move(p, None, Modifiers::default());
        vcx.run_until_parked();
        frames(vcx, 1500);
        TIP_AT.set(None);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        (vcx.update(|_, cx| host.read(cx).0), TIP_AT.get().is_some())
    };
    assert_eq!(at(point(px(115.), px(115.)), &mut vcx), (true, true));
    assert_eq!(at(point(px(400.), px(300.)), &mut vcx), (false, false));
}

/// Folder cards lift their buttons while the pointer is still over them.
#[gpui::test]
fn tooltip_leaves_a_moving_trigger(cx: &mut TestAppContext) {
    let mut t = Labelled::open(cx, point(px(40.), px(40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(50);
    assert!(t.shown());
    t.host.update(&mut t.cx, |h, cx| {
        h.0.y -= px(5.);
        cx.notify();
    });
    t.rest(50);
    assert_eq!(t.trigger().top(), b.top() - px(5.));
    assert!(t.shown());
    t.move_to(b.bottom_right() + point(px(50.), px(50.)));
    t.rest(16);
    assert!(!t.shown(), "leaving the lifted button dismisses its tooltip");
}
