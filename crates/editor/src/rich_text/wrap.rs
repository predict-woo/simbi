//! Breaking text into rows: Chinese and Korean, right-to-left lines, and code with room around it.

use crate::bidi;
use crate::rich_text::equation::EqGeom;
use gpui::*;
use std::ops::Range;

/// Widen inline-object placeholders and add letter-spacing in visual order
/// for lines containing RTL scripts (where glyph byte indices are not monotonic).
fn widen_rtl_runs(src: &LineLayout, ls: Pixels, eqs: &[(usize, f32)]) -> (Vec<ShapedRun>, Pixels) {
    let all: Vec<(usize, Pixels)> =
        src.runs.iter().flat_map(|r| r.glyphs.iter()).map(|g| (g.index, g.position.x)).collect();
    let mut shifts = vec![px(0.); all.len()];
    let mut acc = px(0.);
    let mut cluster_x0: Option<Pixels> = None;
    for k in 0..all.len() {
        let (ix, x) = all[k];
        if cluster_x0.is_none() {
            cluster_x0 = Some(x);
        }
        shifts[k] = acc;
        if all.get(k + 1).is_none_or(|n| n.0 != ix) {
            let next_x = all.get(k + 1).map_or(src.width, |n| n.1);
            let orig_w = (next_x - cluster_x0.unwrap_or(x)).max(px(0.));
            acc += ls;
            if let Some(&(_, adv)) = eqs.iter().find(|&&(eix, _)| eix == ix) {
                acc += px(adv) - orig_w;
            }
            cluster_x0 = None;
        }
    }
    let mut k = 0;
    let runs = src
        .runs
        .iter()
        .map(|r| ShapedRun {
            font_id: r.font_id,
            glyphs: r
                .glyphs
                .iter()
                .map(|g| {
                    let mut g = g.clone();
                    g.position.x += shifts[k];
                    k += 1;
                    g
                })
                .collect(),
        })
        .collect();
    (runs, src.width + acc)
}

/// `adjust_line` for a line with right-to-left text, whose glyphs stand in visual order: the rows
/// are chosen with each glyph's advance taken in reading order, then each is shaped on its own
/// (`shape`, by its bytes in the line) and laid after the last, as GPUI does for a line it wraps
/// itself (vendor patch 0020). Such a line isn't justified.
pub(super) fn wrap_rtl(
    line: &mut WrappedLine,
    ls: Pixels,
    eqs: &[&EqGeom],
    start: usize,
    wrap_width: Option<Pixels>,
    shape: impl Fn(Range<usize>) -> std::sync::Arc<LineLayout>,
) {
    let text = line.text.clone();
    let src = line.unwrapped_layout.clone();
    let widen = |l: &LineLayout, at: usize| {
        let advs: Vec<(usize, f32)> =
            eqs.iter().filter(|e| e.ix >= start + at).map(|e| (e.ix - start - at, e.adv)).collect();
        widen_rtl_runs(l, ls, &advs)
    };
    let (runs, width) = widen(&src, 0);
    let mut layout =
        LineLayout { font_size: src.font_size, width, ascent: src.ascent, descent: src.descent, runs, len: src.len };
    let marks: Vec<(usize, bool)> = eqs.iter().map(|e| (e.ix - start, e.display)).collect();
    let breaks = wrap_width.map(|w| rtl_breaks(&text, &layout, w, &marks)).unwrap_or_default();
    let mut wraps = vec![];
    if !breaks.is_empty() {
        (layout.runs, layout.width) = (vec![], px(0.));
        let mut from = 0;
        for to in breaks.into_iter().chain([text.len()]) {
            // Spaces at the end of a row that reads right to left would stand at its left, off its edge.
            let row = &text[from..to];
            let len = if bidi::rtl_line(row) { row.trim_end().len() } else { row.len() };
            let (runs, width) = widen(&shape(from..from + len), from);
            if from > 0
                && let Some(k) = runs.iter().position(|r| !r.glyphs.is_empty())
            {
                wraps.push(WrapBoundary { run_ix: layout.runs.len() + k, glyph_ix: 0 });
            }
            for mut run in runs {
                run.glyphs.translate(from, layout.width);
                layout.runs.push(run);
            }
            layout.width += width;
            from = to;
        }
    }
    let wrapped: &mut std::sync::Arc<WrappedLineLayout> = line;
    *wrapped = std::sync::Arc::new(WrappedLineLayout {
        unwrapped_layout: std::sync::Arc::new(layout),
        wrap_boundaries: wraps.into(),
        wrap_width,
    });
}

