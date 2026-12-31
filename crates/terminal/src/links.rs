//! Links in the terminal's text: those a program marks as such (OSC 8), and addresses written out in full.

use std::ops::Range;

use libghostty_vt::{
    Error, Terminal,
    error::Result,
    screen::{CellWide, GridRef},
    terminal::{Point, PointCoordinate, PointSpace},
};
use linkify::{LinkFinder, LinkKind};

use crate::{metrics::CellPosition, screen::viewport_point};

/// How many rows one wrapped line is searched over in each direction. Beyond it, output is one enormous line and not
/// something with a link worth finding.
const WRAPPED_ROWS: u32 = 32;

/// Enough for most addresses; longer ones are read again into a buffer of their size.
const USUAL_ADDRESS_BYTES: usize = 512;

/// A link and the cells it covers, from `start` to `end` in reading order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Link {
    pub address: String,
    start: LinkCell,
    end: LinkCell,
}

/// Rows count from the top of the visible grid. A link can begin above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct LinkCell {
    row: i64,
    column: u16,
}

impl Link {
    /// The columns of a visible row that belong to the link.
    pub fn columns(&self, row: u16, columns: u16) -> Range<u16> {
        let row = i64::from(row);
        if !(self.start.row..=self.end.row).contains(&row) {
            return 0..0;
        }
        let start = if row == self.start.row { self.start.column } else { 0 };
        let end = if row == self.end.row { self.end.column + 1 } else { columns };
        start..end
    }
}

/// One character of a line, with where it is and where it starts in the line's text.
struct Character {
    cell: PointCoordinate,
    offset: usize,
}

/// The link shown in a visible cell.
pub(crate) fn link_at(terminal: &Terminal<'_, '_>, cell: CellPosition) -> Result<Option<Link>> {
    let under_pointer = terminal.grid_ref(viewport_point(cell))?;
    let Some(position) = terminal.point_from_grid_ref(&under_pointer, PointSpace::Screen)? else {
        return Ok(None);
    };
    let marked = marked_address(&under_pointer)?;
    let (text, characters) = read_line(terminal, position)?;
    // A wide character is found by its first cell, wherever in it the pointer is.
    let Some(index) = characters.iter().rposition(|c| (c.cell.y, c.cell.x) <= (position.y, position.x)) else {
        return Ok(None);
    };

    let (address, covered) = if let Some(address) = marked {
        let belongs = |character: &Character| {
            let cell = terminal.grid_ref(Point::Screen(character.cell))?;
            Ok(marked_address(&cell)?.as_ref() == Some(&address))
        };
        let covered = grow(&characters, index, belongs)?;
        (address, covered)
    } else {
        let offset = characters[index].offset;
        let mut finder = LinkFinder::new();
        finder.kinds(&[LinkKind::Url]);
        let Some(link) = finder.links(&text).find(|link| (link.start()..link.end()).contains(&offset)) else {
            return Ok(None);
        };
        let at = |offset| characters.partition_point(|character| character.offset < offset);
        (link.as_str().to_owned(), at(link.start())..at(link.end()))
    };

    let top = i64::from(position.y) - i64::from(cell.row);
    let visible = |character: &Character| LinkCell { row: i64::from(character.cell.y) - top, column: character.cell.x };
    Ok(Some(Link { address, start: visible(&characters[covered.start]), end: visible(&characters[covered.end - 1]) }))
}

/// The run of characters around `index` for which `belongs` holds.
fn grow(characters: &[Character], index: usize, belongs: impl Fn(&Character) -> Result<bool>) -> Result<Range<usize>> {
    let mut covered = index..index + 1;
    while covered.start > 0 && belongs(&characters[covered.start - 1])? {
        covered.start -= 1;
    }
    while covered.end < characters.len() && belongs(&characters[covered.end])? {
        covered.end += 1;
    }
    Ok(covered)
}

