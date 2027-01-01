//! Toasts (Sonner as shadcn ships it; Radix Toast's parts): a mark by tone, a title, an optional
//! description under it in `muted-foreground`, an optional action (Undo), cancel and close button. Each
//! window keeps its own stack, the newest in front: three show, the ones behind peeking out under
//! the front one until the pointer comes onto the stack, which spreads them out and stops every
//! clock, as the window going to the background does (Sonner pauses while the page is hidden). A
//! toast shows 4s (6s with an action, to leave time to reach it). It comes in from the edge, a whole
//! card's height, fading in, and goes back out the same way over its last .4s (Sonner's
//! `translateY(100%)`, 400ms); dragged 45 towards the edge or the side, it goes (Sonner's swipe).
//! Spreading out and gathering in jump (Sonner eases them over 400ms: DESIGN_SYSTEM.md C). Esc closes the front one only while the keyboard is on the stack (Radix: "When focus is on a
//! Toast, Escape closes it"; Sonner's Toaster): a click on it takes the focus, and it goes back to
//! whoever had it once no toast is left. Esc elsewhere stays with the editor, the menus and so on.
//!
//! ```ignore
//! toast::show(window, Toast::new(ToastTone::Success, "Deleted").action("Undo", |w, cx| …), cx);
//! toast::toaster(window, cx)   // in a window's root, over everything
//! ```

use super::base::icon;
use super::{Pointer, color, geo, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ToastTone {
    Success,
    Error,
    Info,
}

/// Sonner's `width`, `gap` and `visibleToasts`; each toast behind is lifted a `gap` and scaled 5%
/// smaller a step about its centre (`scale(1 - 0.05 i)`), so it peeks out `GAP - 2.5% of its height`.
const WIDTH: f32 = 356.;
const GAP: f32 = 14.;
const SHOWN: usize = 3;
const SCALE: f32 = 0.05;
/// Sonner's `SWIPE_THRESHOLD`.
const SWIPE: f32 = 45.;
/// `[data-title]` line-height 1.5, `[data-description]` 1.4, at 13.
const TITLE_LINE: f32 = 19.5;
const LIFE: f32 = 4.;
/// Sonner's 400ms out (`motion::TOAST`).
const FADE: f32 = 0.4;
/// Sonner's `bottom-right` (shadcn's `Toaster` keeps it), its offset 24 from both edges.
const BOTTOM: f32 = 24.;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a toast says and offers.
#[derive(Clone, IntoElement)]
pub(crate) struct Toast {
    tone: ToastTone,
    title: SharedString,
    close: bool,
}

impl Toast {
    pub(crate) fn new(tone: ToastTone, title: impl Into<SharedString>) -> Self {
        Toast { tone, title: title.into(), close: false }
    }
    fn same(&self, o: &Toast) -> bool {
        self.tone == o.tone && self.title == o.title
    }

    /// The card. `close` closes it (the ✕); `id` keeps its buttons apart.
    fn card(&self, id: u64, close: Option<Run>, _: &Window) -> Stateful<Div> {
        let g = geo();
        let mark = match self.tone {
            ToastTone::Success => "circle-check",
            ToastTone::Error => "octagon-x",
            ToastTone::Info => "info",
        };
        div()
            .id(("toast", id as usize))
            .relative()
            .w(px(WIDTH))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(g.toast_px))
            .py(px(g.toast_py))
            .rounded(px(g.toast_r))
            .bg(color::popover())
            .shadow(shadow::toast())
            .font_family(crate::theme::UI_FONT)
            .text_size(px(13.))
            .line_height(px(super::text::SM_LINE))
            .text_color(color::foreground())
            .child(icon(mark, 16., color::foreground()).flex_none())
            .child(div().flex_1().min_w_0().line_height(px(TITLE_LINE)).child(self.title.clone()))
            .when(self.close, |d| {
                let close = close.clone();
                d.child(
                    div()
                        .id(("toast-close", id as usize))
                        .absolute()
                        .top(px(-7.))
                        .left(px(-7.))
                        .size(px(20.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(color::popover())
                        .border_1()
                        .border_color(color::border())
                        .cursor_control()
                        .hover(|d| d.bg(color::accent()))
                        .child(icon("x", 12., color::foreground()))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            if let Some(c) = &close {
                                c(window, cx)
                            }
                        }),
                )
            })
    }
}

