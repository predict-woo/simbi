//! Mermaid diagrams. A code block whose language is Mermaid shows its
//! diagram unless switched to its code (`show_code`, saved as `view="code"`).
//! pele-rs (vendor/pele-rs: pure Rust, following Obsidian's Pele 1.13, no
//! dependencies) parses, lays out and writes the SVG (`fdl_core::diagram`) on a
//! background thread, coloured from the Theme tokens and in the interface font;
//! text is measured by GPUI's SVG renderer, the resvg that then draws it
//! (`img()`), so labels fit their boxes. In a browser the renderer is a module
//! of its own (crates/web-parts), fetched the first time a page has a diagram,
//! not with the client; there the browser measures (canvas `measureText`) and
//! draws it (the SVG as an `<img>`) in the system's own fonts, CJK included, as
//! with the rest of the page's CJK text (gpui_platform_web's canvas fallback). A diagram
//! that runs across turns to run down when the text column is too narrow for
//! it. Nothing goes over the network but that module; every platform draws.
//! Results are kept in memory by source, look and width: the SVG, small; its
//! pixels (GPUI's asset cache and each window's atlas) only while a window
//! draws it, let go 30 seconds after the last frame that did (`sweep`), as
//! `pictures` does, and drawn from the SVG again if it comes back.

pub(crate) use fdl_core::diagram::Style;
use fdl_core::diagram::{Failure, Palette};
#[cfg(test)]
use fdl_core::diagram::{PIXELS, one_glyph_emoji, pixel_scale, sized};
use gpui::*;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;

/// The code block language (`lang::LANGS`) drawn as a diagram.
pub(crate) const LANG: &str = "Mermaid";
/// The renderer: part of the cache key, so an upgrade draws anew.
const VERSION: &str = "pele-rs 0.6.0 06674734";
/// Cached diagrams before the oldest half is dropped.
const MEMORY: usize = 256;
/// How long a diagram's pixels stay after no window draws it.
const UNSEEN_MS: u64 = 30_000;
/// The sweep's turn while any diagram's pixels are held.
const SWEEP: std::time::Duration = std::time::Duration::from_secs(10);
/// The text column's width is rounded down to this step before it reaches
/// the layout, so a window being resized doesn't draw at every pixel.
const WIDTH_STEP: f32 = 40.;

/// A drawn diagram: the SVG sized in pixels (`pixels`; GPUI rasterizes an
/// SVG `Image` once at that size, however small it shows) and its size in
/// points.
#[derive(Clone)]
pub(crate) struct Diagram {
    pub(crate) image: Arc<Image>,
    pub(crate) size: (f32, f32),
}

impl Diagram {
    /// A wide chart's inline SVG is sized for the column. Only the viewer needs
    /// the full drawing, and only if its cached preview is smaller.
    pub(crate) fn viewer(&self, window: &mut Window, cx: &mut App) -> Option<Task<Option<Arc<RenderImage>>>> {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let scale = fdl_core::diagram::pixel_scale((w, h), w).min(8192. / w.max(h));
        let target = size(DevicePixels((w * scale) as i32), DevicePixels((h * scale) as i32));
        if target.width.0 < 1 || target.height.0 < 1 {
            return None;
        }
        let cached: Option<Arc<RenderImage>> = None;
        let preview = cached.or_else(|| self.image.clone().get_render_image(window, cx))?;
        let actual = preview.size(0);
        if actual.width >= target.width || actual.height >= target.height {
            return None;
        }
        let image = self.image.clone();
        {
            let renderer = cx.svg_renderer();
            Some(cx.background_executor().spawn(async move {
                let tree = renderer.parse_svg(image.bytes()).ok()?;
                renderer.render_parsed(&tree, SvgSize::ExactSize(target)).ok()
            }))
        }
    }

