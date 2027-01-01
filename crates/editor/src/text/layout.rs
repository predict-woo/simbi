//! Shaped rows of text, and the questions a caret and a pointer ask of them.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

use fdl_core::model::BlockId;
use gpui_kit::*;

use super::{
    objects::PlacedObject,
    runs::{Chip, StyledText, TextStyle},
    wrap,
};

/// The layouts drawn in the last frame, by block.
pub(crate) type LayoutCache = Rc<RefCell<HashMap<BlockId, Rc<TextLayout>>>>;

/// How far a chip reaches past its text, and the room it takes on each side.
const CHIP_PADDING: Pixels = px(3.);
const CHIP_ROOM: Pixels = px(4.);
/// How far a selection shows past the end of a line it continues beyond.
const LINE_BREAK_WIDTH: Pixels = px(5.);

/// A place the caret can be. Where a line wraps, one offset is two places: the
/// end of a row and the start of the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CaretStop {
    pub offset: usize,
    pub at_row_end: bool,
}

struct Row {
    range: Range<usize>,
    line: ShapedLine,
    /// Where the row starts and ends, and in it the box of its line. The two are
    /// the same unless something in the row is taller than the line.
    top: Pixels,
    line_top: Pixels,
    bottom: Pixels,
    /// Distance from the left edge, for centered and right-aligned text.
    indent: Pixels,
    /// The next row continues the same line.
    wraps: bool,
}

pub(crate) struct TextLayout {
    rows: Vec<Row>,
    chips: Vec<Chip>,
    objects: Vec<PlacedObject>,
    line_height: Pixels,
    /// From the top of a line's box down to its baseline.
    baseline: Pixels,
    bounds: Bounds<Pixels>,
}

impl TextLayout {
    pub fn shape(styled: &StyledText, style: &TextStyle, width: Option<Pixels>, window: &Window) -> Self {
        let text_system = window.text_system();
        let font = text_system.resolve_font(&style.font);
        let ascent = text_system.ascent(font, style.size);
        let descent = text_system.descent(font, style.size).abs();
        let baseline = (style.line_height - ascent - descent) / 2. + ascent;
        let objects: Vec<_> = styled.objects.iter().map(|object| PlacedObject::new(object, style, window)).collect();

        let mut rows = Vec::new();
        let mut runs_left = RunsLeft { runs: &styled.runs, used: 0 };
        let mut start = 0;
        for text in styled.text.split('\n') {
            let range = start..start + text.len();
            let runs = runs_left.take(text.len());
            runs_left.take('\n'.len_utf8());
            let mut line = text_system.shape_line(SharedString::new(text), style.size, &runs, None);
            // Every line sits on the same baseline, whatever fonts are in it.
            let layout = LineLayout { ascent, descent, ..make_room(&line, &gaps(styled, &objects, &range, &line)) };
            *line = Arc::new(layout);
            push_rows(&mut rows, line, start, width);
            start = range.end + 1;
        }
        stack(&mut rows, &objects, baseline, style.line_height);
        Self {
            rows,
            chips: styled.chips.clone(),
            objects,
            line_height: style.line_height,
            baseline,
            bounds: Bounds::default(),
        }
    }

    pub fn size(&self) -> Size<Pixels> {
        let width = self.rows.iter().map(|row| row.line.width()).fold(px(0.), Pixels::max);
        size(width.ceil(), self.rows.last().map_or(px(0.), |row| row.bottom))
    }

    /// Puts the text on screen in `bounds`.
    pub fn place(&mut self, bounds: Bounds<Pixels>, align: TextAlign) {
        self.bounds = bounds;
        for row in &mut self.rows {
            let free = (bounds.size.width - row.line.width()).max(px(0.));
            row.indent = match align {
                TextAlign::Left => px(0.),
                TextAlign::Center => free / 2.,
                TextAlign::Right => free,
            };
        }
    }

    /// Where the text was last drawn.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The row the caret is drawn in.
    pub fn row_of(&self, stop: CaretStop) -> usize {
        let found = if stop.at_row_end {
            self.rows.iter().position(|row| row.wraps && row.range.end == stop.offset)
        } else {
            None
        };
        found
            .or_else(|| {
                self.rows
                    .iter()
                    .position(|row| stop.offset < row.range.end || (!row.wraps && stop.offset == row.range.end))
            })
            .unwrap_or(self.rows.len().saturating_sub(1))
    }

    /// The first and last place for the caret in a row.
    pub fn row_edges(&self, row: usize) -> (CaretStop, CaretStop) {
        let row = &self.rows[row];
        let start = CaretStop { offset: row.range.start, at_row_end: false };
        (start, CaretStop { offset: row.range.end, at_row_end: row.wraps })
    }