/// Drawn where it is put: its action runs, its ✕ does nothing.
impl RenderOnce for Toast {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        self.card(0, None, window)
    }
}

/// A toast's clock: what has run, and since when it runs again (None: stopped).
struct Clock {
    life: f32,
    ran: Duration,
    since: Option<Instant>,
    closing: bool,
}

impl Clock {
    fn elapsed(&self) -> f32 {
        (self.ran + self.since.map_or(Duration::ZERO, |t| t.elapsed())).as_secs_f32()
    }
    fn over(&self) -> bool {
        self.elapsed() >= self.life
    }
    fn opacity(&self) -> f32 {
        ((self.life - self.elapsed()) / FADE).clamp(0., 1.)
    }
    fn fading(&self) -> bool {
        self.since.is_some() && self.elapsed() > self.life - FADE
    }
    /// How long until the fade starts; None while stopped.
    fn until_fade(&self) -> Option<Duration> {
        self.since.map(|_| Duration::from_secs_f32((self.life - FADE - self.elapsed()).max(0.)))
    }
    fn stop(&mut self) {
        if let Some(t) = self.since.take() {
            self.ran += t.elapsed();
        }
    }
    fn go(&mut self) {
        if self.since.is_none() {
            self.since = Some(Instant::now());
        }
    }
    /// Fade out now, whatever the pointer does.
    fn close(&mut self) {
        self.ran = Duration::from_secs_f32((self.life - FADE).max(self.elapsed().min(self.life)));
        self.since = Some(Instant::now());
        self.closing = true;
    }
}

struct Live {
    id: u64,
    toast: Toast,
    clock: Clock,
}

/// A window's toasts, the newest first; whether the pointer is over them; the stack's focus and
/// whoever had the focus before a click took it.
#[derive(Default)]
struct Stack {
    live: Vec<Live>,
    over: bool,
    focus: Option<FocusHandle>,
    prev: Option<FocusHandle>,
    away: bool,
    drag: Option<Point<Pixels>>,
}

impl Stack {
    /// Once no toast is left to take Esc and the keyboard is still here: where it goes back to
    /// (`give_back`; None inside: nowhere).
    fn release(&mut self, window: &Window) -> Option<Option<FocusHandle>> {
        if self.live.iter().any(|l| !l.clock.closing && !l.clock.over()) {
            return None;
        }
        if !self.focus.as_ref()?.is_focused(window) {
            return None;
        }
        Some(self.prev.take())
    }
}

fn give_back(to: Option<Option<FocusHandle>>, window: &mut Window, cx: &mut App) {
    match to {
        Some(Some(p)) => window.focus(&p, cx),
        Some(None) => window.blur(cx),
        None => {}
    }
}

#[derive(Default)]
struct Toaster {
    stacks: HashMap<WindowId, Stack>,
    next: u64,
}
impl Global for Toaster {}

/// Up to this many wait behind the three shown (each on its own clock) before the oldest goes.
const KEPT: usize = 10;

/// Puts `t` in front of `window`'s stack.
pub(crate) fn show(window: AnyWindowHandle, t: Toast, cx: &mut App) {
    let toaster = cx.default_global::<Toaster>();
    toaster.next += 1;
    let id = toaster.next;
    // a window closed with its toasts up is never drawn again: let its stack go once they are over
    toaster.stacks.retain(|_, s| s.live.iter().any(|l| !l.clock.over()));
    let s = toaster.stacks.entry(window.window_id()).or_default();
    let mut clock = Clock { life: LIFE, ran: Duration::ZERO, since: Some(Instant::now()), closing: false };
    if s.over || s.away {
        clock.stop();
    }
    let stack = &mut s.live;
    // The same note again (a key typed in read-only mode) starts over in front rather than piling up.
    let id = match stack.iter().position(|l| !l.clock.closing && l.toast.same(&t)) {
        Some(i) => stack.remove(i).id,
        None => id,
    };
    stack.insert(0, Live { id, toast: t, clock });
    stack.truncate(KEPT);
    wake(window, cx);
}

