//! Choice controls (shadcn's `Checkbox`, `Switch`, `Tabs` as a segmented control). The checkbox and
//! the switch only draw; the caller's row or button takes the click.
//!
//! ```ignore
//! Checkbox::new(done)
//! Switch::new("wrap", on).disabled(!can)
//! Segmented::new("order").child(Segment::new("asc", "A → Z").selected(asc).on_click(…)).child(…)
//! ```

use super::base::icon;
use super::{color, geo, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// `aria-invalid` on a choice control (corners `r`): a `destructive` edge (`/50` in the dark) unless
/// it is on, and a 3pt `destructive/20` (`/40`) ring round its border.
fn invalid(d: Div, r: f32, on: bool) -> Div {
    let dark = crate::theme::dark();
    let ring = super::alpha(color::destructive(), if dark { 0.4 } else { 0.2 });
    d.relative()
        .when(!on, |d| {
            d.border_color(if dark { super::alpha(color::destructive(), 0.5) } else { color::destructive() })
        })
        .child(super::focus::halo(r, true, ring, super::focus::RING_W))
}

/// The checkbox: 16pt, corners 4, on an `input` hairline with shadow-xs; on, `primary` with a 14pt
/// `primary-foreground` tick (`[&>svg]:size-3.5`).
#[derive(IntoElement)]
pub(crate) struct Checkbox {
    base: Div,
    on: bool,
}
impl Styled for Checkbox {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}
impl Checkbox {
    pub(crate) fn new(on: bool) -> Self {
        Checkbox { base: div(), on }
    }
}
impl RenderOnce for Checkbox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let d = d.size(px(g.checkbox)).flex_none().flex().items_center().justify_center().rounded(px(g.checkbox_r));
        let mut d = if self.on {
            d.bg(color::primary()).child(icon("todo-check", 14., color::primary_foreground()))
        } else {
            d.border_1().border_color(color::input()).bg(color::field()).shadow(shadow::xs())
        };
        d.style().refine(&caller);
        d
    }
}

/// A switch, 32×18.4 (a 1.2pt clear border round a 16pt thumb, in whole device pixels) with shadow-xs: `primary` on, `input`
/// off (`input/80` in the dark); the thumb `background`, in the dark `foreground` off and
/// `primary-foreground` on.
#[derive(IntoElement)]
pub(crate) struct Switch {
    base: Div,
    on: bool,
    disabled: bool,
    invalid: bool,
    key: ElementId,
}
impl Styled for Switch {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}
impl Switch {
    /// A switch that slides to a new state where it is (shadcn's `transition-all`) rather than
    /// jumping: it remembers its last state under `key` and eases the thumb and the track over
    /// `SLIDE` when it flips.
    pub(crate) fn new(key: impl Into<ElementId>, on: bool) -> Self {
        Switch { base: div(), on, disabled: false, invalid: false, key: key.into() }
    }
}

/// How long a switch takes to slide (the thumb's `transition-transform`, about 150ms).
const SLIDE: std::time::Duration = std::time::Duration::from_millis(150);

fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b): (Rgba, Rgba) = (a.into(), b.into());
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
        .into()
}
impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (g, dark, on) = (geo(), crate::theme::dark(), self.on);
        let thumb_of = |on: bool| {
            if !dark {
                color::popover()
            } else if on {
                color::primary_foreground()
            } else {
                color::foreground()
            }
        };
        let track_of = |on: bool| if on { color::primary() } else { color::switch_off() };
        // 0 off, 1 on; one that just flipped is part way there
        let t = {
            // when it last flipped; none: at rest (a browser's clock starts at 0, so no "SLIDE ago")
            let st = window.use_keyed_state((self.key, "switch"), cx, |_, _| (on, None::<std::time::Instant>));
            let (was, at) = *st.read(cx);
            let now = cx.background_executor().now();
            let at = if was != on {
                st.update(cx, |s, _| *s = (on, Some(now)));
                Some(now)
            } else {
                at
            };
            let k = at.map_or(1., |at| (now.duration_since(at).as_secs_f32() / SLIDE.as_secs_f32()).min(1.));
            if k < 1. {
                window.request_animation_frame();
            }
            // ease-out, as Radix's default easing reads
            let e = 1. - (1. - k) * (1. - k);
            if on { e } else { 1. - e }
        };
        let travel = g.switch_w - 2. - g.thumb;
        let h = track_h(g.switch_h, g.thumb, window.scale_factor());
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let d = d
            .flex_none()
            .w(px(g.switch_w))
            .h(px(h))
            .px(px(1.))
            .rounded_full()
            .flex()
            .items_center()
            .bg(mix(track_of(false), track_of(true), t))
            .shadow(shadow::xs())
            .when(self.disabled, |d| d.opacity(0.5))
            .child(div().ml(px(travel * t)).size(px(g.thumb)).rounded_full().bg(mix(
                thumb_of(false),
                thumb_of(true),
                t,
            )));
        // `border border-transparent` in place of the 1pt inset, so `aria-invalid` can colour it
        let mut d = if self.invalid { invalid(d.px_0().border_1(), h / 2., false) } else { d };
        d.style().refine(&caller);
        d
    }
}

/// A switch's track for a `thumb` thumb at scale `s`: `nominal` (18.4) is the thumb and 1.2 above
/// and below it. The layout snaps to device pixels, where 1.2 shares out unevenly (2x: a 37 track
/// round a 32 thumb, 2 above and 3 below), so the clearance is whole device pixels, the same both
/// sides (2x: 36, 2 and 2; 1x: 18, as before).
fn track_h(nominal: f32, thumb: f32, s: f32) -> f32 {
    let clear = ((nominal - thumb) / 2. * s).round().max(1.);
    ((thumb * s).round() + 2. * clear) / s
}

#[cfg(test)]
mod tests {
    #[test]
    fn switch_thumb_sits_level() {
        for s in [1., 1.25, 1.5, 1.75, 2., 2.5, 3.] {
            let (track, thumb) = (super::track_h(18.4, 16., s) * s, (16f32 * s).round());
            assert!((track - track.round()).abs() < 1e-3, "{s}x: the track is whole device pixels ({track})");
            assert!(
                (track.round() - thumb) as i32 % 2 == 0 && track > thumb,
                "{s}x: {track} round {thumb} shares out evenly"
            );
        }
        assert_eq!(super::track_h(18.4, 16., 1.), 18.);
        assert_eq!(super::track_h(18.4, 16., 2.), 18.);
    }
}