    /// Whether `offset` starts a row that continues the line above it.
    pub fn continues_row(&self, offset: usize) -> bool {
        self.rows.iter().any(|row| row.wraps && row.range.end == offset)
    }

    /// The caret's box, a point wide.
    pub fn caret_bounds(&self, stop: CaretStop) -> Bounds<Pixels> {
        let row = &self.rows[self.row_of(stop)];
        let x = row.indent + row.line.x_for_index(stop.offset.saturating_sub(row.range.start));
        Bounds::new(self.bounds.origin + point(x, row.line_top), size(px(1.), self.line_height))
    }

    /// The place in `row` nearest to a window x.
    pub fn stop_in_row(&self, row: usize, x: Pixels) -> CaretStop {
        let row = &self.rows[row];
        let x = (x - self.bounds.origin.x - row.indent).max(px(0.));
        let offset = (row.range.start + row.line.closest_index_for_x(x)).min(row.range.end);
        CaretStop { offset, at_row_end: row.wraps && offset == row.range.end }
    }

    /// The place nearest to a point in the window.
    pub fn stop_at(&self, position: Point<Pixels>) -> CaretStop {
        let y = position.y - self.bounds.origin.y;
        let row = self.rows.iter().position(|row| y < row.bottom).unwrap_or(self.rows.len() - 1);
        self.stop_in_row(row, position.x)
    }

    /// The character under a point, or `None` beside and between them.
    pub fn character_at(&self, position: Point<Pixels>) -> Option<usize> {
        let y = position.y - self.bounds.origin.y;
        let row = self.rows.iter().find(|row| (row.top..row.bottom).contains(&y))?;
        let x = position.x - self.bounds.origin.x - row.indent;
        (x >= px(0.)).then(|| row.line.index_for_x(x)).flatten().map(|at| row.range.start + at)
    }

    /// Boxes over the characters in `range`, one per row.
    pub fn boxes(&self, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
        self.rows
            .iter()
            .filter(|row| range.start <= row.range.end && range.end >= row.range.start)
            .filter_map(|row| {
                let start = range.start.max(row.range.start) - row.range.start;
                let end = range.end.min(row.range.end) - row.range.start;
                let past_break = !row.wraps && range.end > row.range.end;
                let left = row.line.x_for_index(start);
                let right = row.line.x_for_index(end) + if past_break { LINE_BREAK_WIDTH } else { px(0.) };
                let origin = self.bounds.origin + point(row.indent + left, row.top);
                (right > left).then(|| Bounds::new(origin, size(right - left, row.bottom - row.top)))
            })
            .collect()
    }

    pub fn paint_chips(&self, window: &mut Window) {
        for chip in &self.chips {
            for mut bounds in self.boxes(&chip.range) {
                // The box ends where the next character starts, past the room kept for the chip.
                bounds.origin.x -= CHIP_PADDING;
                bounds.size.width += CHIP_PADDING * 2. - CHIP_ROOM;
                let inset = (self.line_height * 0.1).round();
                bounds.origin.y += inset;
                bounds.size.height -= inset * 2.;
                window.paint_quad(fill(bounds, chip.color).corner_radii(px(4.)));
            }
        }
    }

    pub fn paint_text(&self, window: &mut Window, cx: &mut App) {
        let shown = window.content_mask().bounds;
        let first = self.rows.partition_point(|row| self.bounds.top() + row.bottom < shown.top());
        for row in self.rows[first..].iter().take_while(|row| self.bounds.top() + row.top < shown.bottom()) {
            let origin = self.bounds.origin + point(row.indent, row.line_top);
            if let Err(error) = row.line.paint(origin, self.line_height, TextAlign::Left, None, window, cx) {
                tracing::warn!(%error, "could not paint a line of text");
            }
        }
        for object in &self.objects {
            let at = self.caret_bounds(CaretStop { offset: object.at, at_row_end: false }).origin;
            object.paint(at, self.baseline, self.line_height, window, cx);
        }
    }
}

/// The runs of a text that is taken apart from the front. Code has many lines and many runs,
/// so looking through all of them for every line would take far too long.
struct RunsLeft<'a> {
    runs: &'a [TextRun],
    /// How much of the first one is gone.
    used: usize,
}