    /// Copy the same pixels as the editor, including the browser's font fallback.
    pub(crate) fn png(&self, renderer: SvgRenderer) -> Option<Image> {
        let raster: Option<Arc<RenderImage>> = None;
        // The SVG already includes the pixel scale and budget. Skip GPUI's extra 2×.
        let data =
            raster.or_else(|| renderer.render_single_frame(self.image.bytes(), 1. / SMOOTH_SVG_SCALE_FACTOR).ok())?;
        let size = data.size(0);
        let mut pixels = data.as_bytes(0)?.to_vec();
        for p in pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        let img = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, pixels)?;
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(Image::from_bytes(ImageFormat::Png, png.into_inner()))
    }

    /// What `img()` shows.
    pub(crate) fn source(&self) -> ImageSource {
        ImageSource::Image(self.image.clone())
    }
}

/// What a block shows: the diagram, or while drawing / after an error, the
/// last diagram that block drew (if any).
#[derive(Clone)]
pub(crate) enum Look {
    Ready(Diagram),
    Pending(Option<Diagram>),
    Failed(String, Option<Diagram>),
}

/// What one drawing asks for besides the source.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Frame {
    /// The text column's width in points, rounded down to `WIDTH_STEP`.
    pub(crate) width: f32,
    /// Today, 00:00 UTC, in ms since 1970 (a gantt chart's today marker):
    /// fixed for the day so the same note draws the same.
    pub(crate) today: f64,
}

impl Frame {
    pub(crate) fn new(width: f32) -> Frame {
        let ms = fdl_core::time::now_ms() as f64;
        Frame {
            width: (width / WIDTH_STEP).floor().max(1.) * WIDTH_STEP,
            today: (ms / 86_400_000.).floor() * 86_400_000.,
        }
    }

    /// As the renderer takes it; `split_emoji` where resvg draws the picture.
    fn core(self, split_emoji: bool) -> fdl_core::diagram::Frame {
        fdl_core::diagram::Frame { width: self.width, today: self.today, split_emoji }
    }
}

/// The cache key of `source` drawn with `style` in `frame`.
pub(crate) fn key(source: &str, style: &Style, frame: Frame) -> u64 {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for part in [
        VERSION.as_bytes(),
        style.config().as_bytes(),
        &frame.width.to_bits().to_le_bytes(),
        &frame.today.to_bits().to_le_bytes(),
        source.as_bytes(),
    ] {
        h.update(part);
        h.update([0]);
    }
    u64::from_le_bytes(h.finalize()[..8].try_into().unwrap())
}

