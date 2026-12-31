//! Text the system's input method is still composing, such as Japanese before it is converted or an accent waiting for
//! its letter. It is shown at the cursor, and only reaches the program once it is finished.

use std::ops::Range;

use gpui_kit::{
    App, Bounds, Hsla, Pixels, Point, ShapedLine, SharedString, TextAlign, TextRun, UnderlineStyle, Window, fill,
    point, px, size,
};

use crate::{metrics::CellMetrics, theme::TerminalTheme};

/// Ranges count UTF-16 code units, as the system does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Composition {
    pub text: SharedString,
    /// The part being converted, or where the next character goes.
    pub selected: Range<usize>,
}

impl Composition {
    pub fn new(text: &str, selected: Option<Range<usize>>) -> Self {
        let end = utf16_length(text);
        Self { text: text.into(), selected: selected.unwrap_or(end..end) }
    }

    pub fn range(&self) -> Range<usize> {
        0..utf16_length(&self.text)
    }

    /// Lays the text out from the cursor. Text that does not fit before the right edge moves left, so its end shows.
    pub fn layout(
        &self,
        cursor: Point<Pixels>,
        area: Bounds<Pixels>,
        theme: &TerminalTheme,
        color: Hsla,
        metrics: &CellMetrics,
        window: &Window,
    ) -> ComposedLine {
        let underline = UnderlineStyle { thickness: metrics.stroke, color: Some(color), wavy: false };
        let run = TextRun {
            len: self.text.len(),
            font: theme.font.clone(),
            color,
            underline: Some(underline),
            ..TextRun::default()
        };
        let line = window.text_system().shape_line(self.text.clone(), theme.font_size, &[run], None);
        let left = cursor.x.min(area.right() - line.width()).max(area.left());
        ComposedLine { line, origin: point(left, cursor.y), height: metrics.cell.height }
    }

    /// The byte offset of a UTF-16 one.
    fn byte_offset(&self, utf16: usize) -> usize {
        let mut units = 0;
        let mut boundaries = self.text.char_indices().skip_while(|(_, character)| {
            let is_before = units < utf16;
            units += character.len_utf16();
            is_before
        });
        boundaries.next().map_or(self.text.len(), |(offset, _)| offset)
    }

    /// Where a range of the text is on screen, for the window with conversions the system shows next to it.
    pub fn bounds_for(&self, range: Range<usize>, line: &ComposedLine) -> Bounds<Pixels> {
        let left = line.line.x_for_index(self.byte_offset(range.start));
        let right = line.line.x_for_index(self.byte_offset(range.end));
        Bounds::new(line.origin + point(left, px(0.)), size(right - left, line.height))
    }
}

/// Text under composition, laid out at the cursor.
pub(crate) struct ComposedLine {
    line: ShapedLine,
    origin: Point<Pixels>,
    height: Pixels,
}

impl ComposedLine {
    pub fn paint(&self, background: Hsla, window: &mut Window, cx: &mut App) {
        window.paint_quad(fill(Bounds::new(self.origin, size(self.line.width(), self.height)), background));
        if let Err(error) = self.line.paint(self.origin, self.height, TextAlign::Left, None, window, cx) {
            tracing::debug!("composed text could not be painted: {error:#}");
        }
    }
}

fn utf16_length(text: &str) -> usize {
    text.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_from_the_system_are_converted_to_bytes() {
        let composition = Composition::new("aé日😀b", None);
        let offsets: Vec<usize> = [0, 1, 2, 3, 5, 6].map(|utf16| composition.byte_offset(utf16)).into();
        assert_eq!(offsets, [0, 1, 3, 6, 10, 11]);
        assert_eq!(composition.range(), 0..6);
        assert_eq!(composition.selected, 6..6, "the caret starts at the end");
    }
}
