//! Block elements and braille: rectangles in parts of the cell.

use super::{Shape, SpriteCell};

/// A part of the cell as `(left, top, right, bottom)`, counted in eighths from its top left.
type Eighths = (i32, i32, i32, i32);

const FULL: Eighths = (0, 0, 8, 8);
const UPPER_LEFT: Eighths = (0, 0, 4, 4);
const UPPER_RIGHT: Eighths = (4, 0, 8, 4);
const LOWER_LEFT: Eighths = (0, 4, 4, 8);
const LOWER_RIGHT: Eighths = (4, 4, 8, 8);

pub(super) fn shapes(character: char, cell: SpriteCell) -> Option<Vec<Shape>> {
    // The code points count the eighths that are filled: up from the bottom, then down from a full cell's width.
    let nth = |first: char| character as i32 - first as i32;
    let parts: &[Eighths] = match character {
        '▀' => &[(0, 0, 8, 4)],
        '▁'..='█' => &[(0, 7 - nth('▁'), 8, 8)],
        '▉'..='▏' => &[(0, 0, 7 - nth('▉'), 8)],
        '▐' => &[(4, 0, 8, 8)],
        '░' => return Some(vec![shade(cell, 0.25)]),
        '▒' => return Some(vec![shade(cell, 0.5)]),
        '▓' => return Some(vec![shade(cell, 0.75)]),
        '▔' => &[(0, 0, 8, 1)],
        '▕' => &[(7, 0, 8, 8)],
        '▖' => &[LOWER_LEFT],
        '▗' => &[LOWER_RIGHT],
        '▘' => &[UPPER_LEFT],
        '▙' => &[UPPER_LEFT, LOWER_LEFT, LOWER_RIGHT],
        '▚' => &[UPPER_LEFT, LOWER_RIGHT],
        '▛' => &[UPPER_LEFT, UPPER_RIGHT, LOWER_LEFT],
        '▜' => &[UPPER_LEFT, UPPER_RIGHT, LOWER_RIGHT],
        '▝' => &[UPPER_RIGHT],
        '▞' => &[UPPER_RIGHT, LOWER_LEFT],
        '▟' => &[UPPER_RIGHT, LOWER_LEFT, LOWER_RIGHT],
        _ => return None,
    };
    Some(parts.iter().map(|part| rectangle(*part, cell, 1.)).collect())
}

fn shade(cell: SpriteCell, opacity: f32) -> Shape {
    rectangle(FULL, cell, opacity)
}

fn rectangle((left, top, right, bottom): Eighths, cell: SpriteCell, opacity: f32) -> Shape {
    // Rounding the edges and not the sizes makes parts that share an edge meet.
    let at = |eighths: i32, length: i32| (eighths * length + 4) / 8;
    Shape::Rectangle {
        left: at(left, cell.width),
        top: at(top, cell.height),
        right: at(right, cell.width),
        bottom: at(bottom, cell.height),
        opacity,
    }
}

/// Two columns of four dots. Rows are spaced evenly across cells, so graphs drawn with these dots have no bands.
pub(super) fn braille(character: char, cell: SpriteCell) -> Vec<Shape> {
    /// The column and row of the dot that each bit of the code point stands for.
    const DOTS: [(i32, i32); 8] = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)];
    let dot = (cell.width / 4).min(cell.height / 8).max(1);
    let bits = character as u32 - 0x2800;
    let position = |index: i32, count: i32, length: i32| ((2 * index + 1) * length / count - dot) / 2;
    DOTS.iter()
        .enumerate()
        .filter(|(bit, _)| bits & (1 << bit) != 0)
        .map(|(_, (column, row))| {
            let (left, top) = (position(*column, 2, cell.width), position(*row, 4, cell.height));
            Shape::rectangle(left, top, left + dot, top + dot)
        })
        .collect()
}
