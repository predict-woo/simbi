//! Where laid-out text has its rows, its caret and its selection.

use crate::bidi;
use crate::model::{Align, BlockId};
use fdl_core::editor::core::Pos;
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// One visual (wrapped) row of a block.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    /// Byte range in the block text.
    pub(crate) range: Range<usize>,
    /// Index of the hard line (split on `\n`).
    pub(crate) hard: usize,
    /// Top of the row relative to the element origin.
    pub(crate) y: Pixels,
    /// Row height: the line height, or more when an equation sticks out.
    pub(crate) h: Pixels,
    /// Offset of the text line box (`line_height` tall) inside the row.
    pub(crate) base_dy: Pixels,
    /// x of the row start inside the unwrapped hard-line layout.
    pub(crate) x0: Pixels,
    /// x of the row end there.
    pub(crate) x1: Pixels,
    /// Horizontal offset from alignment.
    pub(crate) align_dx: Pixels,
}

pub(crate) struct TextLayout {
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) lines: Vec<(usize, WrappedLine)>,
    pub(crate) rows: Vec<Row>,
    pub(crate) line_height: Pixels,
    /// Laid out as code (monospace).
    pub(crate) mono: bool,
    /// Equations: byte offset and window bounds of the view (the clickable,
    /// highlighted box).
    pub(crate) eqs: Vec<(usize, Bounds<Pixels>)>,
    /// button: byte offset and window bounds of the button box.
    pub(crate) buttons: Vec<(usize, Bounds<Pixels>)>,
}

impl TextLayout {
    /// Wrapped rows per hard line.
    pub(crate) fn rows_per_line(&self) -> Vec<usize> {
        let mut v = vec![0; self.rows.last().map_or(0, |r| r.hard + 1)];
        for r in &self.rows {
            v[r.hard] += 1;
        }
        v
    }

    pub(super) fn row_for(&self, index: usize) -> usize {
        // Prefer the row that starts at `index` (caret after a wrap goes down).
        for (i, r) in self.rows.iter().enumerate() {
            let last_of_hard = self.rows.get(i + 1).is_none_or(|n| n.hard != r.hard);
            if index >= r.range.start && (index < r.range.end || (last_of_hard && index == r.range.end)) {
                return i;
            }
        }
        self.rows.len().saturating_sub(1)
    }

    /// Caret position (top-left of the caret) relative to window.
    pub(crate) fn position_for(&self, index: usize) -> Point<Pixels> {
        self.position_in_row(self.row_for(index), index)
    }

    /// Caret position at a wrap boundary, drawn at the end of the row above
    /// instead of the start of the row below.
    pub(crate) fn position_at_row_end(&self, index: usize) -> Point<Pixels> {
        self.position_in_row(self.row_ending_at(index).unwrap_or_else(|| self.row_for(index)), index)
    }

    fn position_in_row(&self, ri: usize, index: usize) -> Point<Pixels> {
        let Some(r) = self.rows.get(ri) else { return self.bounds.origin };
        let x = self.x_in_row(r, index) - r.x0 + r.align_dx;
        point(self.bounds.left() + x, self.bounds.top() + r.y + r.base_dy)
    }

    /// x of the caret before block offset `index` in the hard-line layout of
    /// row `r`. Right-to-left glyphs come in visual order (see `bidi`).
    fn x_in_row(&self, r: &Row, index: usize) -> Pixels {
        let (start, line) = &self.lines[r.hard];
        let i = index.saturating_sub(*start);
        let l = &line.unwrapped_layout;
        if bidi::has_rtl(&line.text)
            && let Some(x) = bidi::x_for_index(l, &line.text, r.x0..r.x1, i)
        {
            return x;
        }
        l.x_for_index(i)
    }

