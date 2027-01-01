//! LaTeX equations. katex-rs builds KaTeX's HTML for the source, a small
//! emulation of katex.css (0.16) lays that tree out — glyph runs in the
//! bundled KaTeX fonts, rules from borders, and KaTeX's SVG paths — and the
//! result is painted with GPUI. Every equation renders at a fixed 18px with
//! `\displaystyle` prepended. On the web katex-rs is a module of its own
//! (crates/web-parts), fetched the first time a page has an equation; until
//! it's in, an equation shows its source, faint, where it will be.
mod html;
mod place;

use crate::rich_text::math::html::parse;
use crate::rich_text::math::place::Engine;
use gpui::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// `.katex { font-size: 18px }`.
pub(crate) const FONT_PX: f32 = 18.;

/// Asset path prefix for the SVG pieces generated during layout.
pub(crate) const SVG_PREFIX: &str = "quiet/formula/";

const SIZES: [f32; 11] = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.2, 1.44, 1.728, 2.074, 2.488];

/// The test for rendering as a block (display) equation: multi-line `$$`
/// imports, or `/\\begin\n*\{(equation|split|align|gather|alignat|CD)\}|\\tag/`.
pub(crate) fn is_block(src: &str) -> bool {
    if src.contains('\n') || src.contains("\\tag") {
        return true;
    }
    let mut rest = src;
    while let Some(i) = rest.find("\\begin") {
        let after = rest[i + 6..].trim_start_matches('\n');
        if let Some(body) = after.strip_prefix('{') {
            for env in ["equation", "split", "align", "gather", "alignat", "CD"] {
                if body.strip_prefix(env).is_some_and(|r| r.starts_with('}')) {
                    return true;
                }
            }
        }
        rest = &rest[i + 6..];
    }
    false
}

/// Gives the window the fonts formulas are set in (KaTeX's).
pub(crate) fn load_fonts(cx: &App) {
    if let Err(error) = cx.text_system().add_fonts(crate::assets::math_fonts().map(Cow::Borrowed).collect()) {
        tracing::warn!(%error, "the fonts for formulas did not load");
    }
}

fn register_svg(markup: String) -> SharedString {
    crate::assets::generated(SVG_PREFIX, markup)
}

#[derive(Clone)]
enum Item {
    Text { x: f32, y: f32, line: Box<ShapedLine> },
    Rect { x: f32, y: f32, w: f32, h: f32, color: Hsla },
    Svg { x: f32, y: f32, w: f32, h: f32, path: SharedString, color: Hsla },
}

impl Item {
    fn shift(&mut self, dx: f32, dy: f32) {
        match self {
            Item::Text { x, y, .. } | Item::Rect { x, y, .. } | Item::Svg { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
        }
    }
}

/// A laid-out equation. Coordinates are px with the origin at the left end
/// of the first line's baseline.
pub(crate) struct Math {
    pub(crate) width: f32,
    pub(crate) ascent: f32,
    pub(crate) depth: f32,
    items: Vec<Item>,
    /// `\tag{..}` of a display equation, right-aligned in the row.
    pub(crate) tag: Option<Box<Math>>,
}

impl Math {
    pub(crate) fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for it in &self.items {
            match it {
                Item::Text { x, y, line } => {
                    let lh = line.ascent + line.descent;
                    let _ = line.paint(
                        point(origin.x + px(*x), origin.y + px(*y) - line.ascent),
                        lh,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                Item::Rect { x, y, w, h, color } => {
                    // a rule (a fraction's bar, 0.04em: under a pixel) lies on whole device pixels, at least one:
                    // a quad fills only the pixels whose centres it covers, so a thinner one or one between two
                    // rows vanished, by where the equation sat (`\frac{N}{2}` with no bar, `\frac{n}{2}` with one)
                    let s = window.scale_factor();
                    let (x0, x1) = on_pixels(f32::from(origin.x) + x, *w, s);
                    let (y0, y1) = on_pixels(f32::from(origin.y) + y, *h, s);
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))), *color));
                }
                Item::Svg { x, y, w, h, path, color } => {
                    let b = Bounds::new(point(origin.x + px(*x), origin.y + px(*y)), size(px(*w), px(*h)));
                    let _ = window.paint_svg(b, path.clone(), None, TransformationMatrix::unit(), *color, cx);
                }
            }
        }
    }
}

