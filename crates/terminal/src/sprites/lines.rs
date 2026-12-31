//! Box-drawing characters: lines from the middle of the cell to its edges.

use gpui_kit::point;

use super::{Outline, Segment, Shape, SpriteCell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Weight {
    None,
    Light,
    Heavy,
    Double,
}

/// The lines that leave the middle of the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Arms {
    up: Weight,
    right: Weight,
    down: Weight,
    left: Weight,
}

pub(super) fn shapes(character: char, cell: SpriteCell) -> Option<Vec<Shape>> {
    match character {
        '╭' => Some(vec![rounded_corner(1., 1., cell)]),
        '╮' => Some(vec![rounded_corner(-1., 1., cell)]),
        '╯' => Some(vec![rounded_corner(-1., -1., cell)]),
        '╰' => Some(vec![rounded_corner(1., -1., cell)]),
        '╱' => Some(vec![diagonal(cell, false)]),
        '╲' => Some(vec![diagonal(cell, true)]),
        '╳' => Some(vec![diagonal(cell, false), diagonal(cell, true)]),
        '┄' => Some(dashes(3, Weight::Light, true, cell)),
        '┅' => Some(dashes(3, Weight::Heavy, true, cell)),
        '┆' => Some(dashes(3, Weight::Light, false, cell)),
        '┇' => Some(dashes(3, Weight::Heavy, false, cell)),
        '┈' => Some(dashes(4, Weight::Light, true, cell)),
        '┉' => Some(dashes(4, Weight::Heavy, true, cell)),
        '┊' => Some(dashes(4, Weight::Light, false, cell)),
        '┋' => Some(dashes(4, Weight::Heavy, false, cell)),
        '╌' => Some(dashes(2, Weight::Light, true, cell)),
        '╍' => Some(dashes(2, Weight::Heavy, true, cell)),
        '╎' => Some(dashes(2, Weight::Light, false, cell)),
        '╏' => Some(dashes(2, Weight::Heavy, false, cell)),
        _ => arms(character).map(|arms| straight_lines(arms, cell)),
    }
}

/// Reads the arms of a character off a table, in the order of the code points. Each is written as the weights of its up,
/// right, down and left arm: 0 for none, 1 light, 2 heavy, 3 double. Characters drawn another way are 0000.
fn arms(character: char) -> Option<Arms> {
    const LIGHT_AND_HEAVY: &str = "\
        0101 0202 1010 2020 0000 0000 0000 0000 0000 0000 0000 0000 \
        0110 0210 0120 0220 0011 0012 0021 0022 1100 1200 2100 2200 \
        1001 1002 2001 2002 1110 1210 2110 1120 2120 2210 1220 2220 \
        1011 1012 2011 1021 2021 2012 1022 2022 0111 0112 0211 0212 \
        0121 0122 0221 0222 1101 1102 1201 1202 2101 2102 2201 2202 \
        1111 1112 1211 1212 2111 1121 2121 2112 2211 1122 1221 2212 \
        1222 2122 2221 2222 0000 0000 0000 0000";
    const DOUBLE: &str = "\
        0303 3030 0310 0130 0330 0013 0031 0033 1300 3100 3300 1003 \
        3001 3003 1310 3130 3330 1013 3031 3033 0313 0131 0333 1303 \
        3101 3303 1313 3131 3333";
    const HALVES: &str = "0001 1000 0100 0010 0002 2000 0200 0020 0201 1020 0102 2010";
    let (table, first) = match character {
        '\u{2500}'..='\u{254F}' => (LIGHT_AND_HEAVY, '\u{2500}'),
        '\u{2550}'..='\u{256C}' => (DOUBLE, '\u{2550}'),
        '\u{2574}'..='\u{257F}' => (HALVES, '\u{2574}'),
        _ => return None,
    };
    let entry = table.split_whitespace().nth(character as usize - first as usize)?;
    let mut weights = entry.bytes().map(|digit| match digit {
        b'1' => Weight::Light,
        b'2' => Weight::Heavy,
        b'3' => Weight::Double,
        _ => Weight::None,
    });
    let mut next = || weights.next().unwrap_or(Weight::None);
    Some(Arms { up: next(), right: next(), down: next(), left: next() })
}

/// Where lines of each weight run across a dimension of the cell.
#[derive(Clone, Copy)]
struct Bands {
    length: i32,
    light: (i32, i32),
    heavy: (i32, i32),
    /// The outer edges of a double line, whose inner edges are those of a light one.
    double: (i32, i32),
}

impl Bands {
    fn new(length: i32, stroke: i32) -> Self {
        let centered = |thickness: i32| {
            let start = (length - thickness).max(0) / 2;
            (start, start + thickness)
        };
        let light = centered(stroke);
        Self { length, light, heavy: centered(stroke * 2), double: (light.0 - stroke, light.1 + stroke) }
    }
}

/// An arm and what it meets in the middle of the cell. `before` and `after` cross it, on the side of the smaller and the
/// larger coordinate.
struct Arm {
    weight: Weight,
    opposite: Weight,
    before: Weight,
    after: Weight,
    toward_end: bool,
}