impl RunsLeft<'_> {
    /// The runs of the next `len` bytes.
    fn take(&mut self, mut len: usize) -> Vec<TextRun> {
        let mut out = Vec::new();
        while len > 0
            && let Some((run, rest)) = self.runs.split_first()
        {
            let taken = len.min(run.len - self.used);
            out.push(TextRun { len: taken, ..run.clone() });
            len -= taken;
            self.used += taken;
            if self.used == run.len {
                (self.runs, self.used) = (rest, 0);
            }
        }
        out
    }
}

/// Extra space before characters of one line: `(offset in the line, width)`,
/// in order.
fn gaps(
    styled: &StyledText,
    objects: &[PlacedObject],
    range: &Range<usize>,
    line: &LineLayout,
) -> Vec<(usize, Pixels)> {
    let within = |at: usize| (range.start..=range.end).contains(&at).then(|| at - range.start);
    let mut gaps: Vec<_> = styled
        .chips
        .iter()
        .flat_map(|chip| [chip.range.start, chip.range.end])
        .filter_map(|at| Some((within(at)?, CHIP_ROOM)))
        .collect();
    for object in objects {
        let Some(at) = within(object.at).filter(|_| object.at < range.end) else { continue };
        let end = at + '\u{fffc}'.len_utf8();
        gaps.push((end, object.width - (line.x_for_index(end) - line.x_for_index(at))));
    }
    gaps.sort_by_key(|(at, _)| *at);
    gaps
}

/// `line` with its characters moved apart by `gaps`.
fn make_room(line: &LineLayout, gaps: &[(usize, Pixels)]) -> LineLayout {
    let shift = |index: usize| gaps.iter().take_while(|(at, _)| *at <= index).map(|(_, width)| *width).sum::<Pixels>();
    let runs = line
        .runs
        .iter()
        .map(|run| ShapedRun {
            font_id: run.font_id,
            glyphs: run
                .glyphs
                .iter()
                .map(|glyph| {
                    let mut glyph = glyph.clone();
                    glyph.position.x += shift(glyph.index);
                    glyph
                })
                .collect(),
        })
        .collect();
    LineLayout {
        font_size: line.font_size,
        width: line.width + shift(line.len),
        ascent: line.ascent,
        descent: line.descent,
        runs,
        len: line.len,
    }
}

/// Breaks `line`, which starts at `start` in the block's text, into rows.
fn push_rows(rows: &mut Vec<Row>, line: ShapedLine, start: usize, width: Option<Pixels>) {
    let mut glyphs: Vec<(usize, f32)> = line
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| (glyph.index, glyph.position.x.into()))
        .collect();
    glyphs.sort_by_key(|(index, _)| *index);
    let end = f32::from(line.width());
    let x = |at: usize| glyphs.get(glyphs.partition_point(|(index, _)| *index < at)).map_or(end, |(_, x)| *x);

    let ranges = match width {
        Some(width) if end > width.into() => wrap::rows(&line.text, width.into(), x),
        _ => std::iter::once(0..line.text.len()).collect(),
    };
    let last = ranges.len() - 1;
    let mut cursor = line.cursor();
    for (i, range) in ranges.into_iter().enumerate() {
        rows.push(Row {
            line: cursor.take_until(range.end),
            range: start + range.start..start + range.end,
            top: px(0.),
            line_top: px(0.),
            bottom: px(0.),
            indent: px(0.),
            wraps: i < last,
        });
    }
}

/// Puts the rows under each other, with room for objects taller than a line.
fn stack(rows: &mut [Row], objects: &[PlacedObject], baseline: Pixels, line_height: Pixels) {
    let mut y = px(0.);
    for row in rows {
        let (mut above, mut below) = (px(0.), px(0.));
        for object in objects.iter().filter(|object| row.range.contains(&object.at)) {
            above = above.max(object.ascent - baseline);
            below = below.max(object.descent - (line_height - baseline));
        }
        row.top = y;
        row.line_top = y + above.ceil();
        row.bottom = row.line_top + line_height + below.ceil();
        y = row.bottom;
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{TextRun, blue, font, green, red};

    use super::RunsLeft;

    #[test]
    fn runs_are_split_where_lines_end() {
        let run = |len, color| TextRun {
            len,
            font: font("Helvetica"),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = [run(3, red()), run(4, blue()), run(1, green())];
        let mut left = RunsLeft { runs: &runs, used: 0 };
        let mut take = |len| left.take(len).into_iter().map(|run| (run.len, run.color)).collect::<Vec<_>>();
        assert_eq!(take(2), [(2, red())]);
        assert_eq!(take(0), []);
        assert_eq!(take(4), [(1, red()), (3, blue())]);
        assert_eq!(take(9), [(1, blue()), (1, green())]);
        assert_eq!(take(1), []);
    }
}
