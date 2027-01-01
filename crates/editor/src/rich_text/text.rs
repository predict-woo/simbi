//! Custom GPUI element that lays out and paints one block's rich text, its
//! selection, caret and IME marked range. Layout results are written into a
//! shared cache that the editor uses for hit-testing and caret navigation.

use crate::model::{Align, BlockId, Marks, RichText};
use crate::rich_text::equation::{
    EQ_MIDDLE, EQ_STAND_IN, EqBody, EqGeom, EqPlace, ObjSrc, PlacedEq, eq_geom, note_geom,
};
use crate::rich_text::layout::{LayoutCache, Row, TextLayout, caret_bounds, effective_align, hscroll, row_starts};
use crate::rich_text::math;
use crate::rich_text::runs::{
    Highlight, TextSpec, build_runs, code_edge, code_ranges, font_for, meaningful_ranges, span_color,
};
use crate::rich_text::wrap::{adjust_line, wrap_rtl};
use crate::theme::Theme;
use crate::{bidi, theme};
use gpui::*;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

pub(crate) struct RichTextElement {
    pub(crate) id: BlockId,
    pub(crate) text: RichText,
    pub(crate) spec: TextSpec,
    pub(crate) align: Align,
    pub(crate) placeholder: Option<SharedString>,
    pub(crate) placeholder_color: Option<Hsla>,
    /// Horizontal nudge for the placeholder glyphs only (caret stays put).
    pub(crate) placeholder_dx: f32,
    pub(crate) selection: Option<Range<usize>>,
    pub(crate) secondary: Vec<Range<usize>>,
    pub(crate) secondary_ends: Vec<usize>,
    pub(crate) caret: Option<usize>,
    /// The caret sits at the end of a wrapped row: draw it there rather than
    /// at the start of the row below (both are the same text offset).
    pub(crate) caret_row_end: bool,
    pub(crate) marked: Option<Range<usize>>,
    pub(crate) cache: LayoutCache,
    pub(crate) show_caret: bool,
    /// Vim outside Insert: the caret covers the character under it.
    pub(crate) block_caret: bool,
    /// Vim Visual Line (`V`): selected rows fill the block's width.
    pub(crate) line_select: bool,
    pub(crate) highlight: Option<Highlight>,
    /// Find and replace hits as (range, is_current), tinted over the glyphs.
    pub(crate) found: Vec<(Range<usize>, bool)>,
    /// Spelling and grammar: (range, grammar) underlined with a wavy line, red for a
    /// misspelling, green for grammar (editor/proof.rs).
    pub(crate) spelling: Vec<(Range<usize>, bool)>,
    /// Equation numbers shown before this block (`katexEqnNo`).
    pub(crate) eq_counter: u32,
    /// Single-line fields keep their horizontal scroll here, so a long URL
    /// can be read and edited instead of being clipped on the right.
    pub(crate) scroll: Option<Rc<Cell<Pixels>>>,
    /// Unwrapped text as wide as its longest line (at least the parent), for
    /// a scroller around it: a code block that doesn't wrap.
    pub(crate) fit_content: bool,
    /// Drawn only (the outline's copy of a heading): inline objects neither
    /// hover nor press, nor light up with the block's own when it is pressed.
    pub(crate) inert: bool,
    /// Smooth caret: how the page's caret gets to its place.
    pub(crate) glide: Option<super::caret_glide::CaretGlide>,
}

pub(crate) struct Prepared {
    lines: Vec<(usize, WrappedLine)>,
    wrap_width: Option<Pixels>,
    line_height: Pixels,
    /// (height, base_dy) of every row, in order.
    rows: Vec<(Pixels, Pixels)>,
    height: Pixels,
    /// The longest line, the width of a `fit_content` element.
    width: Pixels,
    eqs: Vec<Rc<EqGeom>>,
}

/// What prepaint resolved: equations and the field's horizontal scroll.
pub(crate) struct Prepaint {
    placed: Vec<PlacedEq>,
    sx: Pixels,
}

