//! A copy of what the engine shows, in the form it is painted.

use std::ops::Range;

use gpui_kit::{Hsla, Rgba, SharedString};
use libghostty_vt::{
    RenderState, Terminal,
    error::Result,
    render::{CellIteration, CellIterator, Colors, CursorVisualStyle, Dirty, RowIterator, Snapshot},
    screen::CellWide,
    style::{RgbColor, StyleColor, Underline},
};

use crate::metrics::CellPosition;

/// How much of its color faint text keeps.
const FAINT_OPACITY: f32 = 0.5;

/// The visible part of the terminal.
#[derive(Debug, Default)]
pub(crate) struct Frame {
    pub rows: Vec<Row>,
    pub background: Hsla,
    pub foreground: Hsla,
    pub cursor: Option<Cursor>,
}

#[derive(Debug, Default)]
pub(crate) struct Row {
    pub cells: Vec<Cell>,
    /// The selected columns.
    pub selected: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    /// One character as a reader sees it, which can be several code points. Empty for a blank cell.
    pub text: SharedString,
    pub span: Span,
    pub foreground: Hsla,
    /// `None` shows the terminal's background.
    pub background: Option<Hsla>,
    pub bold: bool,
    pub italic: bool,
    pub underline: Underline,
    pub underline_color: Hsla,
    pub strikethrough: bool,
    pub overline: bool,
}

/// How many columns a cell's text covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Span {
    One,
    Two,
    /// Covered by the wide character before it, or left empty at the end of a row because one did not fit.
    Covered,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cursor {
    pub column: u16,
    pub row: u16,
    pub span: Span,
    pub shape: CursorShape,
    pub blinking: bool,
    pub color: Hsla,
}

impl Cursor {
    pub fn position(&self) -> CellPosition {
        CellPosition { column: self.column, row: self.row }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CursorShape {
    Block,
    HollowBlock,
    Bar,
    Underline,
}

/// Reads frames out of the engine, only looking at rows that changed.
pub(super) struct FrameReader {
    state: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
    /// Kept to reuse its allocation.
    text: String,
}

impl FrameReader {
    pub fn new() -> Result<Self> {
        Ok(Self {
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            text: String::new(),
        })
    }

    pub fn read(&mut self, terminal: &Terminal<'static, 'static>, frame: &mut Frame) -> Result<()> {
        let snapshot = self.state.update(terminal)?;
        let colors = snapshot.colors()?;
        let columns = usize::from(snapshot.cols()?);
        let dirty = snapshot.dirty()?;
        frame.background = hsla(colors.background);
        frame.foreground = hsla(colors.foreground);
        frame.rows.resize_with(snapshot.rows()?.into(), Row::default);

        let mut rows = self.rows.update(&snapshot)?;
        let mut target = frame.rows.iter_mut();
        while let (Some(row), Some(target)) = (rows.next(), target.next()) {
            let changed = dirty == Dirty::Full || row.dirty()? || target.cells.len() != columns;
            if changed {
                target.cells.clear();
                let mut cells = self.cells.update(row)?;
                while let Some(cell) = cells.next() {
                    target.cells.push(read_cell(cell, &colors, &mut self.text)?);
                }
                row.set_dirty(false)?;
            }
            // A selection changes without the text under it changing.
            target.selected = row
                .selection()?
                .map_or(0..0, |selected| usize::from(selected.start_x)..usize::from(selected.end_x) + 1);
        }
        frame.cursor = read_cursor(&snapshot, &colors, &frame.rows)?;
        snapshot.set_dirty(Dirty::Clean)
    }
}

fn read_cell(cell: &CellIteration<'_, '_>, colors: &Colors, text: &mut String) -> Result<Cell> {
    let raw = cell.raw_cell()?;
    let span = match raw.wide()? {
        CellWide::Narrow => Span::One,
        CellWide::Wide => Span::Two,
        CellWide::SpacerTail | CellWide::SpacerHead => Span::Covered,
    };
    text.clear();
    if raw.has_text()? {
        cell.graphemes_utf8(text)?;
    }
    let mut foreground = hsla(colors.foreground);
    let mut background = cell.bg_color()?.map(hsla);
    if !raw.has_styling()? {
        return Ok(Cell { background, ..Cell::plain(text, span, foreground) });
    }

    let style = cell.style()?;
    if let Some(color) = cell.fg_color()? {
        foreground = hsla(color);
    }
    if style.inverse {
        (foreground, background) = (background.unwrap_or(hsla(colors.background)), Some(foreground));
    }
    if style.faint {
        foreground = foreground.opacity(FAINT_OPACITY);
    }
    if style.invisible {
        text.clear();
    }
    let underline_color = match style.underline_color {
        StyleColor::None => foreground,
        StyleColor::Palette(index) => hsla(colors.palette[usize::from(index.0)]),
        StyleColor::Rgb(color) => hsla(color),
    };
    Ok(Cell {
        background,
        bold: style.bold,
        italic: style.italic,
        underline: style.underline,
        underline_color,
        strikethrough: style.strikethrough,
        overline: style.overline,
        ..Cell::plain(text, span, foreground)
    })
}

impl Cell {
    fn plain(text: &str, span: Span, foreground: Hsla) -> Self {
        Self {
            text: if text == " " { SharedString::default() } else { text.into() },
            span,
            foreground,
            background: None,
            bold: false,
            italic: false,
            underline: Underline::None,
            underline_color: foreground,
            strikethrough: false,
            overline: false,
        }
    }
}

fn read_cursor(snapshot: &Snapshot<'_, '_>, colors: &Colors, rows: &[Row]) -> Result<Option<Cursor>> {
    let Some(position) = snapshot.cursor_viewport()?.filter(|_| snapshot.cursor_visible().unwrap_or(true)) else {
        return Ok(None);
    };
    let column = position.x - u16::from(position.at_wide_tail);
    let covered = rows.get(usize::from(position.y)).and_then(|row| row.cells.get(usize::from(column)));
    Ok(Some(Cursor {
        column,
        row: position.y,
        span: covered.map_or(Span::One, |cell| cell.span),
        shape: match snapshot.cursor_visual_style()? {
            CursorVisualStyle::Bar => CursorShape::Bar,
            CursorVisualStyle::Underline => CursorShape::Underline,
            CursorVisualStyle::BlockHollow => CursorShape::HollowBlock,
            // The engine may add shapes, and a block is what every terminal starts with.
            _ => CursorShape::Block,
        },
        blinking: snapshot.cursor_blinking()?,
        color: hsla(colors.cursor.unwrap_or(colors.foreground)),
    }))
}

fn hsla(color: RgbColor) -> Hsla {
    let channel = |value: u8| f32::from(value) / 255.;
    Rgba { r: channel(color.r), g: channel(color.g), b: channel(color.b), a: 1. }.into()
}

#[cfg(test)]
impl Frame {
    /// The visible text, a line per row, without trailing blanks.
    pub fn text(&self) -> String {
        let line = |row: &Row| {
            let cells = row.cells.iter().filter(|cell| cell.span != Span::Covered);
            let line: String = cells.map(|cell| if cell.text.is_empty() { " " } else { cell.text.as_ref() }).collect();
            line.trim_end().to_owned()
        };
        let lines: Vec<String> = self.rows.iter().map(line).collect();
        lines.join("\n").trim_end().to_owned()
    }
}
