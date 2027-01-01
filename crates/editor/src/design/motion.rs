//! How a floating layer comes in (shadcn's `data-open:animate-in fade-in-0 zoom-in-95
//! slide-in-from-*-2`, tw-animate's `enter` keyframes): from transparent, and from 8 back towards
//! the side it hangs off (`data-[side=bottom]:slide-in-from-top-2` …), over `duration-100` (menus,
//! popovers, dialogs) or tw-animate's own 150ms (tooltips), on CSS's `ease`. The 0.95 zoom is left
//! out: GPUI transforms only glyph and icon sprites (`scene.rs`: `MonochromeSprite` and
//! `SubpixelSprite` carry a `TransformationMatrix`; quads, shadows and paths don't), so a card can't
//! be scaled. Going out (`animate-out`) is the caller's: a layer is drawn only while its owner's
//! render returns it (DESIGN_SYSTEM.md, deviation C).
//!
//! ```ignore
//! motion::Enter::new((id, "enter"), popover, motion::MENU)            // the side from the pointer
//! motion::Enter::new("tip", bubble, motion::TIP).side(Some(Side::Top))
//! ```

use gpui::*;
use std::time::Duration;
use std::time::Instant;

/// `duration-100`: menus, popovers, dialogs and their veil.
pub(crate) const MENU: Duration = Duration::from_millis(100);
/// tw-animate's default (`.cn-tooltip-content` names none).
pub(crate) const TIP: Duration = Duration::from_millis(150);
/// `slide-in-from-*-2`.
pub(crate) const SLIDE: f32 = 8.;

/// Sonner's 400ms.
pub(crate) const TOAST: Duration = Duration::from_millis(400);

/// The time the layers move by.
pub(crate) fn now() -> Instant {
    Instant::now()
}

/// Whether layers move: not when the system asks for less motion.
pub(crate) fn on() -> bool {
    !crate::reduce_motion::on()
}

/// CSS's `ease`, `cubic-bezier(.25, .1, .25, 1)`, at `t` in 0..=1.
pub(crate) fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let (x1, y1, x2, y2) = (0.25, 0.1, 0.25, 1.);
    let b = |a: f32, b: f32, s: f32| 3. * a * s * (1. - s) * (1. - s) + 3. * b * s * s * (1. - s) + s * s * s;
    // the curve's x is monotonic: bisect for the s where it reaches t
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..24 {
        let m = (lo + hi) / 2.;
        if b(x1, x2, m) < t { lo = m } else { hi = m }
    }
    b(y1, y2, (lo + hi) / 2.)
}

/// Which side of what opened it a layer is on (Base UI's `data-side`): it slides in from the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Side {
    Top,
    Bottom,
    Left,
    Right,
}
impl Side {
    /// Where it starts, `by` back towards what opened it.
    fn start(self, by: f32) -> Point<Pixels> {
        match self {
            Side::Bottom => point(px(0.), px(-by)),
            Side::Top => point(px(0.), px(by)),
            Side::Right => point(px(-by), px(0.)),
            Side::Left => point(px(by), px(0.)),
        }
    }
}

/// The side a layer at `b` is on, from where the pointer was as it opened (a click on its trigger,
/// a right-click, the row of a submenu): below a pointer above it, beside one off its side; a
/// context menu, hung just under the pointer at its left edge, is on the pointer's right (shadcn's
/// `ContextMenuContent` `side="right"`). None when the pointer is on it (the keyboard opened it).
pub(crate) fn side_of(b: Bounds<Pixels>, p: Point<Pixels>) -> Option<Side> {
    if (p.x - b.left()).abs() <= px(1.) && p.y <= b.top() && p.y >= b.top() - px(6.) {
        return Some(Side::Right);
    }
    if p.y <= b.top() {
        Some(Side::Bottom)
    } else if p.y >= b.bottom() {
        Some(Side::Top)
    } else if p.x <= b.left() {
        Some(Side::Right)
    } else if p.x >= b.right() {
        Some(Side::Left)
    } else {
        None
    }
}

struct Born {
    at: Option<Instant>,
    side: Option<Side>,
}

