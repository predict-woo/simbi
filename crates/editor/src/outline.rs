//! The document as a flat list of lines, which is what the view scrolls.

use fdl_core::{
    editor::core::ordered_marker,
    model::{Block, BlockId, BlockKind, Document},
};
use gpui_kit::SharedString;

/// One block as it is drawn: containers are only the frame of their children, and a table is
/// drawn row by row, because it can be much longer than the page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub id: BlockId,
    pub role: Role,
    /// How many lists this line is nested in.
    pub indent: usize,
    pub quotes: usize,
    pub callout: Option<Callout>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Role {
    Paragraph,
    Heading(u8),
    Bullet {
        level: usize,
    },
    Numbered(SharedString),
    Task {
        done: bool,
    },
    Code,
    /// One row of the table that the line has the id of.
    TableRow {
        row: usize,
        is_last: bool,
    },
    /// Text in the header of a table.
    TableHeader,
    Image,
    Divider,
    /// Something this editor has no view for. It keeps its place in the file.
    Other,
}

impl Line {
    /// Whether the bar or box around this line continues from the one above.
    pub fn continues_frame(&self, above: &Line) -> bool {
        let same_callout = matches!((&self.callout, &above.callout), (Some(a), Some(b)) if a.id == b.id);
        same_callout || (self.quotes > 0 && above.quotes > 0)
    }
}

/// The part of a callout's box a line draws.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Callout {
    pub id: BlockId,
    pub first: bool,
    pub last: bool,
}

pub(crate) fn lines(document: &Document) -> Vec<Line> {
    lines_in(&document.blocks)
}

pub(crate) fn lines_in(blocks: &[Block]) -> Vec<Line> {
    let mut out = Vec::with_capacity(blocks.len());
    walk(blocks, &Place::default(), &mut out);
    out
}

#[derive(Clone, Default)]
struct Place {
    indent: usize,
    bullets: usize,
    numbers: usize,
    quotes: usize,
    callout: Option<BlockId>,
}

fn walk(blocks: &[Block], place: &Place, out: &mut Vec<Line>) {
    let mut number = 0;
    for block in blocks {
        number = match block.kind {
            BlockKind::Ordered { seq } => seq.unwrap_or(number + 1),
            _ => 0,
        };
        let mut inside = place.clone();
        match &block.kind {
            BlockKind::Quote => {
                inside.quotes += 1;
                walk(&block.children, &inside, out);
            }
            BlockKind::Callout { .. } => {
                inside.callout = Some(block.id);
                let first = out.len();
                walk(&block.children, &inside, out);
                close_callout(&mut out[first..], block.id);
            }
            BlockKind::Grid | BlockKind::Column { .. } => walk(&block.children, &inside, out),
            kind => {
                let line = |role| Line {
                    id: block.id,
                    role,
                    indent: place.indent,
                    quotes: place.quotes,
                    callout: place.callout.map(|id| Callout { id, first: false, last: false }),
                };
                match kind {
                    BlockKind::Table(table) => {
                        let count = table.rows.len();
                        out.extend((0..count).map(|row| line(Role::TableRow { row, is_last: row + 1 == count })));
                    }
                    _ => out.push(line(role(kind, place, number))),
                }
                inside.indent += 1;
                inside.bullets += usize::from(matches!(kind, BlockKind::Bullet));
                inside.numbers += usize::from(matches!(kind, BlockKind::Ordered { .. }));
                walk(&block.children, &inside, out);
            }
        }
    }
}

fn role(kind: &BlockKind, place: &Place, number: u32) -> Role {
    match kind {
        BlockKind::Text => Role::Paragraph,
        BlockKind::Heading { level, .. } => Role::Heading(*level),
        BlockKind::Bullet => Role::Bullet { level: place.bullets },
        BlockKind::Ordered { .. } => Role::Numbered(ordered_marker(number, place.numbers).into()),
        BlockKind::Todo { done } => Role::Task { done: *done },
        BlockKind::Code { .. } => Role::Code,
        BlockKind::Image { .. } => Role::Image,
        BlockKind::Divider => Role::Divider,
        _ => Role::Other,
    }
}

/// Marks the first and last of the lines that belong to the callout itself.
fn close_callout(lines: &mut [Line], id: BlockId) {
    let mut own = lines.iter_mut().filter_map(|line| line.callout.as_mut()).filter(|callout| callout.id == id);
    if let Some(first) = own.next() {
        first.first = true;
        match own.next_back() {
            Some(last) => last.last = true,
            None => first.last = true,
        }
    }
}

/// The range of `old` to replace, and with which range of `new`, to turn one
/// list of lines into the other.
pub(crate) fn difference(old: &[Line], new: &[Line]) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    (start..old.len() - end, start..new.len() - end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;

    fn outline(text: &str) -> Vec<Line> {
        lines(&Source::new("/notes", false).read(text))
    }

    fn roles(text: &str) -> Vec<(usize, Role)> {
        outline(text).into_iter().map(|line| (line.indent, line.role)).collect()
    }

    #[test]
    fn nested_lists_are_numbered_and_indented() {
        assert_eq!(
            roles("1. one\n    1. inner\n    2. inner\n2. two\n\ntext\n\n- a\n    - b\n"),
            [
                (0, Role::Numbered("1.".into())),
                (1, Role::Numbered("a.".into())),
                (1, Role::Numbered("b.".into())),
                (0, Role::Numbered("2.".into())),
                (0, Role::Paragraph),
                (0, Role::Bullet { level: 0 }),
                (1, Role::Bullet { level: 1 }),
            ]
        );
    }

    #[test]
    fn a_quote_frames_the_lines_inside_it() {
        let lines = outline("> quoted\n>\n> - item\n\nafter\n");
        assert_eq!(lines.iter().map(|line| line.quotes).collect::<Vec<_>>(), [1, 1, 0]);
    }

    #[test]
    fn a_callout_knows_its_first_and_last_line() {
        let lines = outline("> [!tip] Title\n> body\n>\n> more\n");
        let ends: Vec<_> = lines.iter().map(|line| line.callout.as_ref().map(|c| (c.first, c.last))).collect();
        assert_eq!(ends.first(), Some(&Some((true, false))));
        assert_eq!(ends.last(), Some(&Some((false, true))));
    }

    #[test]
    fn a_table_has_a_line_for_every_row() {
        let lines = outline("| a |\n| --- |\n| b |\n| c |\n\nafter\n");
        let rows: Vec<_> = lines.iter().map(|line| line.role.clone()).collect();
        let row = |row, is_last| Role::TableRow { row, is_last };
        assert_eq!(rows, [row(0, false), row(1, false), row(2, true), Role::Paragraph]);
        assert!(lines[0].id == lines[2].id && lines[2].id != lines[3].id);
    }

    #[test]
    fn the_difference_covers_only_what_changed() {
        let mut source = Source::new("/notes", false);
        let old = lines(&source.read("a\n\nb\n\nc\n"));
        let mut new = old.clone();
        new[1].role = Role::Heading(1);
        new.insert(2, Line { id: BlockId(999), ..old[1].clone() });
        assert_eq!(difference(&old, &new), (1..2, 1..3));
        assert_eq!(difference(&old, &old), (3..3, 3..3));
    }
}
