//! The editor's answer to each action.

use fdl_core::{
    editor::core::{Core, Pos, Selection},
    model::{BlockId, BlockKind},
};
use gpui_kit::{
    component::input::{Redo, SelectAll, Undo},
    *,
};

use super::{
    Editor,
    movement::{Direction, Motion},
};
use crate::actions::*;

impl Editor {
    pub(super) fn on_move(&mut self, action: &MoveCaret, _: &mut Window, cx: &mut Context<Self>) {
        if let (Some(menu), Motion::Row(direction), false) = (&mut self.insert_menu, action.motion, action.extend) {
            menu.step(direction);
            return cx.notify();
        }
        self.move_caret(action.motion, action.extend, cx);
    }

    pub(super) fn on_delete(&mut self, DeleteTo(motion): &DeleteTo, _: &mut Window, cx: &mut Context<Self>) {
        let motion = *motion;
        if self.core.sel.is_collapsed()
            && self.core.cell_sel.is_none()
            && !matches!(motion, Motion::Character(_))
            && !self.read_only
        {
            let block = self.core.sel.head.block;
            self.move_caret(motion, true, cx);
            if self.core.sel.is_collapsed() || self.core.sel.head.block != block {
                // Nothing left on this side of the block: join it with its neighbor.
                self.core.sel = Selection::caret(self.core.sel.anchor);
            }
        }
        self.write(cx, |core| match motion.direction() {
            Direction::Back => core.backspace(),
            Direction::Forward => core.delete_forward(),
        });
    }

    pub(super) fn on_newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        if self.accept_insert_menu(window, cx) {
            return;
        }
        let mut equation = None;
        self.edit(cx, |core| {
            equation = core.markdown_display_equation();
            if equation.is_none() && !core.markdown_enter_shortcut() {
                core.enter();
            }
        });
        if let Some(equation) = equation {
            self.edit_equation(equation, window, cx);
        }
    }

    pub(super) fn on_soft_newline(&mut self, _: &SoftNewline, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |core| core.insert_text("\n"));
    }

    pub(super) fn on_indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        if self.accept_insert_menu(window, cx) {
            return;
        }
        self.edit(cx, |core| {
            if !core.cell_step(true) {
                core.indent();
            }
        });
    }

    pub(super) fn on_outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |core| {
            if !core.cell_step(false) {
                core.outdent();
            }
        });
    }

    pub(super) fn on_cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        if self.insert_menu.take().is_none() {
            if self.core.sel.is_collapsed() && self.core.cell_sel.is_none() {
                return cx.propagate();
            }
            self.core.cell_sel = None;
            self.core.block_sel = None;
            self.core.sel = Selection::caret(self.core.sel.head);
            self.caret_moved(cx);
        }
        cx.notify();
    }

    pub(super) fn on_select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let units = self.units();
        let (Some(first), Some(last)) = (units.first(), units.last()) else { return };
        // In a table, the cell comes before everything.
        let caret = self.core.sel.head.block;
        let in_table = units.iter().any(|unit| unit.id == caret && unit.scope.is_some());
        let whole = |start: BlockId, end: BlockId, core: &Core| Selection {
            anchor: Pos::new(start, 0),
            head: Pos::new(end, core.len_of(end)),
        };
        let cell = whole(caret, caret, &self.core);
        self.core.sel = if in_table && self.core.sel != cell { cell } else { whole(first.id, last.id, &self.core) };
        self.core.cell_sel = None;
        self.caret_moved(cx);
        // The text stays where the person was reading it.
        self.reveal_caret = false;
    }

    pub(super) fn on_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |core| {
            core.undo();
        });
    }

    pub(super) fn on_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.edit(cx, |core| {
            core.redo();
        });
    }

    pub(super) fn on_toggle_format(&mut self, format: &ToggleFormat, _: &mut Window, cx: &mut Context<Self>) {
        let mark = format.mark();
        self.edit(cx, |core| core.toggle_mark(mark.is_on, mark.set));
    }

    pub(super) fn on_turn_into(&mut self, into: &TurnInto, _: &mut Window, cx: &mut Context<Self>) {
        let blocks = self.core.selected_blocks();
        self.edit(cx, |core| core.toggle_turn_into(&blocks, into.kind()));
    }

    pub(super) fn on_toggle_task(&mut self, _: &ToggleTask, _: &mut Window, cx: &mut Context<Self>) {
        let block = self.core.sel.head.block;
        if matches!(self.core.kind_of(block), Some(BlockKind::Todo { .. })) {
            self.edit(cx, |core| core.toggle_todo(block));
        }
    }

    pub(super) fn on_move_block_up(&mut self, _: &MoveBlockUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_block(Direction::Back, cx);
    }

    pub(super) fn on_move_block_down(&mut self, _: &MoveBlockDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_block(Direction::Forward, cx);
    }

    /// Trades places with the block above or below on the same level.
    fn move_block(&mut self, direction: Direction, cx: &mut Context<Self>) {
        let block = self.core.cell_of(self.core.sel.head.block).map_or(self.core.sel.head.block, |(table, _, _)| table);
        let siblings = self.core.parent_of(block).map_or(&self.core.doc.blocks, |parent| &parent.children);
        let Some(at) = siblings.iter().position(|sibling| sibling.id == block) else { return };
        let target = match direction {
            Direction::Back => at.checked_sub(1).and_then(|at| siblings.get(at)),
            Direction::Forward => siblings.get(at + 1),
        };
        let Some(target) = target.map(|block| block.id) else { return };
        let selection = self.core.sel;
        self.edit(cx, |core| {
            core.move_block(block, target, direction == Direction::Forward);
            core.sel = selection;
        });
    }
}
