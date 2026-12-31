//! The size of a cell, and where text and lines sit in it.

use gpui_kit::{Pixels, Point, Size, Window, point, px, size};

use crate::theme::TerminalTheme;

/// The grid a terminal shows, with the size of a cell in device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GridSize {
    pub columns: u16,
    pub rows: u16,
    pub cell_width: u32,
    pub cell_height: u32,
}

/// A cell on the visible grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CellPosition {
    pub column: u16,
    pub row: u16,
}

/// Cells are a whole number of device pixels, so their edges are crisp and neighbours meet without a seam. Everything
/// here is in logical pixels, relative to the top left of the cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CellMetrics {
    pub scale: f32,
    pub cell: Size<Pixels>,
    pub baseline: Pixels,
    pub underline_top: Pixels,
    pub strikethrough_top: Pixels,
    /// The thickness of underlines, cursors and thin box-drawing lines.
    pub stroke: Pixels,
}

impl CellMetrics {
    pub fn measure(theme: &TerminalTheme, window: &Window) -> Self {
        let text = window.text_system();
        let font = text.resolve_font(&theme.font);
        // Measured at the size glyphs are rasterized at. Fonts can be spaced differently at different sizes.
        let scale = window.scale_factor();
        let em = theme.font_size * scale;
        let advance = (' '..='~')
            .filter_map(|c| text.advance(font, em, c).ok())
            .map(|advance| advance.width.as_f32())
            .fold(0., f32::max);
        Self::new(
            FaceMetrics {
                em: em.as_f32(),
                advance,
                ascent: text.ascent(font, em).as_f32(),
                descent: text.descent(font, em).as_f32().abs(),
                x_height: text.x_height(font, em).as_f32(),
            },
            theme.line_height,
            scale,
        )
    }

    fn new(face: FaceMetrics, line_height: f32, scale: f32) -> Self {
        // A face that measures as nothing still needs cells to show it is there.
        let advance = if face.advance > 0. { face.advance } else { face.em * 0.6 };
        let face_height = if face.ascent + face.descent > 0. { face.ascent + face.descent } else { face.em * 1.2 };
        let width = advance.round().max(1.);
        let height = (face_height * line_height).round().max(1.);
        let baseline = ((height - face_height) / 2. + face.ascent).round();
        let stroke = (face.em / 14.).round().max(1.);
        let underline_top = (baseline + (face.descent * 0.3).max(stroke)).round().min(height - stroke);
        let strikethrough_top = (baseline - (face.x_height + stroke) / 2.).round().max(0.);

        let logical = |device: f32| px(device / scale);
        Self {
            scale,
            cell: size(logical(width), logical(height)),
            baseline: logical(baseline),
            underline_top: logical(underline_top),
            strikethrough_top: logical(strikethrough_top),
            stroke: logical(stroke),
        }
    }

    /// The grid that fits in `area`. Never empty, because the engine and programs cannot work with an empty one.
    pub fn grid_size(&self, area: Size<Pixels>) -> GridSize {
        // The division of an exact multiple can come out just below it.
        let cells = |length: Pixels, cell: Pixels| ((length / cell + 0.01).floor() as u16).max(1);
        GridSize {
            columns: cells(area.width, self.cell.width),
            rows: cells(area.height, self.cell.height),
            cell_width: (self.cell.width * self.scale).as_f32().round() as u32,
            cell_height: (self.cell.height * self.scale).as_f32().round() as u32,
        }
    }

    pub fn cell_origin(&self, position: CellPosition) -> Point<Pixels> {
        point(self.cell.width * f32::from(position.column), self.cell.height * f32::from(position.row))
    }

    /// The cell under a point relative to the grid, or the nearest one for a point outside it.
    pub fn cell_at(&self, position: Point<Pixels>, grid: GridSize) -> CellPosition {
        // Casting to an integer already clamps at zero.
        let cell = |offset: Pixels, cell: Pixels, count: u16| ((offset / cell) as u16).min(count - 1);
        CellPosition {
            column: cell(position.x, self.cell.width, grid.columns),
            row: cell(position.y, self.cell.height, grid.rows),
        }
    }
}

/// What a font reports about itself, in device pixels.
struct FaceMetrics {
    em: f32,
    advance: f32,
    ascent: f32,
    descent: f32,
    x_height: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Menlo at 12 points on a display with `scale` device pixels per point.
    fn menlo(scale: f32) -> CellMetrics {
        let em = 12. * scale;
        let face =
            FaceMetrics { em, advance: em * 0.602, ascent: em * 0.928, descent: em * 0.236, x_height: em * 0.547 };
        CellMetrics::new(face, 1., scale)
    }

    #[test]
    fn cells_are_whole_device_pixels_at_any_scale() {
        for scale in [1., 1.25, 1.5, 2., 3.] {
            let metrics = menlo(scale);
            for length in [metrics.cell.width, metrics.cell.height, metrics.baseline, metrics.stroke] {
                let device = length.as_f32() * scale;
                assert!((device - device.round()).abs() < 0.001, "{device} at {scale}");
            }
        }
    }

    #[test]
    fn an_area_that_is_an_exact_multiple_of_the_cell_fits_that_many_cells() {
        for scale in [1., 1.25, 1.5, 2.] {
            let metrics = menlo(scale);
            let area = size(metrics.cell.width * 80., metrics.cell.height * 24.);
            let grid = metrics.grid_size(area);
            assert_eq!((grid.columns, grid.rows), (80, 24), "at {scale}");
        }
    }

    #[test]
    fn a_collapsed_area_still_holds_one_cell() {
        let grid = menlo(2.).grid_size(size(px(0.), px(0.)));
        assert_eq!((grid.columns, grid.rows), (1, 1));
    }

    #[test]
    fn points_outside_the_grid_belong_to_the_nearest_cell() {
        let metrics = menlo(1.);
        let grid = metrics.grid_size(size(metrics.cell.width * 10., metrics.cell.height * 5.));
        assert_eq!(metrics.cell_at(point(px(-5.), px(-5.)), grid), CellPosition { column: 0, row: 0 });
        assert_eq!(metrics.cell_at(point(px(5000.), px(5000.)), grid), CellPosition { column: 9, row: 4 });
        let inside = metrics.cell_origin(CellPosition { column: 3, row: 2 }) + point(px(1.), px(1.));
        assert_eq!(metrics.cell_at(inside, grid), CellPosition { column: 3, row: 2 });
    }
}