    /// Visual left edge of the inline-object placeholder (`U+FFFC`) at `index`
    /// in row `r`: `x_in_row` returns the right edge when the slot is RTL.
    pub(super) fn inline_x_in_row(&self, r: &Row, index: usize) -> Pixels {
        let (start, line) = &self.lines[r.hard];
        let i = index.saturating_sub(*start);
        let l = &line.unwrapped_layout;
        if bidi::has_rtl(&line.text)
            && let Some((xa, _)) = bidi::ranges_for(l, &line.text, r.x0..r.x1, i..i + 3).into_iter().next()
        {
            return xa;
        }
        self.x_in_row(r, index)
    }

    /// Row `ri` is followed by another row of the same hard line.
    pub(crate) fn row_wraps(&self, ri: usize) -> bool {
        matches!((self.rows.get(ri), self.rows.get(ri + 1)), (Some(r), Some(n)) if r.hard == n.hard)
    }

    /// The row that ends at `index`: a wrap boundary is the end of one row and
    /// the start of the next, so the caret decides which row it is drawn in.
    fn row_ending_at(&self, index: usize) -> Option<usize> {
        (0..self.rows.len()).find(|&ri| self.row_wraps(ri) && self.rows[ri].range.end == index)
    }

    /// Row the caret is drawn in; `at_row_end` when it was placed at the end
    /// of a wrapped row.
    pub(crate) fn row_index_for_caret(&self, index: usize, at_row_end: bool) -> usize {
        match at_row_end.then(|| self.row_ending_at(index)).flatten() {
            Some(ri) => ri,
            None => self.row_for(index),
        }
    }

    /// `index` starts a wrapped row, so the caret may move to the end of the
    /// row above instead.
    pub(crate) fn starts_row(&self, index: usize) -> bool {
        (1..self.rows.len())
            .any(|ri| self.rows[ri].range.start == index && self.rows[ri - 1].hard == self.rows[ri].hard)
    }

    /// The equation whose view contains a window-space point.
    pub(crate) fn equation_at(&self, p: Point<Pixels>) -> Option<usize> {
        self.eqs.iter().find(|(_, b)| b.contains(&p)).map(|(ix, _)| *ix)
    }

    pub(crate) fn equation_bounds(&self, ix: usize) -> Option<Bounds<Pixels>> {
        self.eqs.iter().find(|(i, _)| *i == ix).map(|(_, b)| *b)
    }

    /// Closest text index for a window-space point.
    pub(crate) fn index_for(&self, p: Point<Pixels>) -> usize {
        self.caret_for(p).0
    }

    /// Closest text index for a window-space point, and whether it is the end
    /// of the row (the caret is drawn there, not at the next row's start).
    pub(crate) fn caret_for(&self, p: Point<Pixels>) -> (usize, bool) {
        if self.rows.is_empty() {
            return (0, false);
        }
        let local_y = p.y - self.bounds.top();
        let ri = if local_y < px(0.) {
            0
        } else {
            self.rows.iter().position(|r| local_y < r.y + r.h).unwrap_or(self.rows.len() - 1)
        };
        self.caret_in_row(ri, p.x)
    }

    pub(crate) fn index_in_row(&self, ri: usize, window_x: Pixels) -> usize {
        self.caret_in_row(ri, window_x).0
    }

    /// Closest text index in row `ri`, and whether it sits at the row's end.
    /// Both a CJK character and a space wrap at a glyph boundary, so the end
    /// of a row is a real caret stop of its own.
    pub(crate) fn caret_in_row(&self, ri: usize, window_x: Pixels) -> (usize, bool) {
        let r = &self.rows[ri];
        let (start, line) = &self.lines[r.hard];
        let x = window_x - self.bounds.left() - r.align_dx + r.x0;
        let l = &line.unwrapped_layout;
        let rtl = if bidi::has_rtl(&line.text) { bidi::index_for_x(l, &line.text, r.x0..r.x1, x) } else { None };
        let ix =
            (start + rtl.unwrap_or_else(|| l.closest_index_for_x(x.max(px(0.))))).clamp(r.range.start, r.range.end);
        (ix, self.row_wraps(ri) && ix == r.range.end)
    }