/// Where the rows after the first start, by byte, in a line whose glyphs stand in visual order.
fn rtl_breaks(text: &str, layout: &LineLayout, width: Pixels, eqs: &[(usize, bool)]) -> Vec<usize> {
    let glyphs: Vec<&ShapedGlyph> = layout.runs.iter().flat_map(|r| r.glyphs.iter()).collect();
    let mut order: Vec<(&ShapedGlyph, Pixels)> = glyphs
        .iter()
        .enumerate()
        .map(|(k, g)| (*g, glyphs.get(k + 1).map_or(layout.width, |n| n.position.x) - g.position.x))
        .collect();
    order.sort_by_key(|(g, _)| g.index);
    let mut x = px(0.);
    let glyphs = order
        .into_iter()
        .map(|(g, advance)| {
            let g = ShapedGlyph { position: point(x, g.position.y), ..g.clone() };
            x += advance;
            g
        })
        .collect();
    let Some(font_id) = layout.runs.first().map(|r| r.font_id) else { return vec![] };
    let read = LineLayout {
        font_size: layout.font_size,
        width: x,
        ascent: layout.ascent,
        descent: layout.descent,
        runs: vec![ShapedRun { font_id, glyphs }],
        len: layout.len,
    };
    let mut breaks: Vec<usize> = wrap_spaced(text, &read, width, eqs)
        .iter()
        .map(|b| read.runs[0].glyphs[b.glyph_ix].index)
        .filter(|&i| i > 0)
        .collect();
    breaks.dedup();
    breaks
}

pub(super) fn adjust_line(
    line: &mut WrappedLine,
    ls: Pixels,
    eqs: &[&EqGeom],
    start: usize,
    wrap_width: Option<Pixels>,
    edges: &[(usize, Pixels)],
) {
    let text = line.text.clone();
    let src = line.unwrapped_layout.clone();
    let x_at = |ix: usize| {
        src.runs.iter().flat_map(|r| r.glyphs.iter()).find(|g| g.index >= ix).map_or(src.width, |g| g.position.x)
    };
    // Extra width added after each byte offset.
    let mut shift = vec![px(0.); text.len() + 1];
    let mut acc = px(0.);
    for (i, ch) in text.char_indices() {
        acc += edges.iter().filter(|e| e.0 == i).map(|e| e.1).sum::<Pixels>();
        shift[i] = acc;
        acc += ls;
        if let Some(e) = eqs.iter().find(|e| e.ix - start == i) {
            acc += px(e.adv) - (x_at(i + ch.len_utf8()) - x_at(i));
        }
    }
    acc += edges.iter().filter(|e| e.0 == text.len()).map(|e| e.1).sum::<Pixels>();
    shift[text.len()] = acc;
    let runs = src
        .runs
        .iter()
        .map(|r| ShapedRun {
            font_id: r.font_id,
            glyphs: r
                .glyphs
                .iter()
                .map(|g| {
                    let mut g = g.clone();
                    g.position.x += shift[g.index.min(text.len())];
                    g
                })
                .collect(),
        })
        .collect();
    let layout = LineLayout {
        font_size: src.font_size,
        width: src.width + acc,
        ascent: src.ascent,
        descent: src.descent,
        runs,
        len: src.len,
    };
    let marks: Vec<(usize, bool)> = eqs.iter().map(|e| (e.ix - start, e.display)).collect();
    let wraps = wrap_width.map(|w| wrap_spaced(&text, &layout, w, &marks)).unwrap_or_default();
    let wrapped: &mut std::sync::Arc<WrappedLineLayout> = line;
    *wrapped = std::sync::Arc::new(WrappedLineLayout {
        unwrapped_layout: std::sync::Arc::new(layout),
        wrap_boundaries: wraps.into(),
        wrap_width,
    });
}

pub(super) fn is_cjk(ch: char) -> bool {
    (('\u{2E80}'..='\u{9FFF}').contains(&ch) || ('\u{F900}'..='\u{FFEF}').contains(&ch)) && !is_hangul(ch)
}

/// Korean puts spaces between words, so Hangul wraps by word (어절) like Latin.
fn is_hangul(ch: char) -> bool {
    matches!(ch, '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{A960}'..='\u{A97F}' | '\u{AC00}'..='\u{D7FF}' | '\u{FFA0}'..='\u{FFDC}')
}

/// A line may break before `ch`: after a space, or next to CJK ideographs
/// and kana, keeping closing punctuation with what precedes it.
pub(super) fn can_break(prev: char, ch: char) -> bool {
    if ch.is_whitespace() {
        false
    } else if prev.is_whitespace() {
        true
    } else {
        (is_cjk(ch) || is_cjk(prev)) && !no_break_before(ch) && !no_break_after(prev)
    }
}

