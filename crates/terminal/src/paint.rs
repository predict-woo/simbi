//! Paints a frame of the terminal.

use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, Hsla, Pixels, Point, UnderlineStyle, Window, fill, outline, point, px, size,
};
use libghostty_vt::style::Underline;

use crate::{
    composition::ComposedLine,
    glyphs::GlyphCache,
    links::Link,
    metrics::{CellMetrics, CellPosition},
    screen::{Cursor, CursorShape, Frame, FrameCell, Row, Span},
    theme::TerminalTheme,
};

/// Everything a frame is painted from.
pub(crate) struct Painter<'a> {
    pub frame: &'a Frame,
    pub theme: &'a TerminalTheme,
    pub metrics: &'a CellMetrics,
    pub glyphs: &'a mut GlyphCache,
    pub bounds: Bounds<Pixels>,
    /// `None` while the cursor is hidden.
    pub cursor: Option<Cursor>,
    /// Takes the cursor's place while text is being composed.
    pub composed: Option<&'a ComposedLine>,
    /// The link under the pointer.
    pub link: Option<&'a Link>,
}

/// Neighbouring cells of one color.
#[derive(Debug, PartialEq)]
struct ColorRun {
    start: usize,
    end: usize,
    color: Hsla,
}

impl Painter<'_> {
    /// Things that do not overlap share a layer, which is much faster than letting gpui work out the order of every cell.
    pub fn paint(mut self, window: &mut Window, cx: &mut App) {
        let bounds = self.bounds;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_quad(fill(bounds, self.frame.background));
            window.paint_layer(|window| self.paint_backgrounds(window));
            window.paint_layer(|window| self.paint_text(window));
            window.paint_layer(|window| self.paint_decorations(window));
            if let Some(line) = self.composed {
                line.paint(self.frame.background, window, cx);
            } else if let Some(cursor) = self.cursor {
                self.paint_cursor(cursor, window);
            }
        });
    }

    fn cell_origin(&self, column: usize, row: usize) -> Point<Pixels> {
        self.bounds.origin + self.metrics.cell_origin(CellPosition { column: column as u16, row: row as u16 })
    }

    fn cell_bounds(&self, column: usize, row: usize, columns: usize) -> Bounds<Pixels> {
        let extent = size(self.metrics.cell.width * columns as f32, self.metrics.cell.height);
        Bounds::new(self.cell_origin(column, row), extent)
    }

    fn paint_backgrounds(&self, window: &mut Window) {
        let selection = self.theme.colors.selection.into();
        for (index, row) in self.frame.rows.iter().enumerate() {
            for run in background_runs(row, selection) {
                window.paint_quad(fill(self.cell_bounds(run.start, index, run.end - run.start), run.color));
            }
        }
    }

    fn paint_text(&mut self, window: &mut Window) {
        let frame = self.frame;
        for (index, row) in frame.rows.iter().enumerate() {
            for (column, cell) in row.cells.iter().enumerate() {
                self.paint_character(cell, column, index, cell.foreground, window);
            }
        }
    }

    fn paint_character(&mut self, cell: &FrameCell, column: usize, row: usize, color: Hsla, window: &mut Window) {
        if !cell.text.is_empty() {
            let drawing = self.glyphs.drawing(cell, self.theme, self.metrics, window);
            drawing.paint(self.cell_origin(column, row), color, window);
        }
    }

    fn paint_decorations(&self, window: &mut Window) {
        for (index, row) in self.frame.rows.iter().enumerate() {
            let link = self.link.map_or(0..0, |link| link.columns(index as u16, row.cells.len() as u16));
            for (column, cell) in row.cells.iter().enumerate() {
                let origin = self.cell_origin(column, index);
                if link.contains(&(column as u16)) && cell.underline == Underline::None {
                    self.paint_underline(Underline::Single, origin, cell.foreground, window);
                }
                self.paint_underline(cell.underline, origin, cell.underline_color, window);
                if cell.strikethrough {
                    self.paint_line(origin, self.metrics.strikethrough_top, cell.foreground, window);
                }
                if cell.overline {
                    self.paint_line(origin, px(0.), cell.foreground, window);
                }
            }
        }
    }

    fn paint_line(&self, cell: Point<Pixels>, top: Pixels, color: Hsla, window: &mut Window) {
        let bounds = Bounds::new(cell + point(px(0.), top), size(self.metrics.cell.width, self.metrics.stroke));
        window.paint_quad(fill(bounds, color));
    }

    fn paint_underline(&self, kind: Underline, cell: Point<Pixels>, color: Hsla, window: &mut Window) {
        let CellMetrics { stroke, underline_top, .. } = *self.metrics;
        let (width, height) = (self.metrics.cell.width, self.metrics.cell.height);
        match kind {
            Underline::None => {}
            Underline::Double => {
                let lower = (underline_top + stroke * 2.).min(height - stroke);
                self.paint_line(cell, lower - stroke * 2., color, window);
                self.paint_line(cell, lower, color, window);
            }
            Underline::Curly => {
                // gpui draws a wave three times as high as its line is thick.
                let top = underline_top.min(height - stroke * 3.);
                let style = UnderlineStyle { thickness: stroke, color: Some(color), wavy: true };
                window.paint_underline(cell + point(px(0.), top), width, &style);
            }
            Underline::Dotted | Underline::Dashed => {
                // Whole dots or dashes with whole gaps, so the pattern goes on unbroken in the next cell.
                let length = if kind == Underline::Dotted { stroke * 2. } else { width / 2. };
                let pieces = (width / length).round().max(1.);
                let step = width / pieces;
                for piece in 0..pieces as usize {
                    let origin = cell + point(step * piece as f32, underline_top);
                    window.paint_quad(fill(Bounds::new(origin, size(step / 2., stroke)), color));
                }
            }
            // Kinds the engine may add still show that the text is underlined.
            _ => self.paint_line(cell, underline_top, color, window),
        }
    }

    fn paint_cursor(&mut self, cursor: Cursor, window: &mut Window) {
        let columns = if cursor.span == Span::Two { 2 } else { 1 };
        let (column, row) = (usize::from(cursor.column), usize::from(cursor.row));
        let cell = self.cell_bounds(column, row, columns);
        // Thin cursors are easy to lose, so they are a little thicker than an underline.
        let stroke = self.metrics.stroke.max(px(1.)) + px(0.5);
        match cursor.shape {
            CursorShape::Block => {
                window.paint_quad(fill(cell, cursor.color));
                let frame = self.frame;
                if let Some(covered) = frame.rows.get(row).and_then(|row| row.cells.get(column)) {
                    let text = covered.background.unwrap_or(frame.background);
                    window.paint_layer(|window| self.paint_character(covered, column, row, text, window));
                }
            }
            CursorShape::HollowBlock => {
                let border = outline(cell, cursor.color, BorderStyle::Solid).border_widths(self.metrics.stroke);
                window.paint_quad(border);
            }
            CursorShape::Bar => {
                window.paint_quad(fill(Bounds::new(cell.origin, size(stroke, cell.size.height)), cursor.color));
            }
            CursorShape::Underline => {
                let origin = point(cell.left(), cell.bottom() - stroke);
                window.paint_quad(fill(Bounds::new(origin, size(cell.size.width, stroke)), cursor.color));
            }
        }
    }
}

/// The backgrounds that differ from the terminal's own, with the selection on top.
fn background_runs(row: &Row, selection: Hsla) -> Vec<ColorRun> {
    let mut runs: Vec<ColorRun> = Vec::new();
    for (column, cell) in row.cells.iter().enumerate() {
        let color = if row.selected.contains(&column) { Some(selection) } else { cell.background };
        let Some(color) = color else { continue };
        match runs.last_mut() {
            Some(last) if last.end == column && last.color == color => last.end += 1,
            _ => runs.push(ColorRun { start: column, end: column + 1, color }),
        }
    }
    runs
}