/// Esc on the stack: closes the front toast of `window`; false when it has none (Esc goes on).
fn dismiss_front(window: &mut Window, cx: &mut App) -> bool {
    let handle = window.window_handle();
    let Some(s) = cx.default_global::<Toaster>().stacks.get_mut(&handle.window_id()) else { return false };
    let Some(l) = s.live.iter_mut().find(|l| !l.clock.closing && !l.clock.over()) else { return false };
    l.clock.close();
    let to = s.release(window);
    give_back(to, window, cx);
    window.refresh();
    true
}

/// A click on the stack: the keyboard comes to it (Esc then closes the front toast).
fn take_focus(window: &mut Window, cx: &mut App) {
    let Some(s) = cx.default_global::<Toaster>().stacks.get_mut(&window.window_handle().window_id()) else { return };
    let Some(f) = s.focus.clone() else { return };
    if f.is_focused(window) {
        return;
    }
    let prev = window.focused(cx);
    if let Some(s) = cx.default_global::<Toaster>().stacks.get_mut(&window.window_handle().window_id()) {
        s.prev = prev;
    }
    window.focus(&f, cx);
}

/// The ✕, or the action once it has run.
fn close(window: &mut Window, id: u64, cx: &mut App) {
    let handle = window.window_handle();
    if let Some(s) = cx.default_global::<Toaster>().stacks.get_mut(&handle.window_id()) {
        if let Some(l) = s.live.iter_mut().find(|l| l.id == id) {
            l.clock.close();
        }
        let to = s.release(window);
        give_back(to, window, cx);
    }
    wake(handle, cx);
}

/// The pointer came onto the stack or left it: spread it out and stop every clock, or go on.
fn hover(window: AnyWindowHandle, on: bool, cx: &mut App) {
    let Some(s) = cx.default_global::<Toaster>().stacks.get_mut(&window.window_id()) else { return };
    s.over = on;
    let stop = on || s.away;
    for l in s.live.iter_mut().filter(|l| !l.clock.closing) {
        if stop { l.clock.stop() } else { l.clock.go() }
    }
    wake(window, cx);
}

/// A press on the stack and the pointer dragged on: `SWIPE` towards the edge, or to either side,
/// closes the front toast (Sonner's swipe to dismiss).
fn drag(window: &mut Window, at: Option<Point<Pixels>>, cx: &mut App) {
    let handle = window.window_handle();
    let Some(s) = cx.default_global::<Toaster>().stacks.get_mut(&handle.window_id()) else { return };
    let Some(p) = at else {
        s.drag = None;
        return;
    };
    let Some(from) = s.drag else {
        s.drag = Some(p);
        return;
    };
    let (dx, dy) = (f32::from(p.x - from.x), f32::from(p.y - from.y));
    if dy < SWIPE && dx.abs() < SWIPE {
        return;
    }
    s.drag = None;
    if let Some(l) = s.live.iter_mut().find(|l| !l.clock.closing && !l.clock.over()) {
        l.clock.close();
    }
    let to = s.release(window);
    give_back(to, window, cx);
    wake(handle, cx);
}

/// Draws `window` again now and when the next fade starts (the fade's own frames carry it on).
fn wake(window: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, w, _| w.refresh());
    });
    let next = cx
        .try_global::<Toaster>()
        .and_then(|t| t.stacks.get(&window.window_id()))
        .and_then(|s| s.live.iter().filter_map(|l| l.clock.until_fade()).min());
    if let Some(wait) = next {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(wait).await;
            let _ = window.update(cx, |_, w, _| w.refresh());
        })
        .detach();
    }
}

