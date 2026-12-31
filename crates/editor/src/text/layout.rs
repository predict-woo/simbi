//! Shaped rows of text, and the questions a caret and a pointer ask of them.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

use fdl_core::model::BlockId;
use gpui_kit::*;

use super::{runs::StyledText, runs::TextStyle, wrap};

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
    top: Pixels,
    /// Distance from the left edge, for centered and right-aligned text.
    indent: Pixels,
    /// The next row continues the same line.
    wraps: bool,
}

pub(crate) struct TextLayout {
    rows: Vec<Row>,
    chips: Vec<super::runs::Chip>,
    labels: Vec<Label>,
    line_height: Pixels,
    bounds: Bounds<Pixels>,
}

/// What is drawn over an object character.
struct Label {
    at: usize,
    line: ShapedLine,
    raise: Pixels,
}

impl TextLayout {
    pub fn shape(styled: &StyledText, style: &TextStyle, width: Option<Pixels>, window: &Window) -> Self {
        let text_system = window.text_system();
        let font = text_system.resolve_font(&style.font);
        let ascent = text_system.ascent(font, style.size);
        let descent = text_system.descent(font, style.size).abs();
        let labels: Vec<_> = styled.objects.iter().map(|object| label(object, style, window)).collect();

        let mut rows = Vec::new();
        let mut start = 0;
        for text in styled.text.split('\n') {
            let range = start..start + text.len();
            let runs = runs_in(&styled.runs, &range);
            let mut line = text_system.shape_line(SharedString::new(text), style.size, &runs, None);
            // Every line sits on the same baseline, whatever fonts are in it.
            let layout = LineLayout { ascent, descent, ..make_room(&line, &gaps(styled, &labels, &range, &line)) };
            *line = Arc::new(layout);
            push_rows(&mut rows, line, start, width, style.line_height);
            start = range.end + 1;
        }
        Self { rows, chips: styled.chips.clone(), labels, line_height: style.line_height, bounds: Bounds::default() }
    }

    pub fn size(&self) -> Size<Pixels> {
        let width = self.rows.iter().map(|row| row.line.width()).fold(px(0.), Pixels::max);
        size(width.ceil(), self.line_height * self.rows.len())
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
        Bounds::new(self.bounds.origin + point(x, row.top), size(px(1.), self.line_height))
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
        let row = ((position.y - self.bounds.origin.y) / self.line_height).floor().max(0.) as usize;
        self.stop_in_row(row.min(self.rows.len().saturating_sub(1)), position.x)
    }

    /// The character under a point, or `None` beside and between them.
    pub fn character_at(&self, position: Point<Pixels>) -> Option<usize> {
        let row = self
            .rows
            .iter()
            .find(|row| (row.top..row.top + self.line_height).contains(&(position.y - self.bounds.origin.y)))?;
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
                (right > left).then(|| Bounds::new(origin, size(right - left, self.line_height)))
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
        let mut paint = |line: &ShapedLine, origin: Point<Pixels>| {
            if let Err(error) = line.paint(origin, self.line_height, TextAlign::Left, None, window, cx) {
                tracing::warn!(%error, "could not paint a line of text");
            }
        };
        for row in &self.rows {
            paint(&row.line, self.bounds.origin + point(row.indent, row.top));
        }
        for label in &self.labels {
            let at = self.caret_bounds(CaretStop { offset: label.at, at_row_end: false }).origin;
            paint(&label.line, at - point(px(0.), label.raise));
        }
    }
}

fn label(object: &super::runs::Object, style: &TextStyle, window: &Window) -> Label {
    let (size, raise) = if object.raised { (style.size * 0.7, style.size * 0.35) } else { (style.size, px(0.)) };
    let color = if object.raised { style.link } else { style.color };
    let run = TextRun {
        len: object.label.len(),
        font: style.font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = SharedString::from(object.label.replace('\n', " "));
    Label { at: object.at, line: window.text_system().shape_line(text, size, &[run], None), raise }
}

/// The parts of `runs` that fall in `range`.
fn runs_in(runs: &[TextRun], range: &Range<usize>) -> Vec<TextRun> {
    let mut at = 0;
    let mut out = Vec::new();
    for run in runs {
        let start = at.max(range.start);
        at += run.len;
        let end = at.min(range.end);
        if start < end {
            out.push(TextRun { len: end - start, ..run.clone() });
        }
    }
    out
}

/// Extra space before characters of one line: `(offset in the line, width)`,
/// in order.
fn gaps(styled: &StyledText, labels: &[Label], range: &Range<usize>, line: &LineLayout) -> Vec<(usize, Pixels)> {
    let within = |at: usize| (range.start..=range.end).contains(&at).then(|| at - range.start);
    let mut gaps: Vec<_> = styled
        .chips
        .iter()
        .flat_map(|chip| [chip.range.start, chip.range.end])
        .filter_map(|at| Some((within(at)?, CHIP_ROOM)))
        .collect();
    for label in labels {
        let Some(at) = within(label.at).filter(|_| label.at < range.end) else { continue };
        let end = at + '\u{fffc}'.len_utf8();
        gaps.push((end, label.line.width() - (line.x_for_index(end) - line.x_for_index(at))));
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
fn push_rows(rows: &mut Vec<Row>, line: ShapedLine, start: usize, width: Option<Pixels>, line_height: Pixels) {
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
            top: line_height * rows.len(),
            indent: px(0.),
            wraps: i < last,
        });
    }
}