    /// Rectangles covering `range` (window coords), one per row.
    pub(crate) fn rects_for(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = vec![];
        for (ri, r) in self.rows.iter().enumerate() {
            let a = range.start.max(r.range.start);
            let b = range.end.min(r.range.end);
            let last_of_hard = self.rows.get(ri + 1).is_none_or(|n| n.hard != r.hard);
            // An empty row fully inside the range still shows a sliver.
            if a > b || (a == b && !(range.start <= r.range.start && range.end > r.range.end)) {
                continue;
            }
            let (start, line) = &self.lines[r.hard];
            let top = self.bounds.top() + r.y + r.base_dy;
            let rect = |xa: Pixels, xb: Pixels| {
                let (xa, xb) = (xa - r.x0 + r.align_dx, xb - r.x0 + r.align_dx);
                Bounds::from_corners(
                    point(self.bounds.left() + xa, top),
                    point(self.bounds.left() + xb, top + self.line_height),
                )
            };
            // Right-to-left text: the range may cover several pieces of the
            // row, and the line ends on its left.
            if bidi::has_rtl(&line.text) {
                let l = &line.unwrapped_layout;
                let mut parts = bidi::ranges_for(l, &line.text, r.x0..r.x1, a - start..b - start);
                if parts.is_empty() {
                    let x = self.x_in_row(r, a);
                    parts.push((x, x));
                }
                if range.end > r.range.end && last_of_hard {
                    if bidi::rtl_line(&line.text) {
                        let first = parts.iter_mut().min_by(|p, q| f32::from(p.0).total_cmp(&f32::from(q.0))).unwrap();
                        first.0 -= px(5.);
                    } else {
                        let last = parts.iter_mut().max_by(|p, q| f32::from(p.1).total_cmp(&f32::from(q.1))).unwrap();
                        last.1 += px(5.);
                    }
                }
                out.extend(parts.into_iter().map(|(xa, xb)| rect(xa, xb)));
                continue;
            }
            let xa = line.unwrapped_layout.x_for_index(a - start);
            let mut xb = line.unwrapped_layout.x_for_index(b - start);
            if range.end > r.range.end && last_of_hard {
                xb += px(5.);
            }
            out.push(rect(xa, xb));
        }
        out
    }
}

/// Each wrapped row's first byte and left x in the hard line's layout. The
/// leftmost glyph of a right-to-left row is its last character, so there the
/// row starts at the smallest byte offset drawn in it.
pub(super) fn row_starts(line: &WrappedLine) -> Vec<(usize, Pixels)> {
    let layout = &line.unwrapped_layout;
    let mut out = vec![(0, px(0.))];
    for b in line.wrap_boundaries() {
        let g = &layout.runs[b.run_ix].glyphs[b.glyph_ix];
        out.push((g.index, g.position.x));
    }
    if out.len() > 1 && bidi::has_rtl(&line.text) {
        let mut wraps = line.wrap_boundaries().iter().peekable();
        let mut row = 0;
        for (run_ix, run) in layout.runs.iter().enumerate() {
            for (glyph_ix, g) in run.glyphs.iter().enumerate() {
                if wraps.peek().is_some_and(|b| b.run_ix == run_ix && b.glyph_ix == glyph_ix) {
                    wraps.next();
                    row += 1;
                }
                if row > 0 {
                    out[row].0 = out[row].0.min(g.index);
                }
            }
        }
    }
    out
}

/// A single-line field's horizontal scroll: the caret stays 8pt inside the
/// visible box, so a long URL opens on its tail and moving the caret reveals
/// the part of the text around it. `prev` keeps the view steady while typing.
pub(crate) fn hscroll(text_w: Pixels, caret_x: Pixels, view_w: Pixels, prev: Pixels) -> Pixels {
    let pad = px(8.);
    let max = (text_w + pad - view_w).max(px(0.));
    let mut s = prev.min(max);
    if caret_x - s > view_w - pad {
        s = caret_x - (view_w - pad);
    } else if caret_x - s < pad {
        s = caret_x - pad;
    }
    s.max(px(0.)).min(max)
}

pub(crate) type LayoutCache = Rc<RefCell<HashMap<BlockId, TextLayout>>>;