/// `c` as an opaque `#rrggbb`, laid over `under` when translucent.
fn hex(c: Hsla, under: Hsla) -> String {
    let (c, u) = (Rgba::from(c), Rgba::from(under));
    let ch = |x: f32, y: f32| ((x * c.a + y * (1. - c.a)).clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", ch(c.r, u.r), ch(c.g, u.g), ch(c.b, u.b))
}

/// The interface font is a name only the system's text knows, so a diagram is drawn in its nearest
/// kin, with a Chinese face for what that one lacks.
const FONT: &str = "\"Helvetica Neue\", \"PingFang SC\", sans-serif";
const MONO: &str = "Menlo, \"PingFang SC\", monospace";

pub(crate) fn style() -> Style {
    use crate::theme::Theme;
    let page = Theme::code_bg();
    let x = |c: Hsla| hex(c, page);
    let accent = Theme::primary();
    let caption = x(Theme::text_caption());
    // Fills (pie slices, mindmap and timeline sections): the callout
    // borders, whose text Pele picks black or white for from the colour
    // itself. Gray's own
    // border all but vanishes on the page (#e0e0e0 on #fbfbfb, #313131 on
    // #1f1f1f), so a half caption gray stands in; the eighth is blue and
    // green mixed, as a ninth slice comes round to blue again.
    let hue = |h: &str| crate::theme::callout_border(h).unwrap_or(accent);
    let mix = |a: Hsla, b: Hsla| {
        let (a, b) = (Rgba::from(a), Rgba::from(b));
        Hsla::from(Rgba { r: (a.r + b.r) / 2., g: (a.g + b.g) / 2., b: (a.b + b.b) / 2., a: 1. })
    };
    let series = [
        hue("blue"),
        hue("green"),
        hue("orange"),
        hue("purple"),
        hue("red"),
        hue("yellow"),
        Theme::text_caption().opacity(0.5),
        mix(hue("blue"), hue("green")),
    ];
    // Everything else in those pastels nearly vanishes: lines (git
    // branches, chart lines), quadrant points (#bedbff on #fbfbfb, #2d4563
    // on #1f1f1f); Pele's own series is a mid tone too. Each is mixed with
    // its swatch for that.
    let swatch = |h: &str| crate::theme::hue(h).unwrap_or(accent);
    let strong = |h: &str| mix(hue(h), swatch(h));
    let lines = [
        strong("blue"),
        strong("green"),
        strong("orange"),
        strong("purple"),
        strong("red"),
        strong("yellow"),
        Theme::text_caption(),
        mix(strong("blue"), strong("green")),
    ]
    .map(x);
    let fills = series.map(x);
    Style {
        palette: Palette {
            bg: x(page),
            fg: x(Theme::text()),
            muted: caption.clone(),
            line: caption,
            surface: x(accent.opacity(0.08)),
            surface_alt: x(Theme::bg_overlay()),
            border: x(accent.opacity(0.5)),
            accent: x(accent),
            critical: x(Theme::danger()),
            series: lines,
        },
        fills,
        font: FONT.into(),
        mono: MONO.into(),
    }
}

enum Done {
    Ready(Diagram),
    Failed(String),
}

#[derive(Default)]
struct State {
    done: FxHashMap<u64, Done>,
    /// Insertion order of `done`, to drop the oldest.
    order: VecDeque<u64>,
    /// The last diagram each block drew, kept while a new one draws or fails.
    last: FxHashMap<u64, Diagram>,
    /// The key each block is drawing now: typing asks again per keystroke,
    /// a newer source only starts once the one in flight is back.
    drawing: FxHashMap<u64, u64>,
    /// Diagrams handed to a block to draw, by image id: the image and when
    /// (`pictures::ms`) a block last showed it. Their pixels are held.
    shown: FxHashMap<u64, (Diagram, u64)>,
    /// The sweep runs.
    sweeping: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Changes whenever a drawing finishes: rows with diagrams measure again.
pub(crate) fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

impl State {
    fn remember(&mut self, block: u64, diagram: &Diagram, cx: &mut App) {
        if self.last.get(&block).is_some_and(|old| Arc::ptr_eq(&old.image, &diagram.image)) {
            return;
        }
        let Some(old) = self.last.insert(block, diagram.clone()) else { return };
        // Keep the SVG for undo. GPUI caches its decoded pixels independently and
        // the atlas owns another copy. Release both after this frame, unless shared.
        cx.defer(move |cx| {
            // Keep shared pictures tracked for the sweep even if their other block is off screen.
            let shared = STATE.with_borrow_mut(|s| {
                if s.last.values().any(|d| d.image.id() == old.image.id()) {
                    return true;
                }
                s.shown.remove(&old.image.id());
                false
            });
            if !shared {
                release(old, cx);
            }
        });
    }

    /// `d` is on its way to the screen: its pixels are held, and the sweep runs.
    fn showing(&mut self, d: &Diagram, cx: &mut App) {
        self.shown.insert(d.image.id(), (d.clone(), crate::pictures::ms()));
        if std::mem::replace(&mut self.sweeping, true) {
            return;
        }
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(SWEEP).await;
                if !cx.update(sweep) {
                    break;
                }
            }
        })
        .detach();
    }

    fn insert(&mut self, key: u64, d: Done) {
        if self.done.insert(key, d).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > MEMORY {
            for k in self.order.drain(..MEMORY / 2) {
                self.done.remove(&k);
            }
        }
    }
}

