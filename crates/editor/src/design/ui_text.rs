//! Interface text: one line that keeps full-width punctuation at full width (`UiText`), and a
//! paragraph of it (`UiPara`).

use crate::fonts::{CJK_PUNCT_FONT, is_cjk_punct};
use crate::theme;
use gpui::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Single-line UI text that keeps full-width punctuation at full width,
/// with an optional colored range (search hits). Inherits the parent text
/// style; honours `text_ellipsis()` against the final width (StyledText
/// caches its first, unconstrained measurement when nowrap).
pub(crate) struct UiText {
    text: SharedString,
    optical: bool,
    end: bool,
    cut: Option<Rc<std::cell::Cell<bool>>>,
}

pub(crate) fn ui_text(text: impl Into<SharedString>) -> UiText {
    UiText { text: text.into(), optical: false, end: false, cut: None }
}

pub(crate) struct UiTextLayout {
    runs: Vec<TextRun>,
    font_size: Pixels,
    line_height: Pixels,
    ellipsis: Option<SharedString>,
    full: Rc<RefCell<Option<ShapedLine>>>,
}

impl UiText {
    /// Centred on its line by what it looks like, not by its font box: GPUI sets the baseline
    /// half the line's ascent minus descent below the box's middle, and a CJK fallback's tall
    /// ascent drops the text half a point under its neighbours (the header row, lined up on the
    /// traffic lights). Lifted so the middle of the capitals sits on the line's middle.
    pub(crate) fn optical(mut self) -> Self {
        self.optical = true;
        self
    }

    pub(crate) fn runs(&self, style: &TextStyle) -> Vec<TextRun> {
        ui_runs(&self.text, style, &[], style.color)
    }
}

/// Text runs that keep full-width punctuation at full width (see
/// [`CJK_PUNCT_FONT`]), with `hits` drawn in `hit_color`.
pub(crate) fn ui_runs(text: &str, style: &TextStyle, hits: &[std::ops::Range<usize>], hit_color: Hsla) -> Vec<TextRun> {
    let mut cuts = vec![0, text.len()];
    for (i, ch) in text.char_indices() {
        if is_cjk_punct(ch) {
            cuts.extend([i, i + ch.len_utf8()]);
        }
    }
    for r in hits {
        cuts.extend([r.start.min(text.len()), r.end.min(text.len())]);
    }
    cuts.sort();
    cuts.dedup();
    cuts.windows(2)
        .map(|w| {
            let mut run = style.to_run(w[1] - w[0]);
            if text[w[0]..w[1]].chars().all(is_cjk_punct) {
                run.font.family = CJK_PUNCT_FONT.into();
            }
            if hits.iter().any(|r| r.start <= w[0] && w[1] <= r.end) {
                run.color = hit_color;
            }
            run
        })
        .collect()
}

/// Longest prefix of `text` (at a char boundary) for which `fits(cut)` holds.
pub(crate) fn truncate_prefix_len(text: &str, mut fits: impl FnMut(usize) -> bool) -> usize {
    let bounds: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
    let (mut lo, mut hi) = (0usize, bounds.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(bounds[mid]) { lo = mid } else { hi = mid - 1 }
    }
    bounds[lo]
}

pub(crate) fn slice_runs(runs: &[TextRun], cut: usize, suffix_runs: &[TextRun]) -> Vec<TextRun> {
    let mut out = vec![];
    let mut at = 0;
    for r in runs {
        if at >= cut {
            break;
        }
        let mut r = r.clone();
        r.len = r.len.min(cut - at);
        at += r.len;
        out.push(r);
    }
    out.extend_from_slice(suffix_runs);
    out
}

/// Longest prefix of `line` that fits `width` together with `suffix`.
pub(crate) fn truncated(
    line: &ShapedLine,
    runs: &[TextRun],
    suffix: &str,
    font_size: Pixels,
    width: Pixels,
    window: &mut Window,
) -> ShapedLine {
    let text = line.text.clone();
    let mut suffix_runs: Vec<TextRun> = runs.last().cloned().into_iter().collect();
    if let Some(r) = suffix_runs.first_mut() {
        r.len = suffix.len();
        r.font.family = theme::UI_FONT.into();
    }
    if crate::bidi::has_rtl(&text) {
        // `x_for_index` runs backwards in RTL lines; binary-search the logical prefix
        // and shape with `suffix` so contextual Arabic forms and visual ellipsis side match.
        let mut best: Option<ShapedLine> = None;
        let cut = truncate_prefix_len(&text, |end| {
            let out = slice_runs(runs, end, &suffix_runs);
            let s: SharedString = format!("{}{}", &text[..end], suffix).into();
            let shaped = window.text_system().shape_line(s, font_size, &out, None);
            if shaped.width <= width {
                best = Some(shaped);
                true
            } else {
                false
            }
        });
        if let Some(shaped) = best.filter(|s| s.text.len() == cut + suffix.len()) {
            return shaped;
        }
        let out = slice_runs(runs, cut, &suffix_runs);
        let s: SharedString = format!("{}{}", &text[..cut], suffix).into();
        return window.text_system().shape_line(s, font_size, &out, None);
    }
    let suffix_w = window.text_system().shape_line(suffix.to_string().into(), font_size, &suffix_runs, None).width;
    let mut cut = 0;
    for (i, ch) in text.char_indices() {
        let end = i + ch.len_utf8();
        if line.x_for_index(end) + suffix_w > width {
            break;
        }
        cut = end;
    }
    let out = slice_runs(runs, cut, &suffix_runs);
    let s: SharedString = format!("{}{}", &text[..cut], suffix).into();
    window.text_system().shape_line(s, font_size, &out, None)
}

