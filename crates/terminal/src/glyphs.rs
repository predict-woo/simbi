//! The shape of every character on screen, ready to paint into its cell.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::{
    Font, FontId, FontStyle, FontWeight, GlyphId, Hsla, Pixels, Point, SharedString, TextRun, Window, point, px,
};

use crate::{
    metrics::CellMetrics,
    screen::{FrameCell, Span},
    sprites::{self, Shape, SpriteCell},
    theme::TerminalTheme,
};

/// Far more than a screen holds at once. A program that shows ever new characters starts the cache over at this size.
const CACHED_CHARACTERS: usize = 4096;

/// How a character is drawn.
pub(crate) enum Drawing {
    Glyphs(Vec<PlacedGlyph>),
    Shapes(Vec<Shape>),
}

pub(crate) struct PlacedGlyph {
    font: FontId,
    glyph: GlyphId,
    /// From the top left of the cell to the glyph's origin on the baseline.
    offset: Point<Pixels>,
    size: Pixels,
    is_emoji: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Character {
    text: SharedString,
    bold: bool,
    italic: bool,
    wide: bool,
}

/// Shapes characters one at a time and remembers the result, for one font at one size.
///
/// Shaping a row as one line would let every rounding error in a glyph's width push the rest of the row off the grid.
#[derive(Default)]
pub(crate) struct GlyphCache {
    drawings: HashMap<Character, Rc<Drawing>>,
}

impl GlyphCache {
    /// Forgets everything. Needed when the font, its size or the scale of the display changes.
    pub fn clear(&mut self) {
        self.drawings.clear();
    }

    pub fn drawing(
        &mut self,
        cell: &FrameCell,
        theme: &TerminalTheme,
        metrics: &CellMetrics,
        window: &Window,
    ) -> Rc<Drawing> {
        let character =
            Character { text: cell.text.clone(), bold: cell.bold, italic: cell.italic, wide: cell.span == Span::Two };
        if let Some(drawing) = self.drawings.get(&character) {
            return drawing.clone();
        }
        if self.drawings.len() >= CACHED_CHARACTERS {
            self.drawings.clear();
        }
        let drawing = Rc::new(draw(&character, theme, metrics, window));
        self.drawings.insert(character, drawing.clone());
        drawing
    }
}

fn draw(character: &Character, theme: &TerminalTheme, metrics: &CellMetrics, window: &Window) -> Drawing {
    let mut code_points = character.text.chars();
    if let (Some(only), None) = (code_points.next(), code_points.next())
        && let Some(shapes) = sprites::shapes(only, SpriteCell::new(metrics))
    {
        return Drawing::Shapes(shapes);
    }
    let font = Font {
        weight: if character.bold { FontWeight::BOLD } else { theme.font.weight },
        style: if character.italic { FontStyle::Italic } else { theme.font.style },
        ..theme.font.clone()
    };
    let width = metrics.cell.width * if character.wide { 2. } else { 1. };
    Drawing::Glyphs(place(&character.text, font, theme.font_size, width, metrics, window))
}

/// Shapes text and centres it in `width`. Characters the font does not have come from other fonts, whose glyphs can be
/// wider than the cell. Those are made smaller until they fit.
fn place(
    text: &SharedString,
    font: Font,
    size: Pixels,
    width: Pixels,
    metrics: &CellMetrics,
    window: &Window,
) -> Vec<PlacedGlyph> {
    let run = [TextRun { len: text.len(), font, ..TextRun::default() }];
    let shape = |size| window.text_system().layout_line(text.clone(), size, &run, None);
    let mut size = size;
    let mut line = shape(size);
    // The cell is the font's own width rounded to a device pixel, so its own glyphs may be up to half a pixel too wide.
    let device_pixel = px(1. / metrics.scale);
    if line.width > width + device_pixel {
        size *= width / line.width;
        line = shape(size);
    }
    let start = point((width - line.width) / 2., metrics.baseline);
    line.runs
        .iter()
        .flat_map(|run| run.glyphs.iter().map(move |glyph| (run.font_id, glyph)))
        .map(|(font, glyph)| PlacedGlyph {
            font,
            glyph: glyph.id,
            offset: start + glyph.position,
            size,
            is_emoji: glyph.is_emoji,
        })
        .collect()
}

impl Drawing {
    /// Paints the character into the cell at `origin`.
    pub fn paint(&self, origin: Point<Pixels>, color: Hsla, window: &mut Window) {
        match self {
            Self::Shapes(shapes) => sprites::paint(shapes, origin, color, window),
            Self::Glyphs(glyphs) => {
                for glyph in glyphs {
                    let origin = origin + glyph.offset;
                    let painted = if glyph.is_emoji {
                        window.paint_emoji(origin, glyph.font, glyph.glyph, glyph.size)
                    } else {
                        window.paint_glyph(origin, glyph.font, glyph.glyph, glyph.size, color)
                    };
                    if let Err(error) = painted {
                        tracing::debug!("a glyph could not be painted: {error:#}");
                    }
                }
            }
        }
    }
}

impl SpriteCell {
    fn new(metrics: &CellMetrics) -> Self {
        let device = |length: Pixels| (length * metrics.scale).as_f32().round() as i32;
        Self { width: device(metrics.cell.width), height: device(metrics.cell.height), stroke: device(metrics.stroke) }
    }
}