/// A layer coming in: `child` fades in and slides `SLIDE` in from its `side` over `dur`, counted
/// from the first frame it is drawn under `id` (a layer drawn again under the same id doesn't come
/// in again). It moves where it paints and takes the pointer, never its layout.
pub(crate) struct Enter {
    id: ElementId,
    child: AnyElement,
    dur: Duration,
    side: Option<Option<Side>>,
    toward: Option<Point<Pixels>>,
    by: Option<f32>,
    at: Option<f32>,
}
impl Enter {
    pub(crate) fn new(id: impl Into<ElementId>, child: impl IntoElement, dur: Duration) -> Self {
        Enter {
            id: id.into(),
            child: child.into_any_element(),
            dur,
            side: None,
            toward: None,
            by: Some(SLIDE),
            at: None,
        }
    }
    pub(crate) fn side(mut self, s: Option<Side>) -> Self {
        self.side = Some(s);
        self
    }
    /// Its side from where it is against `p` (`side_of`), not against the pointer: a tooltip's
    /// trigger, which the keyboard may have opened it from.
    pub(crate) fn toward(mut self, p: Point<Pixels>) -> Self {
        self.toward = Some(p);
        self
    }
    /// It slides its own height (or width) rather than `SLIDE` (Sonner's `translateY(100%)`).
    pub(crate) fn whole(mut self) -> Self {
        self.by = None;
        self
    }
    /// Its progress is the caller's (0 out, 1 in): a toast going away as its clock runs out.
    pub(crate) fn at(mut self, k: f32) -> Self {
        self.at = Some(k.clamp(0., 1.));
        self
    }
}
impl Element for Enter {
    type RequestLayoutState = ();
    type PrepaintState = f32;
    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        b: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> f32 {
        let mouse = self.toward.unwrap_or_else(|| window.mouse_position());
        let (want, dur) = (self.side, self.dur.as_secs_f32());
        // the executor's clock: a test's simulated time, the wall's in the app
        let now = cx.background_executor().now();
        let (t, side) = window.with_element_state(id.unwrap(), |s: Option<Born>, _| {
            let s =
                s.unwrap_or_else(|| Born { at: on().then_some(now), side: want.unwrap_or_else(|| side_of(b, mouse)) });
            ((s.at.map_or(1., |a| now.duration_since(a).as_secs_f32() / dur), s.side), s)
        });
        let t = self.at.unwrap_or(t.min(1.));
        if t < 1. && self.at.is_none() {
            window.request_animation_frame();
        }
        let k = ease(t);
        let by = self.by.unwrap_or_else(|| {
            f32::from(if matches!(side, Some(Side::Left | Side::Right)) { b.size.width } else { b.size.height })
        });
        let off = side.map_or(Point::default(), |s| s.start(by * (1. - k)));
        window.with_element_offset(off, |window| self.child.prepaint(window, cx));
        k
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        k: &mut f32,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_element_opacity((*k < 1.).then_some(*k), |window| self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::{Side, ease, side_of};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn ease_is_css_ease() {
        assert!(ease(0.).abs() < 1e-4);
        assert!((ease(1.) - 1.).abs() < 1e-4);
        // cubic-bezier(.25,.1,.25,1) at x = .5 is y ≈ .8024
        assert!((ease(0.5) - 0.8024).abs() < 2e-3, "{}", ease(0.5));
    }

    #[test]
    fn the_side_comes_from_the_pointer() {
        let b = Bounds::new(point(px(100.), px(100.)), size(px(200.), px(120.)));
        assert_eq!(side_of(b, point(px(150.), px(90.))), Some(Side::Bottom), "a button's menu, hung under it");
        assert_eq!(side_of(b, point(px(150.), px(230.))), Some(Side::Top));
        assert_eq!(side_of(b, point(px(90.), px(150.))), Some(Side::Right), "a submenu, beside its row");
        assert_eq!(side_of(b, point(px(310.), px(150.))), Some(Side::Left));
        assert_eq!(side_of(b, point(px(100.), px(96.))), Some(Side::Right), "a context menu, 4 under the pointer");
        assert_eq!(side_of(b, point(px(150.), px(150.))), None, "opened from the keyboard");
    }
}

/// A damped spring per axis; the layout uses (x, y, width), the drop wash (x, y, width, height).
#[derive(Clone, Copy)]
pub(crate) struct Spring<const N: usize = 3> {
    pub p: [f32; N],
    pub v: [f32; N],
    pub target: [f32; N],
    remainder: [f32; N],
}
impl<const N: usize> Spring<N> {
    pub(crate) fn new(p: [f32; N]) -> Self {
        Self::from_to(p, p)
    }
    pub(crate) fn from_to(p: [f32; N], target: [f32; N]) -> Self {
        Self { p, v: [0.; N], target, remainder: [0.; N] }
    }
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        if self.p == self.target && self.v == [0.; N] {
            self.remainder = [0.; N];
            return false;
        }
        let mut moving = false;
        for i in 0..N {
            if self.p[i] == self.target[i] && self.v[i] == 0. {
                self.remainder[i] = 0.;
                continue;
            }
            // Integrate relative to the target. At a deep row's absolute y a substep can be
            // smaller than one float increment, leaving the spring requesting frames forever.
            let mut distance = (self.p[i] - self.target[i]) + self.remainder[i];
            for _ in 0..4 {
                self.v[i] += (-420. * distance - 31. * self.v[i]) * dt / 4.;
                distance += self.v[i] * dt / 4.;
            }
            self.p[i] = self.target[i] + distance;
            self.remainder[i] = distance - (self.p[i] - self.target[i]);
            if distance.abs() < 0.05 && self.v[i].abs() < 0.1 {
                self.p[i] = self.target[i];
                self.v[i] = 0.;
                self.remainder[i] = 0.;
            } else {
                moving = true;
            }
        }
        moving
    }
}

/// A scalar spring for opacities and scales: `k` stiffness, `c` damping
/// (critical at 2√k; below that it overshoots, which is what the pops want).
#[derive(Clone, Copy)]
pub(crate) struct Fade {
    pub p: f32,
    pub v: f32,
    pub to: f32,
    pub(crate) k: f32,
    pub(crate) c: f32,
}
impl Fade {
    pub(crate) const fn new(p: f32, k: f32, c: f32) -> Self {
        Self { p, v: 0., to: p, k, c }
    }
    pub(crate) fn from(mut self, p: f32, to: f32) -> Self {
        self.p = p;
        self.to = to;
        self.v = 0.;
        self
    }
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        if self.p == self.to && self.v == 0. {
            return false;
        }
        for _ in 0..4 {
            self.v += (self.k * (self.to - self.p) - self.c * self.v) * dt / 4.;
            self.p += self.v * dt / 4.;
        }
        if (self.p - self.to).abs() < 0.002 && self.v.abs() < 0.02 {
            self.p = self.to;
            self.v = 0.;
            false
        } else {
            true
        }
    }
    pub(crate) fn unit(&self) -> f32 {
        self.p.clamp(0., 1.)
    }
}

pub(crate) const QUICK: Fade = Fade::new(0., 520., 46.);