impl Element for RichTextElement {
    type RequestLayoutState = Rc<RefCell<Option<Prepared>>>;
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state: Rc<RefCell<Option<Prepared>>> = Rc::new(RefCell::new(None));
        let font_size = px(self.spec.size);
        let line_height = px(self.spec.line_height);
        // Lines' ascent and descent, which place the baseline in the line box, are the text's own
        // font's, as a CSS strut does under a fixed line-height. Shaping takes the largest of every run's font: a full-width comma (set in
        // `CJK_PUNCT_FONT`), inline code or a fallback face would move the whole line by
        // 0.3–0.5pt, up or down by the family, as it was typed and deleted.
        let (ascent, descent) = {
            let ts = window.text_system();
            let id = ts.resolve_font(&font_for(&self.spec, &Marks::default()));
            // Font metrics' descent is signed (below the baseline); shaped line layouts' is a distance.
            (ts.ascent(id, font_size), px(f32::from(ts.descent(id, font_size)).abs()))
        };
        let mut eq_src: Vec<(usize, ObjSrc)> = vec![];
        let (text, runs) = if self.text.is_empty() {
            match &self.placeholder {
                Some(ph) => {
                    let mut spec = self.spec.clone();
                    spec.color = self.placeholder_color.unwrap_or(Theme::block_placeholder());
                    let rt = RichText::plain(ph.to_string());
                    let runs = build_runs(&rt, &spec, None, None);
                    (ph.clone(), runs)
                }
                None => (SharedString::default(), vec![]),
            }
        } else {
            let hl = self.highlight.as_ref().map(|f| f(&self.text.text));
            let mut runs = build_runs(&self.text, &self.spec, self.marked.as_ref(), hl.as_ref());
            let mut text = self.text.text.clone();
            for (r, m) in self.text.spans() {
                let Some(obj) = m.inline.as_ref() else { continue };
                if let Some(src) = obj.equation() {
                    for (i, _) in self.text.text[r.clone()].char_indices() {
                        eq_src.push((r.start + i, ObjSrc::Eq(src.to_string())));
                    }
                } else if let Some(id) = obj.footnote() {
                    for (i, _) in self.text.text[r.clone()].char_indices() {
                        eq_src.push((r.start + i, ObjSrc::Note(id.to_string())));
                    }
                }
            }
            if !eq_src.is_empty() {
                // Shape each equation as an invisible stand-in of the same
                // UTF-8 length, widened to the equation's box afterwards.
                for (ix, _) in &eq_src {
                    text.replace_range(*ix..*ix + 3, EQ_STAND_IN);
                }
                let mut off = 0;
                for run in &mut runs {
                    if eq_src.iter().any(|(ix, _)| *ix >= off && *ix < off + run.len) {
                        run.color = transparent_black();
                        run.background_color = None;
                        run.underline = None;
                    }
                    off += run.len;
                }
            }
            (SharedString::from(text), runs)
        };
        // inline code takes room of its own beside the words, its chip's padding plus a
        // gap (Feishu's `margin: 0 2px`), rather than the chip spilling onto its neighbours.
        let code_room = code_edge(&self.spec);
        let code_spans: Vec<Range<usize>> =
            if self.text.is_empty() || self.spec.mono { vec![] } else { code_ranges(&self.text) };
        let wrap = self.spec.wrap;
        let spacing = px(self.spec.letter_spacing);
        let fs = self.spec.size;
        let color = self.spec.color;
        let eq_counter = self.eq_counter;
        let spec = self.spec.clone();
        let mut style = Style::default();
        let fit = self.fit_content && !wrap;
        if fit {
            style.min_size.width = relative(1.).into();
            style.flex_shrink = 0.;
        } else {
            style.size.width = relative(1.).into()
        }
        let st = state.clone();
        let layout_id = window.request_measured_layout(style, move |known, available, window, _cx| {
            let wrap_width = if wrap {
                known.width.or(match available.width {
                    AvailableSpace::Definite(x) => Some(x),
                    _ => None,
                })
            } else {
                None
            };
            if let Some(p) = st.borrow().as_ref()
                && p.wrap_width == wrap_width
            {
                return size(known.width.unwrap_or(if fit { p.width } else { px(0.) }), p.height);
            }
            let custom = spacing != px(0.) || !eq_src.is_empty() || !code_spans.is_empty();
            let mut lines = window
                .text_system()
                .shape_text(text.clone(), font_size, &runs, if custom { None } else { wrap_width }, None)
                .unwrap_or_default();
            let row_w = wrap_width.or(known.width).map_or(f32::INFINITY, f32::from);
            let mut eqno = eq_counter;
            let place = EqPlace { fs, caption: spec.caption_math, row_w, color };
            let eqs: Vec<Rc<EqGeom>> = eq_src
                .iter()
                .map(|(ix, src)| match src {
                    ObjSrc::Eq(src) => {
                        let g = Rc::new(eq_geom(*ix, src, &place, eqno, window));
                        eqno += math::numbers_in(src);
                        g
                    }
                    ObjSrc::Note(id) => Rc::new(note_geom(*ix, id, &spec, window)),
                })
                .collect();
            let mut start = 0;
            let mut out = vec![];
            let mut rows = vec![];
            let mut h = px(0.);
            let mut w = px(0.);
            for mut l in lines.drain(..) {
                let len = l.len();
                let line_eqs: Vec<&EqGeom> =
                    eqs.iter().map(|e| &**e).filter(|e| e.ix >= start && e.ix < start + len).collect();
                if custom && bidi::has_rtl(&l.text) {
                    wrap_rtl(&mut l, spacing, &line_eqs, start, wrap_width, |r| {
                        let mut at = 0;
                        let runs: Vec<TextRun> = runs
                            .iter()
                            .filter_map(|run| {
                                let (a, b) = (at.max(start + r.start), (at + run.len).min(start + r.end));
                                at += run.len;
                                (a < b).then(|| TextRun { len: b - a, ..run.clone() })
                            })
                            .collect();
                        window.text_system().layout_line(&text[start + r.start..start + r.end], font_size, &runs, None)
                    });
                } else if custom {
                    let edges: Vec<(usize, Pixels)> = code_spans
                        .iter()
                        .flat_map(|r| [r.start, r.end])
                        .filter(|&i| i >= start && i <= start + len)
                        .map(|i| (i - start, px(code_room)))
                        .collect();
                    adjust_line(&mut l, spacing, &line_eqs, start, wrap_width, &edges);
                }
                // A line in the text's font alone keeps its own (the same, to rounding).
                let src = &l.unwrapped_layout;
                if (src.ascent - ascent).abs() > px(0.01) || (src.descent - descent).abs() > px(0.01) {
                    let layout = LineLayout {
                        font_size: src.font_size,
                        width: src.width,
                        ascent,
                        descent,
                        runs: src.runs.clone(),
                        len: src.len,
                    };
                    let wrapped = WrappedLineLayout {
                        unwrapped_layout: std::sync::Arc::new(layout),
                        wrap_boundaries: l.wrap_boundaries().into(),
                        wrap_width: l.wrap_width,
                    };
                    let target: &mut std::sync::Arc<WrappedLineLayout> = &mut l;
                    *target = std::sync::Arc::new(wrapped);
                }
                // Row heights: the line box grows to contain equation boxes.
                let layout = &l.unwrapped_layout;
                let base = (line_height - layout.ascent - layout.descent) / 2. + layout.ascent;
                let mut cuts: Vec<usize> = row_starts(&l).into_iter().map(|r| r.0).collect();
                cuts.push(len + 1);
                for c in cuts.windows(2) {
                    let (mut top, mut bottom) = (px(0.), line_height);
                    for e in line_eqs.iter().filter(|e| e.ix - start >= c[0] && e.ix - start < c[1]) {
                        if let Some([t, b]) = e.ext {
                            top = top.min(px(t));
                            bottom = bottom.max(px(b));
                            continue;
                        }
                        let mid = base - px(EQ_MIDDLE * fs);
                        top = top.min(mid + px(e.box_y[0]));
                        bottom = bottom.max(mid + px(e.box_y[1]));
                    }
                    rows.push((bottom - top, -top));
                    h += bottom - top;
                }
                w = w.max(l.width());
                out.push((start, l));
                start += len + 1;
            }
            if out.is_empty() {
                h = line_height;
            }
            *st.borrow_mut() = Some(Prepared { lines: out, wrap_width, line_height, rows, height: h, width: w, eqs });
            size(known.width.unwrap_or(w), h)
        });
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let Some(p) = state.borrow_mut().take() else { return Prepaint { placed: vec![], sx: px(0.) } };
        // Single-line fields scroll horizontally; wrapped ones never do.
        let sx = match &self.scroll {
            Some(cell) if !self.spec.wrap && p.lines.len() == 1 => {
                let (start, line) = &p.lines[0];
                let i = self.caret.unwrap_or(0).saturating_sub(*start);
                let l = &line.unwrapped_layout;
                let rtl =
                    if bidi::has_rtl(&line.text) { bidi::x_for_index(l, &line.text, px(0.)..l.width, i) } else { None };
                let caret_x = rtl.unwrap_or_else(|| l.x_for_index(i));
                let s = hscroll(line.unwrapped_layout.width, caret_x, bounds.size.width, cell.get());
                cell.set(s);
                s
            }
            Some(cell) => {
                cell.set(px(0.));
                px(0.)
            }
            None => px(0.),
        };
        // Text coordinates start `sx` to the left of the visible box; the
        // cached layout then answers hit-testing and IME in window coords.
        let text_origin = point(bounds.left() - sx, bounds.top());
        let lh = p.line_height;
        let mut rows = vec![];
        let mut y = px(0.);
        let showing_placeholder = self.text.is_empty();
        let mut heights = p.rows.iter();
        for (hi, (start, line)) in p.lines.iter().enumerate() {
            let layout = &line.unwrapped_layout;
            let mut bounds_ix = row_starts(line);
            bounds_ix.push((line.len(), layout.width));
            // A line that reads right to left keeps the default (left)
            // alignment against the right edge, except in code blocks (`mono`).
            let align = effective_align(self.align, self.spec.mono, &line.text);
            for w in bounds_ix.windows(2) {
                let (a, xa) = w[0];
                let (b, xb) = w[1];
                let width = xb - xa;
                let align_dx = match align {
                    Align::Left | Align::Justify => px(0.),
                    Align::Center => ((bounds.size.width - width) / 2.).max(px(0.)),
                    Align::Right => (bounds.size.width - width).max(px(0.)),
                };
                let (ra, rb) = if showing_placeholder { (0, 0) } else { (start + a, start + b) };
                let (h, base_dy) = heights.next().copied().unwrap_or((lh, px(0.)));
                rows.push(Row { range: ra..rb, hard: hi, y, h, base_dy, x0: xa, x1: xb, align_dx });
                y += h;
            }
        }
        let mut layout = TextLayout {
            bounds: Bounds::new(text_origin, bounds.size),
            lines: p.lines,
            rows,
            line_height: lh,
            mono: self.spec.mono,
            eqs: vec![],
            buttons: vec![],
        };
        let mut placed = vec![];
        for e in p.eqs {
            let ri = layout.row_for(e.ix);
            let Some(r) = layout.rows.get(ri) else { continue };
            let l = &layout.lines[r.hard].1.unwrapped_layout;
            let x = layout.inline_x_in_row(r, e.ix) - r.x0 + r.align_dx;
            let base = (lh - l.ascent - l.descent) / 2. + l.ascent;
            let line_top = bounds.top() + r.y + r.base_dy;
            let origin = point(
                text_origin.x + x,
                if e.ext.is_some() { line_top } else { line_top + base - px(EQ_MIDDLE * self.spec.size) },
            );
            let [vx, vy, vw, vh] = e.view;
            let view = Bounds::new(point(origin.x + px(vx), origin.y + px(vy)), size(px(vw), px(vh)));
            if e.ext.is_some() {
                layout.buttons.push((e.ix, view));
            } else {
                layout.eqs.push((e.ix, view));
            }
            let hitbox = window.insert_hitbox(view, HitboxBehavior::Normal);
            placed.push(PlacedEq { origin, view, hitbox, geom: e });
        }
        self.cache.borrow_mut().insert(self.id, layout);
        Prepaint { placed, sx }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let cache = self.cache.borrow();
        let Some(layout) = cache.get(&self.id) else { return };
        let lh = layout.line_height;
        // Per hard line: one that reads right to left sits against the right
        // edge (see `prepaint`), except in code blocks (`mono`).
        let gpui_align = |line: &WrappedLine| match effective_align(self.align, self.spec.mono, &line.text) {
            Align::Left | Align::Justify => TextAlign::Left,
            Align::Center => TextAlign::Center,
            Align::Right => TextAlign::Right,
        };
        // Inline code chips behind the text: a grey chip with a 1pt rim,
        // radius 3, 4.5pt beyond the glyphs.
        if !self.text.is_empty() && !self.spec.mono {
            let room = if bidi::has_rtl(&self.text.text) { px(0.) } else { px(code_edge(&self.spec)) };
            for range in code_ranges(&self.text) {
                let rects = layout.rects_for(range);
                let last = rects.len().saturating_sub(1);
                for (k, r) in rects.into_iter().enumerate() {
                    // The end's room lies past the last glyph: the chip stops a gap short of it.
                    let r =
                        if k == last { Bounds::from_corners(r.origin, point(r.right() - room, r.bottom())) } else { r };
                    let inset = px(3.);
                    let (pad, radius) = (theme::CHIP_PAD, theme::CHIP_RADIUS);
                    let r = Bounds::from_corners(
                        point(r.left() - px(pad), r.top() + inset),
                        point(r.right() + px(pad), r.bottom() - inset),
                    );
                    window.paint_quad(quad(
                        r,
                        px(radius),
                        Theme::bg_overlay(),
                        px(1.),
                        Theme::line_border(),
                        BorderStyle::Solid,
                    ));
                }
            }
        }
        for range in meaningful_ranges(&self.text, &self.spec) {
            for r in layout.rects_for(range) {
                let chip = Bounds::from_corners(
                    point(r.left() - px(2.), r.top() + px(3.)),
                    point(r.right() + px(2.), r.bottom() - px(3.)),
                );
                window.paint_quad(fill(chip, Theme::link().opacity(0.12)).corner_radii(px(theme::CHIP_RADIUS)));
            }
        }
        // Text backgrounds sit below selection; glyphs are painted above both.
        let dx = if self.text.is_empty() { px(self.placeholder_dx) } else { px(0.) };
        let sx = prepaint.sx;
        let o = point(bounds.left() + dx - sx, bounds.top());
        // `ellipsis`: each hard line wider than the box, cut where the "…" starts
        let ell = (self.spec.ellipsis && !self.spec.wrap).then(|| {
            let runs = [TextRun {
                len: "…".len(),
                font: font_for(&self.spec, &Marks::default()),
                color: self.spec.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            window.text_system().shape_line("…".into(), px(self.spec.size), &runs, None)
        });
        // Prepaint emits one contiguous group of rows per hard line, even for an
        // empty line. Walk those groups in order instead of rescanning the block.
        let line_rows = || layout.lines.iter().zip(layout.rows.chunk_by(|a, b| a.hard == b.hard));
        let cut: Vec<Option<(Bounds<Pixels>, bool)>> = line_rows()
            .map(|((_, line), rows)| {
                let ell = ell.as_ref()?;
                let l = &line.unwrapped_layout;
                if l.width <= bounds.size.width + px(0.5) {
                    return None;
                }
                // after the last whole character that leaves room for the "…" (never half a glyph)
                let room = bounds.size.width - ell.width;
                let rtl = bidi::rtl_line(&line.text);
                let keep = if bidi::has_rtl(&line.text) {
                    bidi::ellipsis_keep(l, &line.text, room, rtl)
                } else {
                    line.text
                        .char_indices()
                        .map(|(i, c)| l.x_for_index(i + c.len_utf8()))
                        .take_while(|x| *x <= room)
                        .last()
                        .unwrap_or(px(0.))
                };
                let top = rows[0].y;
                let left = if rtl { bounds.right() - keep } else { bounds.left() };
                Some((Bounds::new(point(left, bounds.top() + top), size(keep, lh)), rtl))
            })
            .collect();
        CUT.with(|c| {
            let mut c = c.borrow_mut();
            if cut.iter().any(Option::is_some) {
                c.insert(self.id);
            } else {
                c.remove(&self.id);
            }
        });
        let clipped = |hi: usize, window: &mut Window, f: &mut dyn FnMut(&mut Window)| match cut[hi] {
            Some((c, _)) => window.with_content_mask(Some(ContentMask { bounds: c }), |w| f(w)),
            None => f(window),
        };
        let align_of = |hi: usize, line: &WrappedLine| match cut[hi] {
            Some((_, true)) => TextAlign::Right,
            Some((_, false)) => TextAlign::Left,
            None => gpui_align(line),
        };
        let mut tops = Vec::new();
        for (hi, ((_, line), rows)) in line_rows().enumerate() {
            tops.clear();
            tops.extend(rows.iter().map(|r| r.y + r.base_dy));
            clipped(hi, window, &mut |window| {
                let _ = line.paint_background_rows(o, lh, &tops, align_of(hi, line), Some(bounds), window, cx);
            });
        }
        for sel in self.selection.iter().chain(self.secondary.iter().filter(|r| !r.is_empty())) {
            let rects = if self.line_select {
                if self.text.is_empty() {
                    vec![Bounds::new(bounds.origin, size(bounds.size.width, lh))]
                } else {
                    layout
                        .rows
                        .iter()
                        .filter(|r| r.range.start <= sel.end && (r.range.end > sel.start || r.range.start >= sel.start))
                        .map(|r| Bounds::new(point(bounds.left(), bounds.top() + r.y), size(bounds.size.width, r.h)))
                        .collect()
                }
            } else if self.text.is_empty() {
                vec![Bounds::new(bounds.origin, size(px(5.), lh))]
            } else {
                // Equations show their own selected background instead
                // (`.equation-leaf ::selection` is transparent).
                let mut parts = vec![];
                let mut a = sel.start;
                let mut objs: Vec<usize> = layout.eqs.iter().chain(&layout.buttons).map(|(ix, _)| *ix).collect();
                objs.sort();
                for ix in objs.iter().filter(|ix| sel.start <= **ix && **ix < sel.end) {
                    if a < *ix {
                        parts.push(a..*ix);
                    }
                    a = ix + 3;
                }
                if a < sel.end || parts.is_empty() && a == sel.start {
                    parts.push(a..sel.end);
                }
                parts.into_iter().flat_map(|r| layout.rects_for(r)).collect()
            };
            for r in rects {
                window.paint_quad(fill(r, Theme::selection()));
            }
        }
        // Vim's block caret, under the glyphs so the character stays readable.
        if self.show_caret
            && self.block_caret
            && let Some(c) = self.caret
        {
            let next = fdl_core::editor::core::next_grapheme(&self.text.text, c);
            let rect = (c < self.text.len() && !self.text.text[c..].starts_with('\n'))
                .then(|| layout.rects_for(c..next).into_iter().next())
                .flatten()
                .filter(|r| r.size.width > px(0.));
            let (x, y, w) = match rect {
                Some(r) => (r.left(), r.top(), r.size.width),
                None => {
                    let p = if self.text.is_empty() { bounds.origin } else { layout.position_for(c) };
                    (p.x, p.y, px(self.spec.size * 0.55))
                }
            };
            let font_h = px(self.spec.size * 1.18);
            let mut color = Theme::caret();
            color.a = 0.35;
            window.paint_quad(
                fill(Bounds::new(point(x, y + (lh - font_h) / 2.), size(w, font_h)), color).corner_radii(px(1.)),
            );
        }
        for eq in prepaint.placed.iter().filter(|e| e.geom.ext.is_none()) {
            let ix = eq.geom.ix;
            let selected = self.selection.iter().chain(&self.secondary).any(|s| s.start <= ix && ix + 3 <= s.end);
            let pressed = self.pressed(ix);
            let hovered = self.hovered(eq, window);
            let ph = eq.geom.placeholder;
            let bg = if selected {
                Some(Theme::block_selected())
            } else if pressed {
                Some(if ph { theme::c(0xc9cacb) } else { Theme::fill_pressed() })
            } else if hovered {
                Some(if ph { theme::c(0xdedfe0) } else { Theme::fill_hover_strong() })
            } else if ph {
                Some(theme::c(0xf7f7f7))
            } else {
                None
            };
            if let Some(bg) = bg {
                window.paint_quad(fill(eq.view, bg).corner_radii(px(4.)));
            }
        }
        for (hi, ((_, line), rows)) in line_rows().enumerate() {
            tops.clear();
            tops.extend(rows.iter().map(|r| r.y + r.base_dy));
            clipped(hi, window, &mut |window| {
                let _ = line.paint_rows(o, lh, &tops, align_of(hi, line), Some(bounds), window, cx);
            });
            if let (Some((c, rtl)), Some(e)) = (cut[hi], &ell) {
                let x = if rtl { c.left() - e.width } else { c.right() };
                let _ = e.paint(point(x, c.top()), lh, TextAlign::Left, None, window, cx);
            }
        }
        for eq in prepaint.placed.iter() {
            let o = eq.origin;
            match &eq.geom.body {
                EqBody::Math { math, at, tag_at } => {
                    math.paint(point(o.x + px(at[0]), o.y + px(at[1])), window, cx);
                    if let (Some(tag), Some(t)) = (&math.tag, tag_at) {
                        tag.paint(point(o.x + px(t[0]), o.y + px(t[1])), window, cx);
                    }
                }
                EqBody::Note { .. } => self.paint_note(eq, window, cx),
                EqBody::Text { line, at, icon } => {
                    let top = o.y + px(at[1]) - line.ascent;
                    let _ = line.paint(
                        point(o.x + px(at[0]), top),
                        line.ascent + line.descent,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                    if let Some(i) = icon {
                        let b = Bounds::new(point(o.x + px(i[0]), o.y + px(i[1])), size(px(14.), px(14.)));
                        let _ = window.paint_svg(
                            b,
                            "quiet/icons/equation-error.svg".into(),
                            None,
                            TransformationMatrix::unit(),
                            theme::c(0xff9200),
                            cx,
                        );
                    }
                }
            }
        }
        self.listen_equations(&prepaint.placed, window);
        if !self.text.is_empty() {
            self.paint_strikes(layout, window);
        }
        // Find marks sit over the text box of each hit.
        let box_h = (px(self.spec.size * 1.4)).min(lh);
        for (range, current) in &self.found {
            // Find hits in marker yellow; the current one in orange.
            let color = if *current { theme::ca(0xff9200, 0.45) } else { theme::ca(0xfff100, 0.35) };
            for r in layout.rects_for(range.clone()) {
                let top = r.top() + (lh - box_h) / 2.;
                window.paint_quad(fill(Bounds::new(point(r.left(), top), size(r.size.width, box_h)), color));
            }
        }
        self.paint_spelling(layout, window);
        for range in self.secondary.iter().filter(|r| r.is_empty()) {
            let p = if self.secondary_ends.contains(&range.start) {
                layout.position_at_row_end(range.start)
            } else {
                layout.position_for(range.start)
            };
            let h = px(self.spec.size * 1.18);
            let top = p.y + (lh - h) / 2.;
            window.paint_quad(
                fill(caret_bounds(p.x, top, h, window.scale_factor()), Theme::caret()).corner_radii(px(1.)),
            );
        }
        if (self.show_caret || self.glide.is_some())
            && !self.block_caret
            && let Some(c) = self.caret
        {
            let p = if self.text.is_empty() {
                let dx = match self.align {
                    Align::Left | Align::Justify => px(0.),
                    Align::Center => bounds.size.width / 2.,
                    Align::Right => bounds.size.width - px(2.),
                };
                point(bounds.left() + dx, bounds.top())
            } else if self.caret_row_end {
                layout.position_at_row_end(c)
            } else {
                layout.position_for(c)
            };
            let p = match &self.glide {
                Some(g) => {
                    let (p, moving) = g.step((self.id, c, self.caret_row_end), p, std::time::Instant::now());
                    if moving {
                        window.request_animation_frame()
                    }
                    p
                }
                None => p,
            };
            if !self.show_caret {
                return;
            }
            // The caret: the accent, 2pt wide, the font's ascent + descent tall.
            let font_h = px(self.spec.size * 1.18);
            let top = p.y + (lh - font_h) / 2.;
            window.paint_quad(
                fill(caret_bounds(p.x, top, font_h, window.scale_factor()), Theme::caret()).corner_radii(px(1.)),
            );
        }
    }
}

thread_local! {
    /// Blocks whose text `ellipsis` cut short when last painted (`was_cut`).
    static CUT: RefCell<std::collections::HashSet<BlockId>> = RefCell::new(Default::default());
}

/// Block `id`'s text was cut short with an ellipsis when last painted (a table cell that doesn't wrap).
pub(crate) fn was_cut(id: BlockId) -> bool {
    CUT.with(|c| c.borrow().contains(&id))
}

impl RichTextElement {
    /// GPUI's own strikethrough sits at ~45% of the ascent, right on the
    /// middle stroke of most CJK glyphs, and drops glyphs after a font
    /// fallback switch. Draw it like the browser does instead: through the
    /// middle of the glyph box (done to-dos: 1.6px at 56%, per `.todo-line-through`).
    /// Spelling and grammar's wavy lines, just under the baseline of each row the
    /// range covers.
    fn paint_spelling(&self, layout: &TextLayout, window: &mut Window) {
        if self.spelling.is_empty() {
            return;
        }
        let fs = self.spec.size;
        let font_h = fs * 1.18;
        for (range, grammar) in &self.spelling {
            let color = if *grammar { Theme::grammar() } else { Theme::spelling() };
            let style = UnderlineStyle { thickness: px(1.), color: Some(color), wavy: true };
            for r in layout.rects_for(range.clone()) {
                if r.size.width < px(1.) {
                    continue;
                }
                let y = r.top() + (r.size.height - px(font_h)) / 2. + px(fs * 1.02);
                window.paint_underline(point(r.left(), y), r.size.width, &style);
            }
        }
    }

    fn paint_strikes(&self, layout: &TextLayout, window: &mut Window) {
        let font_h = self.spec.size * 1.3;
        // Feishu's line-through reads at a glance: about a tenth of the size (1.5 at 15), the done to-do's a touch heavier
        let (thickness, at) = if self.spec.strike_all {
            (1.6f32.max(self.spec.size / 9.), 0.56)
        } else {
            ((self.spec.size / 10.).max(1.2), 0.5)
        };
        for (range, m) in self.text.spans() {
            if !(m.strike || self.spec.strike_all) || m.inline.is_some() {
                continue;
            }
            let color = span_color(&self.spec, m);
            for r in layout.rects_for(range) {
                let top = r.top() + (r.size.height - px(font_h)) / 2. + px(font_h * at - thickness / 2.);
                window.paint_quad(fill(Bounds::new(point(r.left(), top), size(r.size.width, px(thickness))), color));
            }
        }
    }
}

#[cfg(test)]
mod wrap_tests {
    use crate::rich_text::wrap::can_break;

    fn breaks(text: &str) -> Vec<usize> {
        let chars: Vec<char> = text.chars().collect();
        (1..chars.len()).filter(|&i| can_break(chars[i - 1], chars[i])).collect()
    }

    #[test]
    fn hangul_wraps_by_word_and_chinese_by_character() {
        assert_eq!(breaks("한국어 문서를 편집합니다"), [4, 8], "only where a word starts");
        assert_eq!(breaks("Quiet.md를 써요"), [10], "a particle stays on its word");
        assert_eq!(breaks("ㅋㅋㅋ 좋아요"), [4]);
        assert_eq!(breaks("你好世界"), [1, 2, 3]);
        assert_eq!(breaks("中文。한국어"), [1, 3], "Chinese still breaks, but not before closing punctuation");
        assert_eq!(breaks("Hello world"), [6]);
    }
}

#[cfg(test)]
mod quote_tests {
    use crate::rich_text::runs::cjk_quotes;

    /// The quotes `cjk_quotes` gives the Chinese face, as the text with those
    /// marked `^` (the others `.`): everything else drops out.
    fn marks(text: &str) -> String {
        let on = cjk_quotes(text);
        text.char_indices()
            .filter(|(_, ch)| crate::rich_text::runs::is_quote(*ch))
            .map(|(at, _)| if on.contains(&at) { '^' } else { '.' })
            .collect()
    }

    #[test]
    fn quotes_in_chinese_text_take_the_chinese_face() {
        // Next to a Han character, on either side, or Chinese punctuation.
        assert_eq!(marks("他说“好”。"), "^^");
        assert_eq!(marks("说：“Hello world”"), "^^", "a pair goes together: the closing one has only Latin around it");
        assert_eq!(marks("用“Quiet.md”打开"), "^^", "English inside, Chinese outside");
        assert_eq!(marks("“好”"), "^^", "the start and end of a paragraph");
        assert_eq!(marks("“Hello”你好"), "^^", "one side is enough");
        // Nested: each pair by its own neighbours.
        assert_eq!(marks("他说：“她说‘好’。”"), "^^^^");
        assert_eq!(marks("他说：“‘Hi’ there”"), "^..^", "the inner pair has only quotes and Latin around it");
        // Latin on both sides stays Latin.
        assert_eq!(marks("He said “hello” to ‘me’."), "....");
        assert_eq!(marks("“Hello”"), "..");
        assert_eq!(marks("中文 “Hello” 中文"), "..", "a space between is not next to");
        // An apostrophe has no pair: its own neighbours decide.
        assert_eq!(marks("it’s 中文"), ".");
        assert_eq!(marks("中’s"), "^");
        assert_eq!(marks("‘it’s’ 好"), "...", "the apostrophe closes the pair; the last one is alone");
        // Unpaired openings and closings.
        assert_eq!(marks("“好"), "^");
        assert_eq!(marks("Hi” 好”"), ".^", "unpaired closings go by their own neighbours");
        assert_eq!(marks("plain text"), "");
    }
}

#[cfg(test)]
mod tests {

    /// Editor text shapes CJK through CoreText's PingFang fallback, while CJK
    /// punctuation loads the PingFang SC family (`CJK_PUNCT_FONT`): both must
    /// keep drawing the right glyphs.
    ///
    /// CoreText's fallback copy of PingFang SC shares its PostScript name with
    /// the PingFang SC family but not its glyph table (vendor patch
    /// fallback-font-identity). Shapes the text in the system font before and
    /// after loading that family, and checks every glyph against its face.
    #[test]
    fn cjk_fallback_glyphs() {
        use gpui::{FontFallbacks, FontRun, PlatformTextSystem, px};
        let text = "周末规划一背景本季度目标";
        let fonts = gpui_platform_apple::AppleTextSystem::new();
        let mut ui = gpui::font(".SystemUIFont");
        ui.fallbacks = Some(FontFallbacks::from_fonts(vec!["PingFang SC".into()]));
        let font_id = fonts.font_id(&ui).unwrap();
        for pass in 0..2 {
            if pass == 1 {
                fonts.font_id(&gpui::font("PingFang SC")).unwrap();
            }
            let layout = fonts.layout_line(text, px(16.), &[FontRun { font_id, len: text.len() }]);
            for run in &layout.runs {
                for g in &run.glyphs {
                    let ch = text[g.index..].chars().next().unwrap_or_default();
                    assert_eq!(
                        fonts.glyph_for_char(run.font_id, ch),
                        Some(g.id),
                        "{ch:?} drawn from the wrong face (pass {pass})"
                    );
                }
            }
        }
    }

    /// The face CoreText falls back to for a CJK character is kept and given
    /// to later lines (vendor patch reuse-coretext-fonts). Those lines
    /// must come out exactly as CoreText's own fallback has them on a fresh
    /// text system: the same glyphs, places and outlines (bold staying bold
    /// after regular text kept its faces), across runs of alternating sizes.
    #[test]
    fn kept_cjk_fallbacks_shape_like_coretext() {
        use gpui::{FontRun, FontWeight, PlatformTextSystem, px};
        let text = "他说“好”。用 Quiet.md 打开（文件），再按「保存」：完成！";
        let split = text.char_indices().nth(9).unwrap().0;
        let shape = |fonts: &gpui_platform_apple::AppleTextSystem, weight, parts: usize| {
            let id = fonts.font_id(&gpui::Font { weight, ..gpui::font(".SystemUIFont") }).unwrap();
            let runs = if parts == 1 {
                vec![FontRun { font_id: id, len: text.len() }]
            } else {
                vec![FontRun { font_id: id, len: split }, FontRun { font_id: id, len: text.len() - split }]
            };
            let layout = fonts.layout_line(text, px(16.), &runs);
            layout
                .runs
                .iter()
                .flat_map(|r| {
                    r.glyphs.iter().map(move |g| (g.id, g.index, g.position, fonts.glyph_outline(r.font_id, g.id)))
                })
                .collect::<Vec<_>>()
        };
        let kept = gpui_platform_apple::AppleTextSystem::new();
        for weight in [FontWeight::NORMAL, FontWeight::BOLD] {
            for parts in [1, 2] {
                let fresh = shape(&gpui_platform_apple::AppleTextSystem::new(), weight, parts);
                for pass in 0..2 {
                    assert!(shape(&kept, weight, parts) == fresh, "{weight:?}, {parts} runs, pass {pass}");
                }
            }
        }
    }

    /// bold runs in a Latin family with `PingFang SC` in `fallbacks`
    /// must fall back to PingFang's Semibold face (not Regular) for Chinese
    /// characters, matching the weight of the primary face.
    #[test]
    fn bold_cjk_fallback_uses_bold_face() {
        use gpui::{FontFallbacks, FontRun, FontWeight, PlatformTextSystem, px};
        let fonts = gpui_platform_apple::AppleTextSystem::new();
        let text = "中文123abc";
        let fb = Some(FontFallbacks::from_fonts(vec!["PingFang SC".into(), "Apple Color Emoji".into()]));
        let shape = |family: &str, weight| {
            let id =
                fonts.font_id(&gpui::Font { weight, fallbacks: fb.clone(), ..gpui::font(family.to_string()) }).unwrap();
            let layout = fonts.layout_line(text, px(16.), &[FontRun { font_id: id, len: text.len() }]);
            let pick = |target: char| {
                layout
                    .runs
                    .iter()
                    .find_map(|r| {
                        r.glyphs
                            .iter()
                            .find(|g| text[g.index..].starts_with(target))
                            .map(|g| (r.font_id, fonts.glyph_outline(r.font_id, g.id)))
                    })
                    .unwrap()
            };
            (pick('中'), pick('a'))
        };
        for family in [".SystemUIFont", "Helvetica Neue", "Georgia", "Menlo"] {
            let (reg_han, reg_asc) = shape(family, FontWeight::NORMAL);
            for weight in [FontWeight::SEMIBOLD, FontWeight::BOLD] {
                let (han, asc) = shape(family, weight);
                assert_ne!(han.0, reg_han.0, "{family} {weight:?}: Chinese kept Regular face");
                assert_ne!(han.1, reg_han.1, "{family} {weight:?}: Chinese kept Regular outline");
                assert_ne!(asc.0, reg_asc.0, "{family} {weight:?}: ASCII kept Regular face");
                assert_ne!(asc.1, reg_asc.1, "{family} {weight:?}: ASCII kept Regular outline");
            }
        }
    }
}