/// Lets go of the pixels of diagrams no window has drawn for `UNSEEN_MS`; the
/// SVG stays. Returns whether any are still held.
fn sweep(cx: &mut App) -> bool {
    let now = crate::pictures::ms();
    // Each live window's last frame: a diagram shown since one of them is on screen.
    let frames: Vec<u64> = {
        let live = cx.windows();
        crate::pictures::FRAME_MS
            .lock()
            .unwrap()
            .iter()
            .filter(|(w, _)| live.iter().any(|l| l.window_id() == *w))
            .map(|(_, t)| *t)
            .collect()
    };
    let gone: Vec<Diagram> = STATE.with_borrow_mut(|s| {
        let cold: Vec<u64> =
            s.shown.iter().filter(|(_, (_, seen))| cold(*seen, &frames, now)).map(|(id, _)| *id).collect();
        let gone = cold.iter().filter_map(|id| s.shown.remove(id)).map(|(d, _)| d).collect();
        s.sweeping = !s.shown.is_empty();
        gone
    });
    for d in gone {
        release(d, cx);
    }
    STATE.with_borrow(|s| s.sweeping)
}

/// A diagram last shown at `seen` goes: no window's last frame (`frames`) drew it, and that
/// was `UNSEEN_MS` ago.
fn cold(seen: u64, frames: &[u64], now: u64) -> bool {
    !frames.iter().any(|f| seen >= *f) && now.saturating_sub(seen) >= UNSEEN_MS
}

/// Frees `d`'s pixels: GPUI's decoded copy and every window's atlas texture.
fn release(d: Diagram, cx: &mut App) {
    if let Some(w) = cx.windows().first()
        && let Ok(Some(im)) = w.update(cx, |_, window, cx| d.image.clone().get_render_image(window, cx))
    {
        cx.drop_image(im, None);
    }
    d.image.remove_asset(cx);
}

/// What block `block` (its id) shows for `source` in the current theme and
/// a text column `width` points wide; starts drawing it in the background
/// when nothing is known yet.
pub(crate) fn look(block: u64, source: &str, width: f32, cx: &mut App) -> Look {
    let style = style();
    let frame = Frame::new(width);
    let key = key(source, &style, frame);
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let last = s.last.get(&block).cloned();
        if let Some(d) = &last {
            s.showing(d, cx);
        }
        match s.done.get(&key) {
            Some(Done::Ready(d)) => {
                let d = d.clone();
                s.remember(block, &d, cx);
                s.showing(&d, cx);
                return Err(Look::Ready(d));
            }
            Some(Done::Failed(m)) => return Err(Look::Failed(m.clone(), last)),
            None => {}
        }
        // One drawing per block at a time; the row asks again when it lands.
        if s.drawing.contains_key(&block) {
            return Err(Look::Pending(last));
        }
        s.drawing.insert(block, key);
        Ok(last)
    });
    match start {
        Err(look) => look,
        Ok(last) => {
            let task = {
                let (source, renderer) = (source.to_string(), cx.svg_renderer());
                cx.background_executor().spawn(async move {
                    fdl_core::perf::timed("mermaid.layout", || draw(&source, &style, frame, &renderer))
                })
            };
            // the web: the renderer's own module, fetched with the first diagram (crate::web_parts)
            cx.spawn(async move |cx| {
                let done = match task.await {
                    Ok(d) => Done::Ready(d),
                    Err(m) => Done::Failed(m),
                };
                cx.update(|cx| {
                    STATE.with_borrow_mut(|s| {
                        s.drawing.remove(&block);
                        if let Done::Ready(d) = &done {
                            s.remember(block, d, cx);
                        }
                        s.insert(key, done);
                    });
                    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    fdl_core::perf::mark("mermaid.landed");
                    cx.refresh_windows();
                });
            })
            .detach();
            Look::Pending(last)
        }
    }
}