/// `[at, at + len)` in px moved onto device pixels (`scale` of them to a px): its edges rounded to
/// the nearest, at least one pixel long, as browsers lay borders.
fn on_pixels(at: f32, len: f32, scale: f32) -> (f32, f32) {
    let a = (at * scale).round();
    let b = ((at + len) * scale).round().max(a + 1.);
    (a / scale, b / scale)
}

type Key = (String, bool, u32, u32, u32);

thread_local! {
    static CTX: katex::KatexContext = katex::KatexContext::default();
}

thread_local! {
    static CACHE: RefCell<HashMap<Key, Option<Rc<Math>>>> = RefCell::new(HashMap::new());
    static NUMBERS: RefCell<HashMap<String, u32>> = RefCell::new(HashMap::new());
}

/// How many `(n)` equation numbers `src` shows (`\begin{equation}`,
/// numbered `align` rows, ...), for the document-wide `katexEqnNo` counter.
pub(crate) fn numbers_in(src: &str) -> u32 {
    if !src.contains("\\begin") {
        return 0;
    }
    if let Some(n) = NUMBERS.with(|c| c.borrow().get(src).copied()) {
        return n;
    }
    // (the web, until KaTeX is in: none yet, and nothing kept)
    let Ok(html) = render_html(src, is_block(src)) else { return 0 };
    let n = html.map_or(0, |h| h.matches("eqn-num").count() as u32);
    NUMBERS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 2000 {
            c.clear();
        }
        c.insert(src.to_string(), n);
    });
    n
}

/// Lay out `src` at `font_px`; `None` when KaTeX rejects it (Invalid equation).
/// Equation numbers count up from `eqno + 1` (`counter-reset: katexEqnNo eqno`).
pub(crate) fn layout(
    src: &str,
    display: bool,
    font_px: f32,
    color: Hsla,
    eqno: u32,
    window: &Window,
) -> Option<Rc<Math>> {
    let key = (src.to_string(), display, font_px.to_bits(), u32::from(Rgba::from(color)), eqno);
    if let Some(hit) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let html = match render_html(src, display) {
        Ok(html) => html,
        Err(Loading) => return Some(Rc::new(waiting(src, font_px, color, window))),
    };
    let math = html.and_then(|html| {
        let root = parse(&html)?;
        let mut eng = Engine { ts: window.text_system(), eqno };
        Some(Rc::new(eng.root(&root, display, font_px, color)))
    });
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 2000 {
            c.clear();
        }
        c.insert(key, math.clone());
    });
    math
}

/// The web, KaTeX's module not in yet (it's on its way).
pub(crate) struct Loading;

/// KaTeX's HTML (or MathML) for `src`, `None` when it rejects it.
fn render_html(src: &str, display: bool) -> Result<Option<String>, Loading> {
    katex_out(src, display, false)
}

fn katex_out(src: &str, display: bool, mathml: bool) -> Result<Option<String>, Loading> {
    let expr = format!("\\displaystyle {}", src.trim());
    {
        let settings = katex::types::Settings {
            display_mode: display,
            output: if mathml { katex::types::OutputFormat::Mathml } else { katex::types::OutputFormat::Html },
            throw_on_error: true,
            ..Default::default()
        };
        Ok(CTX.with(|ctx| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                katex::core::render_to_string(ctx, &expr, &settings)
            }))
            .ok()?
            .ok()
        }))
    }
}

/// Changes when KaTeX's module comes in on the web: rows with equations lay out again.
pub(crate) fn generation() -> u64 {
    0
}