fn marked_address(cell: &GridRef<'_>) -> Result<Option<String>> {
    if !cell.cell()?.has_hyperlink()? {
        return Ok(None);
    }
    let mut buffer = vec![0; USUAL_ADDRESS_BYTES];
    let length = match cell.hyperlink_uri(&mut buffer) {
        Err(Error::OutOfSpace { required }) => {
            buffer.resize(required, 0);
            cell.hyperlink_uri(&mut buffer)?
        }
        result => result?,
    };
    buffer.truncate(length);
    Ok(String::from_utf8(buffer).ok().filter(|address| !address.is_empty()))
}

/// The line that `position` is on, over all the rows it was wrapped to.
fn read_line(terminal: &Terminal<'_, '_>, position: PointCoordinate) -> Result<(String, Vec<Character>)> {
    let row = |y| terminal.grid_ref(Point::Screen(PointCoordinate { x: 0, y }))?.row();
    let mut first = position.y;
    while first > position.y.saturating_sub(WRAPPED_ROWS) && row(first)?.is_wrap_continuation()? {
        first -= 1;
    }
    let mut last = position.y;
    while last < position.y + WRAPPED_ROWS && row(last)?.is_wrapped()? {
        last += 1;
    }

    let mut text = String::new();
    let mut characters = Vec::new();
    let mut code_points = ['\0'; 16];
    for y in first..=last {
        for x in 0..terminal.cols()? {
            let position = PointCoordinate { x, y };
            let cell = terminal.grid_ref(Point::Screen(position))?;
            if matches!(cell.cell()?.wide()?, CellWide::SpacerTail | CellWide::SpacerHead) {
                continue;
            }
            characters.push(Character { cell: position, offset: text.len() });
            match cell.graphemes(&mut code_points) {
                Ok(length) if length > 0 => text.extend(&code_points[..length]),
                // An absurdly long cluster is not part of an address either.
                Ok(_) | Err(Error::OutOfSpace { .. }) => text.push(' '),
                Err(error) => return Err(error),
            }
        }
    }
    Ok((text, characters))
}

#[cfg(test)]
mod tests {
    use libghostty_vt::TerminalOptions;

    use super::*;

    fn terminal(output: &str) -> Terminal<'static, 'static> {
        let mut terminal = Terminal::new(TerminalOptions { cols: 20, rows: 5, max_scrollback: 100 }).unwrap();
        terminal.vt_write(output.as_bytes());
        terminal
    }

    fn link(terminal: &Terminal<'_, '_>, column: u16, row: u16) -> Option<Link> {
        link_at(terminal, CellPosition { column, row }).unwrap()
    }

    #[test]
    fn an_address_is_found_without_the_punctuation_around_it() {
        let terminal = terminal("(see http://a.io/b).");
        let link = link(&terminal, 8, 0).unwrap();
        assert_eq!(link.address, "http://a.io/b");
        assert_eq!(link.columns(0, 20), 5..18);
        assert_eq!(link.columns(1, 20), 0..0);
        assert_eq!(super::link_at(&terminal, CellPosition { column: 2, row: 0 }).unwrap(), None);
    }

    #[test]
    fn an_address_wrapped_over_rows_is_one_link() {
        let terminal = terminal("go https://example.com/a/long/path now");
        let link = link(&terminal, 3, 1).unwrap();
        assert_eq!(link.address, "https://example.com/a/long/path");
        assert_eq!(link.columns(0, 20), 3..20);
        assert_eq!(link.columns(1, 20), 0..14);
    }

    #[test]
    fn a_wide_character_before_an_address_does_not_shift_it() {
        let terminal = terminal("日本 http://a.io");
        let link = link(&terminal, 5, 0).unwrap();
        assert_eq!(link.address, "http://a.io");
        assert_eq!(link.columns(0, 20), 5..16);
    }

    #[test]
    fn marked_text_links_to_its_hidden_address() {
        let terminal = terminal("a \x1b]8;;https://example.com/x\x1b\\click here\x1b]8;;\x1b\\ b");
        let link = link(&terminal, 6, 0).unwrap();
        assert_eq!(link.address, "https://example.com/x");
        assert_eq!(link.columns(0, 20), 2..12);
        assert_eq!(super::link_at(&terminal, CellPosition { column: 13, row: 0 }).unwrap(), None);
    }
}