/// This window's stack, over everything 32pt below the top; None when it is empty.
pub(crate) fn toaster(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let handle = window.window_handle();
    let id = handle.window_id();
    let s = cx.default_global::<Toaster>().stacks.get_mut(&id)?;
    s.live.retain(|l| !l.clock.over());
    if s.live.is_empty() {
        // the last one ran out with the keyboard on it
        let mut s = cx.default_global::<Toaster>().stacks.remove(&id)?;
        let to = s.release(window);
        window.defer(cx, move |window, cx| give_back(to, window, cx));
        return None;
    }
    if s.focus.is_none() {
        let f = cx.focus_handle();
        cx.default_global::<Toaster>().stacks.get_mut(&id)?.focus = Some(f);
    }
    let s = cx.default_global::<Toaster>().stacks.get_mut(&id)?;
    // the window gone to the background: every clock waits for it
    let away = !window.is_window_active();
    if away != s.away {
        s.away = away;
        let stop = away || s.over;
        for l in s.live.iter_mut().filter(|l| !l.clock.closing) {
            if stop { l.clock.stop() } else { l.clock.go() }
        }
        if !stop {
            cx.defer(move |cx| wake(handle, cx));
        }
    }
    let s = cx.default_global::<Toaster>().stacks.get_mut(&id)?;
    let (over, focus) = (s.over, s.focus.clone()?);
    if s.live.iter().any(|l| l.clock.fading()) {
        window.request_animation_frame();
    }
    let shown: Vec<_> = s.live.iter().take(SHOWN).map(|l| (l.id, l.toast.clone(), l.clock.opacity())).collect();
    let closer = |id: u64| -> Run { Rc::new(move |window, cx| close(window, id, cx)) };
    // in from the edge and back out to it, a whole card's way, fading (Sonner's `translateY(100%)`)
    let side = super::motion::Side::Top;
    let moving = |id: u64, card: Stateful<Div>, op: f32| {
        let e =
            super::motion::Enter::new(("toast-in", id as usize), card, super::motion::TOAST).side(Some(side)).whole();
        if op < 1. { e.at(op) } else { e }
    };
    let stack_el = if over {
        // spread out: each whole, the newest nearest the edge
        div()
            .flex()
            .flex_col_reverse()
            .gap(px(GAP))
            .children(shown.into_iter().map(|(id, t, op)| moving(id, t.card(id, Some(closer(id)), window), op)))
    } else {
        // the ones behind as bare cards peeking out past the front one (away from the edge), drawn first so it covers them
        let mut it = shown.into_iter();
        let (fid, front, fop) = it.next()?;
        let behind: Vec<_> = it.enumerate().map(|(i, (id, t, op))| (i + 1, id, t, op)).collect();
        div()
            .relative()
            .children(behind.into_iter().rev().map(|(i, id, _, op)| {
                // lifted a gap a step, in the front one's place, then shrunk about its centre: an
                // inner box `SCALE / 2` of the front's height in from the top and the bottom
                let (dy, k) = (-GAP * i as f32, SCALE / 2. * i as f32);
                div().absolute().top(px(dy)).bottom(px(-dy)).left_0().right_0().child(
                    div()
                        .id(("toast-behind", id as usize))
                        .absolute()
                        .top(relative(k))
                        .bottom(relative(k))
                        .left(px(WIDTH * k))
                        .right(px(WIDTH * k))
                        .rounded(px(geo().toast_r))
                        .bg(color::popover())
                        .shadow(shadow::toast())
                        .opacity(op),
                )
            }))
            .child(moving(fid, front.card(fid, Some(closer(fid)), window), fop))
    };
    let vw = window.viewport_size().width;
    let area = div()
        .id("toaster")
        .track_focus(&focus)
        .occlude()
        .on_hover(move |on, _, cx| hover(handle, *on, cx))
        .capture_any_mouse_down(|_, window, cx| take_focus(window, cx))
        .on_mouse_move(|e, window, cx| drag(window, e.dragging().then_some(e.position), cx))
        .on_key_down(|e, window, cx| {
            if e.keystroke.key == "escape" && dismiss_front(window, cx) {
                cx.stop_propagation()
            }
        })
        .child(stack_el);
    let at = anchored().anchor(Anchor::BottomLeft).position(point(px(0.), window.viewport_size().height - px(BOTTOM)));
    Some(
        deferred(
            at.position_mode(AnchoredPositionMode::Window)
                .child(div().w(vw).flex().justify_end().pr(px(BOTTOM)).child(area)),
        )
        .with_priority(crate::design::layer::TOAST)
        .into_any_element(),
    )
}