/// Pos helper for callers that hit-test across blocks.
pub(crate) fn hit_test(cache: &LayoutCache, p: Point<Pixels>, candidates: &[BlockId]) -> Option<(Pos, bool)> {
    let cache = cache.borrow();
    let mut best: Option<(f32, f32, BlockId)> = None;
    for id in candidates {
        let Some(l) = cache.get(id) else { continue };
        let b = l.bounds;
        let dy = if p.y < b.top() {
            f32::from(b.top() - p.y)
        } else if p.y > b.bottom() {
            f32::from(p.y - b.bottom())
        } else {
            0.
        };
        let dx = if p.x < b.left() {
            f32::from(b.left() - p.x)
        } else if p.x > b.right() {
            f32::from(p.x - b.right())
        } else {
            0.
        };
        let better = match best {
            None => true,
            Some((by, bx, _)) => dy < by || (dy == by && dx < bx),
        };
        if better {
            best = Some((dy, dx, *id));
        }
    }
    let (_, _, id) = best?;
    let l = cache.get(&id)?;
    let (offset, at_row_end) = l.caret_for(p);
    Some((Pos::new(id, offset), at_row_end))
}

/// Alignment for one hard line: RTL lines auto-align right unless in a code block (`mono`).
pub(super) fn effective_align(align: Align, mono: bool, text: &str) -> Align {
    if !mono && matches!(align, Align::Left | Align::Justify) && bidi::rtl_line(text) { Align::Right } else { align }
}

// Snap the width separately: at 125% independently rounded edges alternate between 2 and 3 pixels.
pub(super) fn caret_bounds(x: Pixels, top: Pixels, height: Pixels, scale: f32) -> Bounds<Pixels> {
    let snap = |p: Pixels| px((f32::from(p) * scale).round() / scale);
    Bounds::new(point(snap(x), snap(top)), size(snap(px(2.)), snap(height)))
}

#[cfg(test)]
mod tests {

    #[test]
    fn field_scroll() {
        use crate::rich_text::layout::hscroll;
        use gpui::px;
        let w = px(100.);
        // Short text never scrolls; a caret at the end shows the tail.
        assert_eq!(hscroll(px(60.), px(60.), w, px(0.)), px(0.));
        assert_eq!(hscroll(px(300.), px(300.), w, px(0.)), px(208.));
        // Moving the caret back reveals the text around it.
        assert_eq!(hscroll(px(300.), px(0.), w, px(208.)), px(0.));
        assert_eq!(hscroll(px(300.), px(150.), w, px(0.)), px(58.));
        // Shorter text clamps the old offset.
        assert_eq!(hscroll(px(120.), px(120.), w, px(208.)), px(28.));
    }

    #[test]
    fn code_blocks_stay_left_aligned_for_rtl_lines() {
        use crate::model::Align;
        assert_eq!(crate::rich_text::layout::effective_align(Align::Left, false, "مرحبا"), Align::Right);
        assert_eq!(crate::rich_text::layout::effective_align(Align::Justify, false, "مرحبا"), Align::Right);
        assert_eq!(crate::rich_text::layout::effective_align(Align::Left, true, "// تعليق"), Align::Left);
        assert_eq!(crate::rich_text::layout::effective_align(Align::Left, true, "مرحبا"), Align::Left);
        assert_eq!(crate::rich_text::layout::effective_align(Align::Center, false, "مرحبا"), Align::Center);
    }
}

#[cfg(test)]
mod caret_tests {
    use super::caret_bounds;
    use gpui::{Pixels, px};

    #[test]
    fn caret_keeps_its_device_width_across_rows() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for i in 0..100 {
                let x = i as f32 / 10.;
                let r = caret_bounds(px(x), px(x + 24.3), px(18.88), scale);
                let device = |p: Pixels| (f32::from(p) * scale).round();
                assert_eq!(device(r.right()) - device(r.left()), (2. * scale).round());
                assert_eq!(device(r.bottom()) - device(r.top()), (18.88 * scale).round());
            }
        }
    }
}