thread_local! {
    /// `cap_height`'s answers, by font and size (measured once, then read every frame).
    static CAPS: RefCell<std::collections::HashMap<(FontId, u32), Option<Pixels>>> = RefCell::new(std::collections::HashMap::new());
}

/// The capitals' height from the outline of an "H", else the font's own cap height; None when
/// neither is a height inside the font's ascent.
pub(crate) fn cap_height(ts: &WindowTextSystem, id: FontId, size: Pixels) -> Option<Pixels> {
    let key = (id, f32::from(size).to_bits());
    if let Some(c) = CAPS.with(|m| m.borrow().get(&key).copied()) {
        return c;
    }
    let advance = ts.advance(id, size, 'H').map(|a| a.width).unwrap_or_default();
    let h = ts.typographic_bounds(id, size, 'H').ok().map(|b| b.size.map(|v| v.abs()));
    let c = pick_cap(h, advance, ts.cap_height(id, size), ts.ascent(id, size));
    CAPS.with(|m| m.borrow_mut().insert(key, c));
    c
}

/// `cap_height`'s choice: the "H"'s box `h` when it is narrower than the H's `advance` (an outline),
/// else the font's own cap height `font_cap`; either only inside the `ascent`.
pub(crate) fn pick_cap(h: Option<Size<Pixels>>, advance: Pixels, font_cap: Pixels, ascent: Pixels) -> Option<Pixels> {
    let fits = |c: &Pixels| *c > px(0.) && *c < ascent;
    h.filter(|b| b.width < advance - px(0.01)).map(|b| b.height).filter(fits).or_else(|| Some(font_cap).filter(fits))
}

impl Element for UiText {
    type RequestLayoutState = UiTextLayout;
    type PrepaintState = Option<ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, UiTextLayout) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height.to_pixels(font_size.into(), window.rem_size());
        let runs = if self.text.is_empty() { vec![] } else { self.runs(&style) };
        let ellipsis = style.text_overflow.as_ref().map(
            |(TextOverflow::Truncate(s) | TextOverflow::TruncateStart(s) | TextOverflow::TruncateMiddle(s))| s.clone(),
        );
        let full = Rc::new(RefCell::new(None));
        let (text, r, f, clip) = (self.text.clone(), runs.clone(), full.clone(), ellipsis.is_some());
        let id = window.request_measured_layout(Style::default(), move |known, avail, window, _| {
            let mut slot = f.borrow_mut();
            let line = slot.get_or_insert_with(|| window.text_system().shape_line(text.clone(), font_size, &r, None));
            let mut w = line.width.ceil();
            if clip {
                let limit = known.width.or(match avail.width {
                    AvailableSpace::Definite(x) => Some(x),
                    _ => None,
                });
                if let Some(l) = limit {
                    w = w.min(l);
                }
            }
            size(w, line_height)
        });
        (id, UiTextLayout { runs, font_size, line_height, ellipsis, full })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut UiTextLayout,
        window: &mut Window,
        _: &mut App,
    ) -> Option<ShapedLine> {
        let full = layout.full.borrow().clone()?;
        let cut = layout.ellipsis.is_some() && full.width > bounds.size.width + px(0.5);
        if let Some(c) = &self.cut {
            c.set(cut);
        }
        match &layout.ellipsis {
            Some(suffix) if cut => {
                Some(truncated(&full, &layout.runs, suffix, layout.font_size, bounds.size.width, window))
            }
            _ => Some(full),
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut UiTextLayout,
        line: &mut Option<ShapedLine>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(line) = line {
            let mut origin = bounds.origin;
            if self.optical
                && let Some(run) = layout.runs.first()
            {
                let ts = window.text_system().clone();
                // the capitals' height from an "H": PingFang's own cap height (0.86 em) is its ideographs',
                // and taken at its word it pushed Latin text a point down instead of centring it
                let id = ts.resolve_font(&run.font);
                // the capitals' middle sits (ascent - descent - cap) / 2 below the box's; to whole device pixels
                if let Some(cap) = cap_height(&ts, id, layout.font_size) {
                    let sf = window.scale_factor();
                    origin.y -= px((f32::from(line.ascent - line.descent - cap) / 2. * sf).round() / sf);
                }
            }
            if self.end {
                origin.x += (bounds.size.width - line.width).max(px(0.));
            }
            let _ = line.paint(origin, layout.line_height, TextAlign::Left, None, window, cx);
        }
    }
}
