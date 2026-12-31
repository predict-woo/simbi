use super::*;

const CELL: SpriteCell = SpriteCell { width: 14, height: 28, stroke: 2 };

/// Which device pixels of the cell a sprite covers with rectangles.
fn covered(character: char, cell: SpriteCell) -> Vec<Vec<bool>> {
    let mut pixels = vec![vec![false; cell.width as usize]; cell.height as usize];
    for shape in shapes(character, cell).unwrap() {
        let Shape::Rectangle { left, top, right, bottom, .. } = shape else {
            panic!("{character} is not made of rectangles");
        };
        assert!(left >= 0 && top >= 0 && right <= cell.width && bottom <= cell.height, "{character} leaves its cell");
        for row in &mut pixels[top as usize..bottom as usize] {
            row[left as usize..right as usize].fill(true);
        }
    }
    pixels
}

fn edge_pixels(character: char, column: usize) -> Vec<usize> {
    let pixels = covered(character, CELL);
    (0..pixels.len()).filter(|row| pixels[*row][column]).collect()
}

#[test]
fn horizontal_lines_run_from_edge_to_edge_at_the_same_height() {
    let line = edge_pixels('─', 0);
    assert_eq!(line, [13, 14]);
    for character in ['─', '┬', '┴', '┼', '┤', '┐'] {
        assert_eq!(edge_pixels(character, 0), line, "left of {character}");
    }
    for character in ['─', '┬', '┴', '┼', '├', '└'] {
        assert_eq!(edge_pixels(character, 13), line, "right of {character}");
    }
}

#[test]
fn a_corner_is_closed() {
    let pixels = covered('┌', CELL);
    assert!(pixels[13][6] && pixels[14][7], "the lines meet");
    assert!(!pixels[13][5] && !pixels[12][6], "and end there");
}

#[test]
fn a_single_line_stops_at_the_nearest_stroke_of_a_double_one() {
    let pixels = covered('╟', CELL);
    assert!(pixels[13][4] && pixels[13][8], "both strokes of the double line");
    assert!(!pixels[13][6] && !pixels[13][7], "with the gap between them left open");
    assert!(pixels[13][10], "and the single line on the right");
}

#[test]
fn double_lines_turn_corners_without_crossing() {
    let pixels = covered('╬', CELL);
    assert!(!pixels[13][6], "the middle stays open");
    assert!(pixels[11][4] && pixels[11][8] && pixels[15][4] && pixels[15][8]);
}

#[test]
fn every_box_drawing_and_block_character_has_a_shape() {
    for code_point in 0x2500..=0x259F {
        let character = char::from_u32(code_point).unwrap();
        assert!(shapes(character, CELL).is_some_and(|shapes| !shapes.is_empty()), "{character}");
    }
    assert_eq!(shapes('a', CELL), None);
}

#[test]
fn halves_of_a_cell_meet_even_when_it_has_no_middle_pixel() {
    let cell = SpriteCell { width: 7, height: 15, stroke: 1 };
    let (upper, lower) = (covered('▀', cell), covered('▄', cell));
    let (left, right) = (covered('▌', cell), covered('▐', cell));
    for row in 0..15 {
        for column in 0..7 {
            assert!(upper[row][column] != lower[row][column]);
            assert!(left[row][column] != right[row][column]);
        }
    }
}

#[test]
fn braille_dots_are_spaced_evenly_across_cells() {
    let tops: Vec<i32> = shapes('⡇', CELL)
        .unwrap()
        .into_iter()
        .map(|shape| match shape {
            Shape::Rectangle { top, .. } => top,
            Shape::Outline(_) => panic!("dots are rectangles"),
        })
        .collect();
    assert_eq!(tops.windows(2).map(|pair| pair[1] - pair[0]).collect::<Vec<_>>(), [7, 7, 7]);
    assert_eq!(tops[0] + CELL.height - tops[3], 7);
}