/// An equation while KaTeX is on its way: its source on one line, faint, at the size and
/// on the baseline it will have, so the row holds still until it's drawn.
fn waiting(src: &str, font_px: f32, color: Hsla, window: &Window) -> Math {
    let text: String = src.split_whitespace().collect::<Vec<_>>().join(" ");
    let font = Font {
        family: crate::theme::MONO_FONT.into(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    };
    let size = font_px * 0.8;
    let run = TextRun {
        len: text.len(),
        font,
        color: color.opacity(0.35),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(text.into(), px(size), &[run], None);
    let (ascent, depth) = (f32::from(line.ascent), f32::from(line.descent));
    Math {
        width: f32::from(line.width),
        ascent,
        depth,
        items: vec![Item::Text { x: 0., y: 0., line: Box::new(line) }],
        tag: None,
    }
}

thread_local! {
    static VALID: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
}

/// Whether KaTeX accepts `src` as math. Caption display uses this before
/// laying anything out, so an invalid `$…$` can fall back to its source text.
pub(crate) fn valid(src: &str) -> bool {
    if let Some(hit) = VALID.with(|c| c.borrow().get(src).copied()) {
        return hit;
    }
    // (the web, until KaTeX is in: shown as an equation, waiting)
    let Ok(html) = render_html(src, false) else { return true };
    let ok = html.is_some();
    VALID.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 2000 {
            c.clear();
        }
        c.insert(src.to_string(), ok);
    });
    ok
}

#[cfg(test)]
mod tests {
    use super::html::parse;

    use super::is_block;

    fn render_html(src: &str, display: bool) -> Option<String> {
        crate::rich_text::math::render_html(src, display).ok().flatten()
    }

    #[test]
    fn block_detection() {
        assert!(is_block("\\begin{align}a&=b\\end{align}"));
        assert!(is_block("\\begin\n{CD}A @>>> B\\end{CD}"));
        assert!(is_block("x\\tag{1}"));
        assert!(!is_block("\\begin{align*}a\\end{align*}"));
        assert!(!is_block("\\frac{a}{b}"));
    }

    #[test]
    fn multiline_equations_are_display_math() {
        assert!(is_block("V &= I R \\\nQ_c &= 2I"));
    }

    /// Faces are picked by these bits, not by the face's name.
    #[test]
    fn katex_faces_carry_their_style_bits() {
        let be = |d: &[u8], o: usize| u16::from_be_bytes([d[o], d[o + 1]]) as usize;
        let table = |d: &[u8], tag: &[u8]| {
            (0..be(d, 4))
                .map(|i| 12 + 16 * i)
                .find(|&o| &d[o..o + 4] == tag)
                .map(|o| u32::from_be_bytes(d[o + 8..o + 12].try_into().unwrap()) as usize)
                .unwrap()
        };
        let mut n = 0;
        for (p, d) in crate::assets::FILES.iter().filter(|(p, _)| p.starts_with("quiet/fonts/") && p.ends_with(".ttf"))
        {
            let sub = p.rsplit('-').next().unwrap();
            let (it, bd) = (sub.contains("Italic"), sub.contains("Bold"));
            let (fs, ms) = (be(d, table(d, b"OS/2") + 62), be(d, table(d, b"head") + 44));
            assert_eq!((fs & 1 != 0, fs & 0x20 != 0, fs & 0x40 != 0), (it, bd, !it && !bd), "{p} fsSelection");
            assert_eq!((ms & 2 != 0, ms & 1 != 0), (it, bd), "{p} macStyle");
            n += 1;
        }
        assert_eq!(n, 20);
    }

    #[test]
    fn bare_square_root_reserves_the_radical_width() {
        for src in [r"\sqrt n", r"\sqrt 2", r"\sqrt[3]x"] {
            let html = render_html(src, false).unwrap();
            assert!(html.contains("padding-left:"), "{html}");
        }
    }

    #[test]
    fn katex_html_parses() {
        let html = render_html("\\frac{a}{b}+\\sqrt{x}", false).unwrap();
        let root = parse(&html).unwrap();
        assert!(root.find("katex-html").is_some());
        assert!(root.find("frac-line").is_some());
        assert!(render_html("\\frac{a", false).is_none());
    }
}
