//! Characters drawn as shapes instead of glyphs: box drawing, blocks, braille and Powerline separators.
//!
//! These are meant to touch the characters next to them. A font's glyphs for them rarely span exactly one cell, which
//! leaves gaps in tables and seams in block art.
//!
//! Adapted from herdr-app's `sprites.rs` (<https://github.com/herdrdev/herdr-app>, Apache-2.0), which follows Ghostty's
//! `src/font/sprite/draw` (<https://github.com/ghostty-org/ghostty>, MIT).

use gpui_kit::{Bounds, Hsla, PathBuilder, Pixels, Point, Window, fill, point, px, size};

mod blocks;
mod lines;
mod powerline;

/// The cell a sprite fills, in device pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpriteCell {
    pub width: i32,
    pub height: i32,
    /// The thickness of a thin line.
    pub stroke: i32,
}

/// A part of a sprite, in device pixels from the top left of the cell.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    Rectangle { left: i32, top: i32, right: i32, bottom: i32, opacity: f32 },
    Outline(Outline),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Outline {
    start: Point<f32>,
    segments: Vec<Segment>,
    /// The thickness to draw the line with. `None` fills the area it encloses.
    stroke: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Segment {
    Line(Point<f32>),
    Curve { to: Point<f32>, control_a: Point<f32>, control_b: Point<f32> },
}

impl Shape {
    fn rectangle(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self::Rectangle { left, top, right, bottom, opacity: 1. }
    }
}

/// The shapes that draw `character`, if it is one that is drawn this way.
pub(crate) fn shapes(character: char, cell: SpriteCell) -> Option<Vec<Shape>> {
    match character {
        '\u{2500}'..='\u{257F}' => lines::shapes(character, cell),
        '\u{2580}'..='\u{259F}' => blocks::shapes(character, cell),
        '\u{2800}'..='\u{28FF}' => Some(blocks::braille(character, cell)),
        '\u{E0B0}'..='\u{E0BF}' => Some(powerline::shapes(character, cell)),
        _ => None,
    }
}

/// Paints shapes into the cell at `origin`, which has to be on a device pixel.
pub(crate) fn paint(shapes: &[Shape], origin: Point<Pixels>, color: Hsla, window: &mut Window) {
    let scale = window.scale_factor();
    let place = |position: Point<f32>| origin + position.map(|device| px(device / scale));
    for shape in shapes {
        match shape {
            &Shape::Rectangle { left, top, right, bottom, opacity } => {
                let origin = place(point(left as f32, top as f32));
                let extent = size(px((right - left) as f32 / scale), px((bottom - top) as f32 / scale));
                window.paint_quad(fill(Bounds::new(origin, extent), color.opacity(opacity)));
            }
            Shape::Outline(outline) => {
                let mut path = match outline.stroke {
                    Some(stroke) => PathBuilder::stroke(px(stroke / scale)),
                    None => PathBuilder::fill(),
                };
                path.move_to(place(outline.start));
                for segment in &outline.segments {
                    match *segment {
                        Segment::Line(to) => path.line_to(place(to)),
                        Segment::Curve { to, control_a, control_b } => {
                            path.cubic_bezier_to(place(to), place(control_a), place(control_b));
                        }
                    }
                }
                // A path that encloses nothing, in a cell too small for it, has nothing to show either.
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
