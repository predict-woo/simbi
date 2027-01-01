//! Keys that change the text: deleting, new lines, indenting, moving blocks, undo.

use crate::editor::core::{Pos, Selection, TITLE};
use crate::editor::slash::ListKey;
use crate::editor::view::Editor;
use crate::model::{BlockId, BlockKind, RichText};
use fdl_core::editor::json::{JsonFormat, JsonFormatError};
use gpui::*;

impl Editor {
    pub(super) fn on_backspace(
        &mut self,
        _: &crate::editor::keymap::Backspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_hidden = true;
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text
        self.marked = None;
        if !self.core.extra.is_empty() && self.multi_allowed() {
            self.core.multi_delete(crate::editor::core::prev_grapheme);
            return self.changed(window, cx);
        }
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.cell_sel.is_some() {
            self.core.table_clear_cells();
        } else if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            self.sync_typing();
            if !self.core.unpair_backspace() {
                self.core.backspace();
            }
            self.vim.note_inserted_key(fdl_core::editor::vim::InsertKey::Backspace);
        }
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    pub(super) fn on_delete(&mut self, _: &crate::editor::keymap::Delete, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text
        self.marked = None;
        if !self.core.extra.is_empty() && self.multi_allowed() {
            self.core.multi_delete(crate::editor::core::next_grapheme);
            return self.changed(window, cx);
        }
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.cell_sel.is_some() {
            self.core.table_clear_cells();
        } else if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            self.core.delete_forward();
        }
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    pub(super) fn on_delete_word_back(
        &mut self,
        _: &crate::editor::keymap::DeleteWordBack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text
        self.marked = None;
        if !self.core.extra.is_empty() && self.multi_allowed() {
            self.core.multi_delete(crate::editor::core::prev_word);
            return self.changed(window, cx);
        }
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            self.core.backspace_to_title = true;
            self.core.delete_word_back();
        }
        self.changed(window, cx);
    }

    pub(super) fn on_delete_word_forward(
        &mut self,
        _: &crate::editor::keymap::DeleteWordForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text
        self.marked = None;
        if !self.core.extra.is_empty() && self.multi_allowed() {
            self.core.multi_delete(crate::editor::core::next_word);
            return self.changed(window, cx);
        }
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else if self.core.sel.is_collapsed() {
            let h = self.core.sel.head;
            let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            if h.offset < text.len() {
                let e = crate::editor::core::next_word(&text, h.offset);
                self.core.sel = Selection { anchor: h, head: Pos::new(h.block, e) };
                self.core.delete_selection();
            } else {
                self.core.delete_forward();
            }
        } else {
            self.core.delete_selection();
        }
        self.changed(window, cx);
    }

    pub(super) fn on_delete_to_line_start(
        &mut self,
        _: &crate::editor::keymap::DeleteToLineStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        // a key's edit ends a composition: its range would outlive the text
        self.marked = None;
        if !self.core.extra.is_empty() && self.multi_allowed() {
            self.core.multi_delete(|s, i| s[..i].rfind('\n').map_or(0, |n| n + 1));
            return self.changed(window, cx);
        }
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            self.core.backspace_to_title = true;
            self.core.delete_to_start();
        }
        self.changed(window, cx);
    }

    /// The rest of the line, or at its end the break after it.
    pub(super) fn on_delete_to_line_end(
        &mut self,
        _: &crate::editor::keymap::DeleteToLineEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) {
            return;
        }
        self.marked = None;
        let line_end = |text: &str, at: usize| text[at..].find('\n').map_or(text.len(), |n| at + n);
        if !self.core.extra.is_empty() && self.multi_allowed() {
            self.core.multi_delete(line_end);
            return self.changed(window, cx);
        }
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        let caret = self.core.sel.head;
        if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else {
            let end = self.core.text_of(caret.block).map_or(0, |text| line_end(&text.text, caret.offset));
            if self.core.sel.is_collapsed() && end > caret.offset {
                self.core.sel.head.offset = end;
            }
            self.core.delete_forward();
        }
        self.changed(window, cx);
    }

    pub(super) fn on_enter(&mut self, _: &crate::editor::keymap::Enter, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        self.pointer_hidden = true;
        if !self.guard(window, cx) || self.list_menu_key(ListKey::Enter, window, cx) {
            return;
        }
        if self.cropping() {
            return self.save_crop(true, window, cx);
        }
        if self.core.in_block_mode() {
            self.core.enter_from_block_sel();
        } else if self.core.is_code(self.core.sel.head.block) && self.core.sel.is_collapsed() {
            // Newline keeps the current line's indentation.
            let h = self.core.sel.head;
            let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            let line_start = text[..h.offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let indent: String = text[line_start..h.offset].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            self.core.break_coalescing();
            self.core.insert_text(&format!("\n{indent}"));
            self.vim.note_inserted_text(&format!("\n{indent}"));
            self.core.break_coalescing();
        } else {
            self.sync_typing();
            if let Some(p) = self.core.markdown_display_equation() {
                self.vim.note_inserted_key(fdl_core::editor::vim::InsertKey::Enter);
                self.changed(window, cx);
                return self.open_equation_editor(p, window, cx);
            }
            if !self.core.markdown_enter_shortcut() {
                self.core.enter();
            }
            self.vim.note_inserted_key(fdl_core::editor::vim::InsertKey::Enter);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_soft_break(
        &mut self,
        _: &crate::editor::keymap::SoftBreak,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.extra.clear();
        if !self.guard(window, cx) || self.core.in_block_mode() || self.core.sel.head.block == TITLE {
            return;
        }
        self.core.break_coalescing();
        self.core.insert_text("\n");
        self.core.break_coalescing();
        self.changed(window, cx);
    }

    pub(super) fn on_tab(&mut self, _: &crate::editor::keymap::Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        if !self.guard(window, cx) {
            return;
        }
        if !self.core.in_block_mode() && self.core.is_code(self.core.sel.head.block) {
            self.sync_typing();
            let unit = self.core.typing.indent();
            self.core.insert_text(unit);
        } else if self.core.in_block_mode() || !self.core.cell_step(true) {
            self.core.indent();
        }
        self.changed(window, cx);
    }

    pub(super) fn on_shift_tab(
        &mut self,
        _: &crate::editor::keymap::ShiftTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.extra.clear();
        if !self.guard(window, cx) {
            return;
        }
        if !self.core.in_block_mode() && self.core.is_code(self.core.sel.head.block) {
            // Remove a leading tab or up to a level of spaces (the code indent preference) of the current line.
            self.sync_typing();
            let w = if self.core.typing.code_indent == 2 { 2 } else { 4 };
            let h = self.core.sel.head;
            let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
            let ls = text[..h.offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let n = if text[ls..].starts_with('\t') {
                1
            } else {
                text[ls..].chars().take(w).take_while(|c| *c == ' ').count()
            };
            if n > 0 {
                self.core.checkpoint(crate::editor::core::EditKind::Other);
                self.core.text_mut(h.block).unwrap().replace(ls..ls + n, &RichText::default());
                self.core.sel = Selection::caret(Pos::new(h.block, h.offset.saturating_sub(n).max(ls)));
            }
        } else if self.core.in_block_mode() || !self.core.cell_step(false) {
            self.core.outdent();
        }
        self.changed(window, cx);
    }

    pub(super) fn on_escape(&mut self, _: &crate::editor::keymap::Escape, window: &mut Window, cx: &mut Context<Self>) {
        if !self.core.extra.is_empty() && self.focus.is_focused(window) {
            self.core.extra.clear();
            self.multi_drag = None;
            return self.changed(window, cx);
        }
        if self.menu_holds_keys() && self.focus.is_focused(window) {
            self.menu = None;
            return cx.notify();
        }
        if !self.guard(window, cx) {
            return;
        }
        if self.cropping() {
            return self.cancel_crop(cx);
        }
        if self.drop_brush(cx) {
            return;
        }
        if self.mention.is_some() {
            self.mention = None;
        } else if self.slash.is_some() || self.menu.is_some() {
            self.slash = None;
            self.menu = None;
        } else if self.find.is_some() {
            return self.close_find(window, cx);
        } else if self.read_only {
            // Nothing to select blocks for.
            self.core.sel = Selection::caret(self.core.sel.head);
        } else if self.core.cell_sel.is_some() {
            self.core.cell_sel = None;
        } else if self.core.in_block_mode() {
            self.core.clear_block_sel();
        } else if self.vim_enabled() {
            // Vim: Esc goes back to Normal, never into a block selection.
            self.discard_marked();
            self.vim.enter_normal(&mut self.core);
        } else if let Some((table, r, c)) =
            self.core.cell_of(self.core.sel.head.block).filter(|_| self.core.sel.is_collapsed())
        {
            // In a table cell, as Feishu: Esc selects the cell itself (the cell outlined, the fill handle at its corner).
            self.core.select_cells(crate::editor::table::CellSel {
                table,
                anchor: (r, c),
                head: (r, c),
                kind: crate::editor::table::CellSelKind::Range,
            });
        } else {
            let h = self.core.sel.head.block;
            self.core.select_block(h);
        }
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    /// Space CJK: the spaces typing would add, over the whole
    /// document at once; one Undo takes them all back.
    pub(super) fn on_space_cjk(
        &mut self,
        _: &crate::editor::keymap::SpaceCjk,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard(window, cx) || self.read_only {
            return;
        }
        let n = self.core.space_document();
        if n == 0 {
            return self.toast_kind(crate::design::ToastTone::Info, "Spacing is already right", cx);
        }
        self.toast_kind(
            crate::design::ToastTone::Success,
            &if n == 1 { format!("Added {} space", n) } else { format!("Added {} spaces", n) },
            cx,
        );
        self.changed_preserving_viewport(window, cx);
    }

    /// Apply either JSON command to the editor's text selection.
    /// With only the caret in a code block, the whole block (the handle menu's rows too).
    pub(super) fn format_json(&mut self, format: JsonFormat, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.read_only || self.marked.is_some() {
            return;
        }
        use crate::design::ToastTone;
        let whole = self.core.sel.is_collapsed();
        match self.core.format_json_selection(format) {
            // A whole block isn't left selected (that would raise the text toolbar): the caret at its start.
            Ok(true) => {
                if whole {
                    self.core.sel = Selection::caret(self.core.ordered().0);
                }
                self.changed(window, cx)
            }
            Ok(false) => {}
            Err(JsonFormatError::Selection) => self.toast_kind(
                ToastTone::Info,
                "Select plain-text JSON in the document body or within one code block",
                cx,
            ),
            Err(JsonFormatError::Syntax(e)) if whole => self.toast_kind(
                ToastTone::Error,
                &format!("Invalid JSON (line {}, column {})", e.line(), e.column().max(1)),
                cx,
            ),
            Err(JsonFormatError::Syntax(e)) => self.toast_kind(
                ToastTone::Error,
                &format!("Invalid JSON (line {}, column {} in the selection)", e.line(), e.column().max(1)),
                cx,
            ),
            Err(JsonFormatError::OutputTooLarge) => {
                self.toast_kind(ToastTone::Error, "The formatted JSON would contain too much indentation", cx)
            }
        }
    }

    pub(super) fn on_undo(&mut self, _: &crate::editor::keymap::Undo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.cancel_crop(cx);
        self.slash = None;
        self.marked = None;
        let before = self.at_caret();
        self.core.undo();
        if self.vim_enabled() {
            self.vim.after_undo(&mut self.core);
        }
        self.went_through_history(before, window, cx);
    }

    pub(super) fn on_redo(&mut self, _: &crate::editor::keymap::Redo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.cancel_crop(cx);
        self.slash = None;
        self.marked = None;
        let before = self.at_caret();
        self.core.redo();
        if self.vim_enabled() {
            self.vim.after_undo(&mut self.core);
        }
        self.went_through_history(before, window, cx);
    }

    fn move_block_by(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        let ids = self.core.selected_blocks();
        let (Some(first), Some(last)) = (ids.first().copied(), ids.last().copied()) else { return };
        // Swap with the sibling before / after the selected range.
        let Some(path) = self.core.path(if down { last } else { first }) else { return };
        let siblings: Vec<BlockId> = match crate::editor::core::parent_path(&path) {
            None => self.core.doc.blocks.iter().map(|b| b.id).collect(),
            Some(pp) => match crate::editor::core::block_at(&self.core.doc.blocks, pp) {
                Some(p) => match (&p.kind, path.last()) {
                    (BlockKind::Table(t), Some(crate::editor::core::Seg::Cell(r, c, _))) => {
                        t.rows[*r][*c].blocks.iter().map(|b| b.id).collect()
                    }
                    _ => p.children.iter().map(|b| b.id).collect(),
                },
                None => return,
            },
        };
        let Some(i) = siblings.iter().position(|x| *x == if down { last } else { first }) else { return };
        let other = if down { siblings.get(i + 1).copied() } else { i.checked_sub(1).map(|k| siblings[k]) };
        if let Some(o) = other {
            self.core.move_block(o, if down { first } else { last }, !down);
        }
        self.changed(window, cx);
    }

    pub(super) fn on_move_block_up(
        &mut self,
        _: &crate::editor::keymap::MoveBlockUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.guard(window, cx) {
            self.move_block_by(false, window, cx);
        }
    }

    pub(super) fn on_move_block_down(
        &mut self,
        _: &crate::editor::keymap::MoveBlockDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.guard(window, cx) {
            self.move_block_by(true, window, cx);
        }
    }
}