impl Arm {
    /// The pieces of the arm: from and to along it, then from and to across it.
    fn pieces(&self, along: Bands, across: Bands) -> Vec<(i32, i32, i32, i32)> {
        // The edge of a crossing band that the arm has to reach, which is the far one.
        let far = |band: (i32, i32)| if self.toward_end { band.0 } else { band.1 };
        let near = |band: (i32, i32)| if self.toward_end { band.1 } else { band.0 };
        let crossed_by = |weight| self.before == weight || self.after == weight;
        let inner = if crossed_by(Weight::Heavy) {
            far(along.heavy)
        } else if self.before != self.after || self.weight == self.opposite {
            far(if crossed_by(Weight::Double) { along.double } else { along.light })
        } else if self.before == Weight::None {
            far(along.light)
        } else {
            near(along.light)
        };
        let piece = |inner: i32, band: (i32, i32)| {
            if self.toward_end { (inner, along.length, band.0, band.1) } else { (0, inner, band.0, band.1) }
        };
        // Where two double lines meet, the inner strokes turn the corner before they reach the middle.
        let turned = |crossing| if crossing == Weight::Double { near(along.light) } else { inner };
        match self.weight {
            Weight::None => Vec::new(),
            Weight::Light => vec![piece(inner, across.light)],
            Weight::Heavy => vec![piece(inner, across.heavy)],
            Weight::Double => vec![
                piece(turned(self.before), (across.double.0, across.light.0)),
                piece(turned(self.after), (across.light.1, across.double.1)),
            ],
        }
    }
}

fn straight_lines(Arms { up, right, down, left }: Arms, cell: SpriteCell) -> Vec<Shape> {
    let columns = Bands::new(cell.width, cell.stroke);
    let rows = Bands::new(cell.height, cell.stroke);
    let vertical = [
        Arm { weight: up, opposite: down, before: left, after: right, toward_end: false },
        Arm { weight: down, opposite: up, before: left, after: right, toward_end: true },
    ];
    let horizontal = [
        Arm { weight: left, opposite: right, before: up, after: down, toward_end: false },
        Arm { weight: right, opposite: left, before: up, after: down, toward_end: true },
    ];
    let vertical = vertical.iter().flat_map(|arm| arm.pieces(rows, columns));
    let horizontal = horizontal.iter().flat_map(|arm| arm.pieces(columns, rows));
    vertical
        .map(|(top, bottom, left, right)| Shape::rectangle(left, top, right, bottom))
        .chain(horizontal.map(|(left, right, top, bottom)| Shape::rectangle(left, top, right, bottom)))
        .collect()
}

/// Dashes with half a gap at each end, so the gaps between characters look like those inside one.
fn dashes(count: i32, weight: Weight, horizontal: bool, cell: SpriteCell) -> Vec<Shape> {
    let (length, across) = if horizontal { (cell.width, cell.height) } else { (cell.height, cell.width) };
    let bands = Bands::new(across, cell.stroke);
    let (near, far) = if weight == Weight::Heavy { bands.heavy } else { bands.light };
    let gap = (length / (2 * count)).clamp(1, cell.stroke.max(4));
    (0..count)
        .map(|index| {
            let start = index * length / count + gap / 2;
            let end = (index + 1) * length / count - (gap - gap / 2);
            if horizontal { Shape::rectangle(start, near, end, far) } else { Shape::rectangle(near, start, far, end) }
        })
        .collect()
}

/// A quarter circle between two edges of the cell. `x` and `y` are 1 to turn right and down, and -1 to turn left and up.
fn rounded_corner(x: f32, y: f32, cell: SpriteCell) -> Shape {
    /// How far the curve's control points are from the corner it rounds off, as a part of its radius.
    const TIGHTNESS: f32 = 0.25;
    let stroke = cell.stroke as f32;
    let middle = |length: i32| Bands::new(length, cell.stroke).light.0 as f32 + stroke / 2.;
    let (center_x, center_y) = (middle(cell.width), middle(cell.height));
    let edge = |direction: f32, length: i32| if direction > 0. { length as f32 } else { 0. };
    let (edge_x, edge_y) = (edge(x, cell.width), edge(y, cell.height));
    let radius = (edge_x - center_x).abs().min((edge_y - center_y).abs());
    Shape::Outline(Outline {
        start: point(center_x, edge_y),
        segments: vec![
            Segment::Line(point(center_x, center_y + y * radius)),
            Segment::Curve {
                to: point(center_x + x * radius, center_y),
                control_a: point(center_x, center_y + y * radius * TIGHTNESS),
                control_b: point(center_x + x * radius * TIGHTNESS, center_y),
            },
            Segment::Line(point(edge_x, center_y)),
        ],
        stroke: Some(stroke),
    })
}

fn diagonal(cell: SpriteCell, falling: bool) -> Shape {
    let (width, height) = (cell.width as f32, cell.height as f32);
    let (start, end) = if falling { (0., height) } else { (height, 0.) };
    Shape::Outline(Outline {
        start: point(0., start),
        segments: vec![Segment::Line(point(width, end))],
        stroke: Some(cell.stroke as f32),
    })
}
