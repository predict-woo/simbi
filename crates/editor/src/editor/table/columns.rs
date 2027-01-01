//! How much room the columns of a table need.

use std::collections::HashMap;

use fdl_core::model::Table;
use gpui_kit::*;
use unicode_linebreak::linebreaks;

use crate::text::TextStyle;

/// The space on either side of a cell's text.
pub(super) const CELL_INSET: Pixels = px(12.);
/// A longer word, such as a web address, is cut in the middle.
const LONGEST_WORD: f32 = 240.;
/// Text that is longer than this wraps before it takes room from other columns.
const LONGEST_LINE: f32 = 360.;
/// An empty column can still be clicked.
const SHORTEST: f32 = 40.;

/// The widths between which a column can be, with the space around the text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Column {
    /// Its widest word fits.
    pub word: Pixels,
    /// Its longest line fits.
    pub line: Pixels,
}

/// The columns of `table` if all of it were set in `style`.
pub(super) fn measure(table: &Table, style: &TextStyle, window: &Window) -> Vec<Column> {
    let text_system = window.text_system();
    let font = text_system.resolve_font(&style.font);
    let mut widths = HashMap::new();
    // Shaping the texts would be exact, but takes too long for a large table.
    columns(table, |character| {
        *widths.entry(character).or_insert_with(|| text_system.layout_width(font, style.size, character).into())
    })
}

fn columns(table: &Table, mut width_of: impl FnMut(char) -> f32) -> Vec<Column> {
    let mut widths = vec![(SHORTEST, SHORTEST); table.ncols()];
    for row in &table.rows {
        for (cell, (word, line)) in row.iter().zip(&mut widths) {
            for block in &cell.blocks {
                for text in block.text.text.lines() {
                    let (widest, whole) = widths_in(text, &mut width_of);
                    *word = word.max(widest.min(LONGEST_WORD));
                    *line = line.max(whole.min(LONGEST_LINE));
                }
            }
        }
    }
    // The border between two cells, and what rounding takes.
    let room = CELL_INSET * 2. + px(2.);
    widths
        .into_iter()
        .map(|(word, line)| Column { word: px(word).ceil() + room, line: px(line).ceil() + room })
        .collect()
}

/// The width of the widest part of `text` that doesn't wrap, and of all of it.
fn widths_in(text: &str, width_of: &mut impl FnMut(char) -> f32) -> (f32, f32) {
    let (mut widest, mut whole) = (0_f32, 0.);
    let mut start = 0;
    for (end, _) in linebreaks(text) {
        let part = &text[start..end];
        let word = part.trim_end();
        let visible: f32 = word.chars().map(&mut *width_of).sum();
        let space: f32 = part[word.len()..].chars().map(&mut *width_of).sum();
        widest = widest.max(visible);
        whole += visible + space;
        start = end;
    }
    (widest, whole)
}

#[cfg(test)]
mod tests {
    use fdl_core::model::BlockKind;
    use gpui_kit::{Pixels, px};

    use super::{CELL_INSET, columns};
    use crate::source::Source;

    /// The widths of the texts in a table where every character is ten points wide.
    fn widths(markdown: &str) -> Vec<(f32, f32)> {
        let document = Source::new("/notes", false).read(markdown);
        let BlockKind::Table(table) = &document.blocks[0].kind else { panic!("not a table") };
        let text = |width: Pixels| f32::from(width - CELL_INSET * 2. - px(2.));
        columns(table, |_| 10.).into_iter().map(|column| (text(column.word), text(column.line))).collect()
    }

    #[test]
    fn a_column_has_room_for_its_widest_word() {
        assert_eq!(widths("| Number | Who |\n| --- | --- |\n| 1 | the night shift |\n"), [(60., 60.), (50., 150.)]);
    }

    #[test]
    fn very_long_text_does_not_push_the_other_columns_away() {
        let address = "a".repeat(100);
        assert_eq!(widths(&format!("| {address} | |\n| --- | --- |\n")), [(240., 360.), (40., 40.)]);
    }
}
