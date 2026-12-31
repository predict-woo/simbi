//! Moving the caret, and selecting on the way.

use fdl_core::{
    editor::{
        core::{Pos, Selection, Unit, next_grapheme, next_word, prev_grapheme, prev_word},
        table_ops::{CellSel, CellSelKind},
    },
    model::BlockId,
};
use gpui_kit::*;

use super::Editor;
use crate::text::CaretStop;

/// One step of the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Motion {
    Character(Direction),
    Word(Direction),
    Row(Direction),
    RowEdge(Direction),
    Page(Direction),
    Document(Direction),
}

impl Motion {
    pub fn direction(self) -> Direction {
        match self {
            Self::Character(direction)
            | Self::Word(direction)
            | Self::Row(direction)
            | Self::RowEdge(direction)
            | Self::Page(direction)
            | Self::Document(direction) => direction,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Back,
    Forward,
}

use Direction::{Back, Forward};

impl Editor {
    /// Moves the caret, or with `extend` the end of the selection.
    pub(super) fn move_caret(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        let goal_x = self.goal_x.or_else(|| Some(self.caret_bounds()?.left()));
        let selection = self.core.sel;
        let target = match motion {
            // Without extending, an arrow first drops the selection, to the side it points at.
            Motion::Character(direction) if !extend && !selection.is_collapsed() => {
                let (start, end) = self.core.ordered();
                Some((if direction == Back { start } else { end }, false))
            }
            Motion::Character(direction) => self.beside(direction, false),
            Motion::Word(direction) => self.beside(direction, true),
            Motion::Row(direction) => self.vertically(direction, goal_x),
            Motion::RowEdge(direction) => Some(self.row_edge(direction)),
            Motion::Page(direction) => self.page(direction, goal_x),
            Motion::Document(direction) => self.document_edge(direction).map(|pos| (pos, false)),
        };
        let Some((pos, at_row_end)) = target else { return };
        self.place_caret(pos, at_row_end, extend, cx);
        if matches!(motion, Motion::Row(_) | Motion::Page(_)) {
            self.goal_x = goal_x;
        }
    }

    pub(super) fn place_caret(&mut self, pos: Pos, at_row_end: bool, extend: bool, cx: &mut Context<Self>) {
        self.core.pending_marks = None;
        self.core.cell_sel = None;
        self.core.block_sel = None;
        self.core.break_coalescing();
        if extend {
            self.extend_to(pos);
        } else {
            self.core.sel = Selection::caret(pos);
        }
        self.caret_moved(cx);
        self.caret_at_row_end = at_row_end;
    }

    /// Moves the end of the selection. A table's cells select as cells, and a
    /// selection that starts outside a table takes the table as a whole.
    fn extend_to(&mut self, pos: Pos) {
        let anchor = self.core.sel.anchor;
        match (self.core.cell_of(anchor.block), self.core.cell_of(pos.block)) {
            (Some((table, row, column)), Some((other, to_row, to_column))) if table == other => {
                if (row, column) == (to_row, to_column) {
                    self.core.sel.head = pos;
                } else {
                    let kind = CellSelKind::Range;
                    self.core.select_cells(CellSel { table, anchor: (row, column), head: (to_row, to_column), kind });
                }
            }
            (Some(_), _) => {}
            (None, Some((table, _, _))) => {
                if let Some(pos) = self.past_table(table, anchor.block) {
                    self.core.sel.head = pos;
                }
            }
            (None, None) => self.core.sel.head = pos,
        }
    }

    /// The first place on the far side of a table, seen from `anchor`.
    fn past_table(&self, table: BlockId, anchor: BlockId) -> Option<Pos> {
        let units = self.units();
        let anchor = units.iter().position(|unit| unit.id == anchor)?;
        let mut cells = units.iter().enumerate().filter(|(_, unit)| unit.scope == Some(table)).map(|(i, _)| i);
        let first = cells.next()?;
        if first > anchor {
            let after = units.get(cells.next_back().unwrap_or(first) + 1)?;
            Some(Pos::new(after.id, 0))
        } else {
            let before = units.get(first.checked_sub(1)?)?;
            Some(Pos::new(before.id, self.core.len_of(before.id)))
        }
    }

    fn neighbor(&self, block: BlockId, direction: Direction) -> Option<Unit> {
        let units = self.units();
        let at = units.iter().position(|unit| unit.id == block)?;
        match direction {
            Back => units.get(at.checked_sub(1)?).copied(),
            Forward => units.get(at + 1).copied(),
        }
    }

    fn beside(&self, direction: Direction, by_word: bool) -> Option<(Pos, bool)> {
        let Pos { block, offset } = self.core.sel.head;
        let text = self.text_of(block);
        let within = match direction {
            Back if offset > 0 => {
                let wraps_here = self.layouts.borrow().get(&block).is_some_and(|layout| layout.continues_row(offset));
                if !by_word && wraps_here && !self.caret_at_row_end {
                    return Some((Pos::new(block, offset), true));
                }
                Some(if by_word { prev_word(text, offset) } else { prev_grapheme(text, offset) })
            }
            Forward if offset < text.len() => {
                if !by_word && self.caret_at_row_end {
                    return Some((Pos::new(block, offset), false));
                }
                Some(if by_word { next_word(text, offset) } else { next_grapheme(text, offset) })
            }
            _ => None,
        };
        if let Some(offset) = within {
            return Some((Pos::new(block, offset), false));
        }
        let next = self.neighbor(block, direction)?;
        let offset = if direction == Back { self.core.len_of(next.id) } else { 0 };
        Some((Pos::new(next.id, offset), false))
    }

    fn vertically(&self, direction: Direction, goal_x: Option<Pixels>) -> Option<(Pos, bool)> {
        let Pos { block, .. } = self.core.sel.head;
        let layouts = self.layouts.borrow();
        let stop_in = |block: BlockId, row: usize| {
            let layout = layouts.get(&block)?;
            let CaretStop { offset, at_row_end } = layout.stop_in_row(row, goal_x?);
            Some((Pos::new(block, offset), at_row_end))
        };
        if let Some(layout) = layouts.get(&block) {
            let row = layout.row_of(self.caret_stop());
            let next = if direction == Back {
                row.checked_sub(1)
            } else {
                Some(row + 1).filter(|row| *row < layout.row_count())
            };
            if let Some(row) = next {
                return stop_in(block, row);
            }
        }
        // Out of the block: up and down in a table keep to the column.
        let units = self.units();
        let at = units.iter().position(|unit| unit.id == block)?;
        let next = match (self.core.cell_vertical(&units, at, direction == Forward), direction) {
            (Some(next), _) => next,
            (None, Back) => at.checked_sub(1),
            (None, Forward) => Some(at + 1),
        };
        let Some(next) = next.and_then(|at| units.get(at)) else {
            // Past the first or last line there is still its start or end.
            let offset = if direction == Back { 0 } else { self.core.len_of(block) };
            return Some((Pos::new(block, offset), false));
        };
        let row = match direction {
            Back => layouts.get(&next.id).map_or(0, |layout| layout.row_count().saturating_sub(1)),
            Forward => 0,
        };
        Some(stop_in(next.id, row).unwrap_or((Pos::new(next.id, 0), false)))
    }

    fn row_edge(&self, direction: Direction) -> (Pos, bool) {
        let Pos { block, .. } = self.core.sel.head;
        let stop = match self.layouts.borrow().get(&block) {
            Some(layout) => {
                let (start, end) = layout.row_edges(layout.row_of(self.caret_stop()));
                if direction == Back { start } else { end }
            }
            None => {
                CaretStop { offset: if direction == Back { 0 } else { self.core.len_of(block) }, at_row_end: false }
            }
        };
        (Pos::new(block, stop.offset), stop.at_row_end)
    }

    fn page(&self, direction: Direction, goal_x: Option<Pixels>) -> Option<(Pos, bool)> {
        let caret = self.caret_bounds()?;
        // A little of the old page stays in view.
        let distance = self.list.viewport_bounds().size.height * 0.85;
        self.list.scroll_by(if direction == Back { -distance } else { distance });
        self.position_at(point(goal_x?, caret.center().y))
    }

    fn document_edge(&self, direction: Direction) -> Option<Pos> {
        let units = self.units();
        match direction {
            Back => units.first().map(|unit| Pos::new(unit.id, 0)),
            Forward => units.last().map(|unit| Pos::new(unit.id, self.core.len_of(unit.id))),
        }
    }
}