/// `source` as a diagram (any thread), Pele's text measured by the resvg
/// that draws it, in the same fonts.
pub(crate) fn draw(source: &str, style: &Style, frame: Frame, renderer: &SvgRenderer) -> Result<Diagram, String> {
    let renderer = renderer.clone();
    let measure: fdl_core::diagram::Measure = std::rc::Rc::new(move |text: &str, f: &fdl_core::diagram::TextFont| {
        let font = SvgTextFont {
            family: f.family,
            size: f.size as f32,
            weight: if f.bold { "bold" } else { "normal" },
            style: if f.italic { "italic" } else { "normal" },
        };
        renderer.measure_text_width(text, &font).map(f64::from).unwrap_or(0.)
    });
    fdl_core::diagram::draw(source, style, frame.core(true), measure).map(drawn).map_err(message)
}

/// A drawing as the block shows it.
fn drawn(d: fdl_core::diagram::Drawn) -> Diagram {
    Diagram {
        image: Arc::new(Image::from_bytes(ImageFormat::Svg, d.svg.into_bytes())),
        size: (d.width as f32, d.height as f32),
    }
}

/// Why a source draws nothing, as the block shows it: where (line:column), what, and the
/// line with a caret under the spot.
fn message(f: Failure) -> String {
    let (syntax, line, column, raw, snippet) = match f {
        Failure::Empty => return "The diagram is empty".into(),
        Failure::TooMuchText => return "The diagram has too much text".into(),
        Failure::NoSize => return "The diagram has no size".into(),
        // The first line is all an unknown type has to point at.
        Failure::Unsupported => return "This kind of diagram isn't supported yet".into(),
        Failure::NotMermaid => return "Not a Mermaid diagram".into(),
        Failure::Error { syntax, line, column, message, snippet } => (syntax, line, column, message, snippet),
    };
    let what = if syntax { plain_syntax(&raw, &snippet, column) } else { raw };
    let mut m = if line > 0 { format!("{line}:{column}: {what}") } else { what };
    if !snippet.is_empty() {
        m.push('\n');
        m.push_str(&snippet);
    }
    m
}

/// A parser's token talk (`Expecting 'end', got '$end'`, `… got 'SQS'`) in
/// plain words: what is missing at the end, or the text it stopped at.
/// Anything else stays as Pele put it.
fn plain_syntax(m: &str, snippet: &str, column: u32) -> String {
    let (wanted, got) = if let Some((w, g)) = m.strip_prefix("Expecting ").and_then(|r| r.rsplit_once(", got ")) {
        (w, g.trim_matches('\''))
    } else if let Some((w, g)) = m.strip_prefix("Expecting token of type ").and_then(|r| r.split_once(" but found ")) {
        (w, g.trim_matches('`').trim())
    } else if m.contains("Unrecognized text") {
        ("", "")
    } else {
        return m.to_string();
    };
    let at: String = snippet
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .skip(column.saturating_sub(1) as usize)
        .skip_while(|c| c.is_whitespace())
        .enumerate()
        .take_while(|&(i, c)| {
            !c.is_whitespace() && (i == 0 || !matches!(c, ',' | ';' | ':' | '[' | ']' | '(' | ')' | '{' | '}' | '"'))
        })
        .map(|(_, c)| c)
        .take(16)
        .collect();
    let ended = matches!(got, "EOF" | "$end" | "EOF_IN_STRUCT" | "NEWLINE" | "NL" | "SPACELINE")
        || (got.is_empty() && !wanted.is_empty())
        || at.is_empty();
    if ended && wanted.contains("'STRUCT_STOP'") {
        "Missing }".into()
    } else if ended && wanted.contains("'end'") {
        "Missing end".into()
    } else if ended {
        "This line is unfinished".into()
    } else {
        format!("Unexpected “{}”", at)
    }
}

#[cfg(test)]
mod tests;
