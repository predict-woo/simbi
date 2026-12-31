//! Powerline separators: arrows, half circles and slants that fill the cell.

use gpui_kit::{Point, point};

use super::{Outline, Segment, Shape, SpriteCell};

/// Where the control points of a cubic curve go to make a quarter of an ellipse, as a part of its radius.
const QUARTER: f32 = 0.552_284_8;

pub(super) fn shapes(character: char, cell: SpriteCell) -> Vec<Shape> {
    // Solid shapes and outlined ones take turns.
    let solid = (character as u32).is_multiple_of(2);
    // A solid shape reaches a pixel past the sides of its cell, so its flat edge meets the color of the next cell without
    // a blended seam.
    let overlap = if solid { 1. } else { 0. };
    let at = |x: f32, y: f32| point(x * cell.width as f32 + (x * 2. - 1.) * overlap, y * cell.height as f32);
    let mirrored = |x: f32, y: f32| at(1. - x, y);

    let (start, segments) = match character {
        '\u{E0B0}' | '\u{E0B1}' => corners([at(0., 0.), at(1., 0.5), at(0., 1.)]),
        '\u{E0B2}' | '\u{E0B3}' => corners([at(1., 0.), at(0., 0.5), at(1., 1.)]),
        '\u{E0B4}' | '\u{E0B5}' => half_ellipse(at),
        '\u{E0B6}' | '\u{E0B7}' => half_ellipse(mirrored),
        '\u{E0B8}' => corners([at(0., 0.), at(1., 1.), at(0., 1.)]),
        '\u{E0BA}' => corners([at(1., 0.), at(1., 1.), at(0., 1.)]),
        '\u{E0BC}' => corners([at(0., 0.), at(1., 0.), at(0., 1.)]),
        '\u{E0BE}' => corners([at(0., 0.), at(1., 0.), at(1., 1.)]),
        '\u{E0B9}' | '\u{E0BF}' => corners([at(0., 0.), at(1., 1.)]),
        _ => corners([at(0., 1.), at(1., 0.)]),
    };
    vec![Shape::Outline(Outline { start, segments, stroke: (!solid).then_some(cell.stroke as f32) })]
}

fn corners<const N: usize>(corners: [Point<f32>; N]) -> (Point<f32>, Vec<Segment>) {
    (corners[0], corners[1..].iter().copied().map(Segment::Line).collect())
}

/// The right half of an ellipse, from the top of the cell to its bottom.
fn half_ellipse(at: impl Fn(f32, f32) -> Point<f32>) -> (Point<f32>, Vec<Segment>) {
    let segments = vec![
        Segment::Curve { to: at(1., 0.5), control_a: at(QUARTER, 0.), control_b: at(1., 0.5 - QUARTER / 2.) },
        Segment::Curve { to: at(0., 1.), control_a: at(1., 0.5 + QUARTER / 2.), control_b: at(QUARTER, 1.) },
    ];
    (at(0., 0.), segments)
}