fn no_break_before(ch: char) -> bool {
    "，。、；：！？）」』】》〉’”…·,.;:!?)]}%".contains(ch)
}

fn no_break_after(ch: char) -> bool {
    "（「『【《〈‘“([{".contains(ch)
}

/// Greedy line breaking close to the browser's: after spaces and around CJK
/// characters, keeping closing punctuation with what precedes it. Equations
/// (`eqs`: offset, display) can break on both sides; display ones always do.
pub(crate) fn wrap_spaced(text: &str, layout: &LineLayout, width: Pixels, eqs: &[(usize, bool)]) -> Vec<WrapBoundary> {
    let glyphs: Vec<(usize, usize, usize, Pixels)> = layout
        .runs
        .iter()
        .enumerate()
        .flat_map(|(ri, r)| r.glyphs.iter().enumerate().map(move |(gi, g)| (ri, gi, g.index, g.position.x)))
        .collect();
    let mut out = vec![];
    let mut row_start = 0;
    let mut last_break: Option<usize> = None;
    for k in 0..glyphs.len() {
        let ix = glyphs[k].2;
        let ch = text[ix..].chars().next().unwrap_or(' ');
        if k > row_start && glyphs[k - 1].2 != ix {
            let prev = text[..ix].chars().next_back().unwrap_or(' ');
            let prev_ix = glyphs[k - 1].2;
            let eq_here = eqs.iter().find(|e| e.0 == ix);
            let eq_prev = eqs.iter().find(|e| e.0 == prev_ix);
            if eq_here.is_some_and(|e| e.1) || eq_prev.is_some_and(|e| e.1) {
                out.push(WrapBoundary { run_ix: glyphs[k].0, glyph_ix: glyphs[k].1 });
                row_start = k;
                last_break = None;
                continue;
            }
            let breakable = if eq_here.is_some() || eq_prev.is_some() {
                !ch.is_whitespace() && !no_break_before(ch)
            } else {
                can_break(prev, ch)
            };
            if breakable {
                last_break = Some(k);
            }
        }
        let end = glyphs.get(k + 1).map(|g| g.3).unwrap_or(layout.width);
        if k > row_start && !ch.is_whitespace() && end - glyphs[row_start].3 > width {
            let b = last_break.filter(|&b| b > row_start).unwrap_or(k);
            out.push(WrapBoundary { run_ix: glyphs[b].0, glyph_ix: glyphs[b].1 });
            row_start = b;
            last_break = None;
        }
    }
    out
}

#[cfg(test)]
mod tests {

    #[test]
    fn rtl_inline_object_widens_and_places_at_slot_left() {
        use gpui::{FontId, GlyphId, LineLayout, ShapedGlyph, ShapedRun, point, px};
        // "اب \u{fffc} جد": bytes ا(0..2) ب(2..4) ' '(4..5) \u{fffc}(5..8) ' '(8..9) ج(9..11) د(11..13)
        let text = "اب \u{fffc} جد";
        let glyphs: Vec<ShapedGlyph> = [(11, 0.), (9, 10.), (8, 20.), (5, 25.), (4, 35.), (2, 40.), (0, 50.)]
            .iter()
            .map(|&(index, x)| ShapedGlyph { id: GlyphId(0), position: point(px(x), px(0.)), index, is_emoji: false })
            .collect();
        let src = LineLayout {
            font_size: px(16.),
            width: px(60.),
            ascent: px(12.),
            descent: px(4.),
            runs: vec![ShapedRun { font_id: FontId(0), glyphs: gpui::ShapedGlyphs::from_vec(glyphs) }],
            len: text.len(),
        };
        let (runs, width) = crate::rich_text::wrap::widen_rtl_runs(&src, px(0.), &[(5, 50.)]);
        assert_eq!(width, px(100.));
        let widened = LineLayout { runs, width, ..src };
        // The placeholder slot now occupies 25..75 (width 50), and glyphs to its right shifted by +40.
        let xs: Vec<f32> = widened.runs[0].glyphs.iter().map(|g| f32::from(g.position.x)).collect();
        assert_eq!(xs, [0., 10., 20., 25., 75., 80., 90.]);
        // ranges_for gives the slot's visual left edge (25), while x_for_index gives its right edge (75).
        assert_eq!(crate::bidi::ranges_for(&widened, text, px(0.)..px(100.), 5..8), [(px(25.), px(75.))]);
        assert_eq!(crate::bidi::x_for_index(&widened, text, px(0.)..px(100.), 5), Some(px(75.)));
    }
}
