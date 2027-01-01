//! The dark look, worked out from the light one.
//!
//! Every colour is designed for the light look. In the dark `adapt` mirrors its lightness: the white
//! page turns dark gray, near-black text near-white, tints dark tints, while vivid colours (the
//! accent, coloured text) keep their hue and stay readable. Text highlights have dark colours of
//! their own (`dark_mark`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};

use gpui::{Hsla, Rgba};

static DARK: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// What the page lies on, if the app around says so.
static PAPER: RwLock<Option<Hsla>> = RwLock::new(None);

thread_local! {
    /// The look a `with_dark` block draws in, whatever the window shows.
    static SCHEME: Cell<Option<bool>> = const { Cell::new(None) };
    static ADAPTED: RefCell<HashMap<[u32; 4], Hsla>> = RefCell::new(HashMap::new());
}

pub(crate) fn dark() -> bool {
    SCHEME.with(Cell::get).unwrap_or_else(|| DARK.load(Ordering::Relaxed))
}

pub(crate) fn set_look(is_dark: bool, paper: Hsla) {
    let old_paper = PAPER.write().unwrap_or_else(PoisonError::into_inner).replace(paper);
    if DARK.swap(is_dark, Ordering::Relaxed) != is_dark || old_paper != Some(paper) {
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}

pub(super) fn paper() -> Option<Hsla> {
    *PAPER.read().unwrap_or_else(PoisonError::into_inner)
}

/// Draws in one look whatever the window shows, for tests that compare the two.
#[cfg(test)]
pub(crate) fn with_dark<R>(on: bool, draw: impl FnOnce() -> R) -> R {
    let before = SCHEME.with(|s| s.replace(Some(on)));
    let drawn = draw();
    SCHEME.with(|s| s.set(before));
    drawn
}

/// Changes with the look, so that what was drawn in the old one is drawn again.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// The colour to draw for light-look colour `c`: itself, or in dark mode its dark counterpart.
pub(crate) fn adapt(c: Hsla) -> Hsla {
    if !dark() {
        return c;
    }
    let key = [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()];
    ADAPTED.with(|known| *known.borrow_mut().entry(key).or_insert_with(|| to_dark(c)))
}

/// Lightness mirrored in OKLab: white → L 0.23 (the page, #1c1c1c), the
/// text (L 0.25) → L 0.91, black → white. Chroma and hue are kept; vivid
/// colours (chroma ≥ 0.14) keep their own lightness within 0.62–0.86, pale
/// ones follow the mirror, with a smooth blend between.
fn to_dark(c: Hsla) -> Hsla {
    let Rgba { r, g, b, a } = Rgba::from(c);
    let [ll, oa, ob] = oklab(r, g, b);
    let chroma = (oa * oa + ob * ob).sqrt();
    let mirror = (1.137 - 0.907 * ll).clamp(0., 1.);
    let t = ((chroma - 0.04) / 0.10).clamp(0., 1.);
    let t = t * t * (3. - 2. * t);
    let l2 = mirror + (ll.clamp(0.62, 0.86) - mirror) * t;
    srgb(l2, oa, ob, a)
}

/// WCAG relative luminance of an opaque colour.
fn luminance(c: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = Rgba::from(c);
    let ch = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
}

/// Text in colour (a link, a font colour, a list marker) on the dark page, lifted until it reads:
/// vivid colours keep their own lightness in `to_dark`, which leaves a link blue or a red at about
/// 4:1 on the page; this raises the OKLab lightness (hue and chroma kept) until the colour is `min`
/// times the page's contrast (4.5 for text, 3 for marks). The light look and colours that already
/// read are unchanged.
pub(crate) fn lift(c: Hsla, min: f32) -> Hsla {
    if !dark() {
        return c;
    }
    let pc = Rgba::from(adapt(gpui::white()));
    let page = luminance(pc.into());
    // a translucent colour (Obsidian's faint greys) reads as what it makes over the page
    let Rgba { r, g, b, a } = Rgba::from(c);
    let over = |v: f32, p: f32| p + (v - p) * a;
    let c: Hsla = Rgba { r: over(r, pc.r), g: over(g, pc.g), b: over(b, pc.b), a: 1. }.into();
    let reads = |x: Hsla, m: f32| (luminance(x) + 0.05) / (page + 0.05) >= m;
    if reads(c, min) {
        return c;
    }
    // lifted past `min`: antialiased strokes and 1px edges read about a tenth below their colour
    let min = min * 1.15;
    let reads = |x: Hsla| reads(x, min);
    let Rgba { r, g, b, a } = Rgba::from(c);
    let [l, oa, ob] = oklab(r, g, b);
    let mut up = l;
    while up < 0.98 {
        up = (up + 0.01).min(0.98);
        let x = srgb(up, oa, ob, a);
        if reads(x) {
            return x;
        }
    }
    srgb(0.98, oa, ob, a)
}

/// WCAG contrast of two opaque colours.
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `fg` raised in OKLab lightness (hue and chroma kept) until it reads `min` times against `bg`,
/// with `lift`'s margin for antialiasing: coloured labels on their own tinted chip in the dark.
pub(crate) fn lift_on(fg: Hsla, bg: Hsla, min: f32) -> Hsla {
    if contrast(fg, bg) >= min {
        return fg;
    }
    let Rgba { r, g, b, a } = Rgba::from(fg);
    let [l, oa, ob] = oklab(r, g, b);
    let mut up = l;
    while up < 0.98 {
        up = (up + 0.01).min(0.98);
        let x = srgb(up, oa, ob, a);
        if contrast(x, bg) >= min * 1.15 {
            return x;
        }
    }
    srgb(0.98, oa, ob, a)
}

/// Red, green, blue and how much covers the page.
type Tint = (u8, u8, u8, f32);

/// Feishu's dark text highlights: `--ccmtoken-doc-highlightcolor-{hue}-{soft,solid}` under
/// `html[data-theme="dark"]`, one vivid colour per hue
/// at the light row's and the strong row's opacity, laid over the page (#1a1a1a there, #1c1c1c here),
/// with the page's ink kept on top. (hue, light row, strong row), each (r, g, b, opacity). Grey has a
/// fainter third step, `neutral-light`, which the Feishu look's light grey uses (`dark_mark("gray-faint")`).
const DARK_MARKS: [(&str, Tint, Tint); 8] = [
    ("gray", (80, 80, 80, 0.5), (95, 95, 95, 0.6)),
    ("gray-faint", (67, 67, 67, 0.4), (67, 67, 67, 0.4)),
    ("red", (240, 91, 86, 0.28), (240, 91, 86, 0.47)),
    ("orange", (242, 150, 44, 0.22), (242, 150, 44, 0.36)),
    ("yellow", (245, 226, 49, 0.16), (245, 226, 49, 0.26)),
    ("green", (84, 194, 72, 0.22), (84, 194, 72, 0.36)),
    ("blue", (76, 136, 255, 0.28), (76, 136, 255, 0.46)),
    ("purple", (151, 98, 245, 0.31), (151, 98, 245, 0.51)),
];

/// The dark highlight for `hue` (a `DARK_MARKS` name), light or strong row: opaque, over the page.
pub(crate) fn dark_mark(hue: &str, strong: bool) -> Option<Hsla> {
    let &(_, l, s) = DARK_MARKS.iter().find(|m| m.0 == hue)?;
    let (r, g, b, a) = if strong { s } else { l };
    let Rgba { r: pr, g: pg, b: pb, .. } = Rgba::from(adapt(gpui::white()));
    let m = |v: u8, p: f32| p + (v as f32 / 255. - p) * a;
    Some(Rgba { r: m(r, pr), g: m(g, pg), b: m(b, pb), a: 1. }.into())
}

/// Text drawn on highlight `bg` (`color` already adapted). In the dark the page's ink reads on every
/// `DARK_MARKS` tint as it is; a coloured run is lifted to read on the page and then on the tint
/// itself, so red on red doesn't sink into it (`lift`, `lift_on`).
pub(crate) fn on_mark(c: Hsla, bg: Hsla) -> Hsla {
    if !dark() {
        return c;
    }
    lift_on(lift(c, 4.5), bg, 4.5)
}

#[allow(clippy::excessive_precision)]
fn oklab(r: f32, g: f32, b: f32) -> [f32; 3] {
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

/// OKLab → linear sRGB (unclamped: out of [0, 1] means out of gamut).
#[allow(clippy::excessive_precision)]
fn lrgb(l: f32, oa: f32, ob: f32) -> [f32; 3] {
    let l_ = l + 0.3963377774 * oa + 0.2158037573 * ob;
    let m_ = l - 0.1055613458 * oa - 0.0638541728 * ob;
    let s_ = l - 0.0894841775 * oa - 1.2914855480 * ob;
    let (l_, m_, s_) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_,
    ]
}

fn srgb(l: f32, oa: f32, ob: f32, a: f32) -> Hsla {
    let [r, g, b] = lrgb(l, oa, ob);
    let enc = |v: f32| {
        let v = v.clamp(0., 1.);
        if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 }
    };
    Rgba { r: enc(r), g: enc(g), b: enc(b), a }.into()
}
