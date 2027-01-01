//! A field's keys and its mouse.

use crate::input::{
    Backspace, Cancel, Copy, Cut, Delete, DeleteToHome, DeleteWordBack, DeleteWordForward, Down, End, ExtendDown,
    ExtendEnd, ExtendFieldEnd, ExtendFieldStart, ExtendHome, ExtendUp, FieldEnd, FieldStart, Home, Left, Paste, Redo,
    Right, SecondarySubmit, SelectAll, SelectLeft, SelectRight, SelectWordLeft, SelectWordRight, ShiftSubmit, ShiftTab,
    Submit, Tab, TextField, TextFieldEvent, Undo, Up, WordLeft, WordRight,
};
use fdl_core::editor::core::{next_word, prev_word};
use gpui::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn bind_keys(cx: &mut App) {
    let c = Some("TextField");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("cmd-backspace", DeleteToHome, c),
        KeyBinding::new("delete", Delete, c),
        // ⌥⌫ / ⌥⌦ a word, as any macOS field
        KeyBinding::new("alt-backspace", DeleteWordBack, c),
        KeyBinding::new("alt-delete", DeleteWordForward, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        // ⌥← / ⌥→ move by word, ⌥⇧← / ⌥⇧→ select by word, as in any native field.
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("cmd-up", FieldStart, Some("CommentField")),
        KeyBinding::new("cmd-down", FieldEnd, Some("CommentField")),
        KeyBinding::new("cmd-shift-up", ExtendFieldStart, Some("CommentField")),
        KeyBinding::new("cmd-shift-down", ExtendFieldEnd, Some("CommentField")),
        KeyBinding::new("cmd-shift-left", ExtendHome, Some("CommentField")),
        KeyBinding::new("cmd-shift-right", ExtendEnd, Some("CommentField")),
        KeyBinding::new("shift-up", ExtendUp, Some("CommentField")),
        KeyBinding::new("shift-down", ExtendDown, Some("CommentField")),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("shift-enter", ShiftSubmit, c),
        KeyBinding::new("cmd-enter", SecondarySubmit, c),
        KeyBinding::new("escape", Cancel, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("ctrl-p", Up, c),
        KeyBinding::new("ctrl-n", Down, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("shift-tab", ShiftTab, c),
        // the field's own typing, as any native field (Feishu's cell editor too); `undo`
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
    ]);
}

impl TextField {
    pub(super) fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.text.is_empty() {
            cx.emit(TextFieldEvent::BackspaceEmpty);
            return;
        }
        if self.sel.is_empty() {
            let p = self.prev(self.cursor());
            self.select_to(p, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    /// ⌘Backspace: delete from the caret back to the start of the line, matching
    /// macOS. Single-line fields (names and search) have one line, so it clears the prefix.
    pub(super) fn delete_to_home(&mut self, _: &DeleteToHome, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let start = self.text[..self.cursor()].rfind('\n').map_or(0, |i| i + 1);
            self.select_to(start, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    pub(super) fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let n = self.next(self.cursor());
            self.select_to(n, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    /// ⌥⌫ / ⌥⌦: the word before or after the caret (a selection, if any); a password field's
    /// dots are one word, as macOS's secure fields.
    fn delete_word(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let to = word_end(&self.text, self.cursor(), forward);
            self.select_to(to, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    pub(super) fn delete_word_back(&mut self, _: &DeleteWordBack, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_word(false, cx)
    }

    pub(super) fn delete_word_forward(&mut self, _: &DeleteWordForward, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_word(true, cx)
    }

    fn line_rtl(&self) -> bool {
        line_rtl_at(&self.text, self.cursor())
    }

    fn move_h(&mut self, right: bool, word: bool, extend: bool, cx: &mut Context<Self>) {
        let forward = right != self.line_rtl();
        if !extend
            && !word
            && self.sel.is_empty()
            && (if forward { self.cursor() == self.text.len() } else { self.cursor() == 0 })
        {
            cx.emit(if right { TextFieldEvent::RightEdge } else { TextFieldEvent::LeftEdge });
        }
        let o = move_h_offset(&self.text, &self.sel, self.cursor(), forward, word, extend);
        if extend { self.select_to(o, cx) } else { self.move_to(o, cx) }
    }

    pub(super) fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.move_h(false, false, false, cx);
    }

    pub(super) fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.move_h(true, false, false, cx);
    }

    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_h(false, false, true, cx);
    }

    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_h(true, false, true, cx);
    }

    pub(super) fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_h(false, true, false, cx);
    }

    pub(super) fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_h(true, true, false, cx);
    }

    pub(super) fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_h(false, true, true, cx);
    }

    pub(super) fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_h(true, true, true, cx);
    }

    pub(super) fn reset_row(&mut self) {
        self.row_end = false;
        self.preferred_x = None;
    }

    fn place_caret(&mut self, offset: usize, end: bool, extend: bool, cx: &mut Context<Self>) {
        let offset = self.text.floor_char_boundary(offset);
        if extend {
            self.select_to(offset, cx)
        } else {
            self.move_to(offset, cx)
        }
        self.row_end = end;
    }

    pub(super) fn line_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        self.place_caret(if end { self.text.len() } else { 0 }, false, extend, cx);
    }

    pub(super) fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(false, false, cx);
    }

    pub(super) fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(true, false, cx);
    }

    pub(crate) fn comment_step(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        if self.text.is_empty() || self.marked8().is_some() {
            return;
        }
        let (offset, end, x) = {
            let cache = self.cache.borrow();
            let Some(l) = cache.get(&self.id) else { return };
            let i = l.row_index_for_caret(self.cursor(), self.row_end);
            let x = self.preferred_x.unwrap_or_else(|| {
                if self.row_end { l.position_at_row_end(self.cursor()).x } else { l.position_for(self.cursor()).x }
            });
            let (offset, end) = if !down && i == 0 {
                (0, false)
            } else if down && i + 1 >= l.rows.len() {
                (self.text.len(), false)
            } else {
                l.caret_in_row(if down { i + 1 } else { i - 1 }, x)
            };
            (offset, end, x)
        };
        self.place_caret(offset, end, extend, cx);
        self.preferred_x = Some(x);
    }

    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_string()));
        }
    }

    pub(super) fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_string()));
            self.replace(self.sel.clone(), "", cx);
        }
    }

    pub(super) fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.replace(self.sel.clone(), &t, cx);
        }
    }

    pub(super) fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.replace(self.sel.clone(), "\n", cx);
        }
        cx.emit(TextFieldEvent::Submit);
    }

    pub(super) fn secondary_submit(&mut self, _: &SecondarySubmit, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return cx.propagate();
        }
        cx.emit(TextFieldEvent::SecondarySubmit);
    }

    pub(super) fn shift_submit(&mut self, _: &ShiftSubmit, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.replace(self.sel.clone(), "\n", cx);
        }
        cx.emit(TextFieldEvent::ShiftSubmit);
    }

    /// ⌘Z / ⌘⇧Z: the field's own steps. With none left a single-line field lets the keys go on (a table's
    /// cell: nowhere, its table waits until the cell is left), a multi-line one keeps them.
    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step(true, cx) && !self.multiline {
            cx.propagate();
        }
    }

    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step(false, cx) && !self.multiline {
            cx.propagate();
        }
    }

    pub(super) fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        match (self.tab_events, self.multiline) {
            (true, _) => cx.emit(TextFieldEvent::Tab),
            (false, false) => cx.propagate(),
            _ => {}
        }
    }

    pub(super) fn shift_tab(&mut self, _: &ShiftTab, _: &mut Window, cx: &mut Context<Self>) {
        match (self.tab_events, self.multiline) {
            (true, _) => cx.emit(TextFieldEvent::ShiftTab),
            (false, false) => cx.propagate(),
            _ => {}
        }
    }

    /// Move the caret a line up (`-1`) or down; past the first/last line it
    /// goes to the start/end.
    pub(crate) fn move_line(&mut self, dir: f32, cx: &mut Context<Self>) {
        let target = {
            let cache = self.cache.borrow();
            let Some(l) = cache.get(&self.id) else { return };
            let at = l.position_for(self.cursor());
            let y = at.y + l.line_height * (0.5 + dir);
            let first = l.position_for(0).y;
            let last = l.position_for(self.text.len()).y;
            if y < first {
                0
            } else if y > last + l.line_height {
                self.text.len()
            } else {
                l.index_for(point(at.x, y)).min(self.text.len())
            }
        };
        self.move_to(target, cx);
    }

    pub(super) fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextFieldEvent::Cancel);
    }

    pub(super) fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.move_line(-1., cx);
        }
        cx.emit(TextFieldEvent::Up);
    }

    pub(super) fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.move_line(1., cx);
        }
        cx.emit(TextFieldEvent::Down);
    }

    pub(super) fn index_for(&self, p: Point<Pixels>) -> usize {
        self.cache.borrow().get(&self.id).map_or(0, |l| l.index_for(p)).min(self.text.len())
    }

    pub(super) fn on_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let i = self.index_for(ev.position);
        // double click: the word under the pointer (as in any text field); triple: everything.
        if ev.click_count >= 3 {
            self.select_all_text(cx);
            return;
        }
        if ev.click_count == 2 {
            let w = self
                .text
                .split_word_bound_indices()
                .map(|(s, w)| s..s + w.len())
                .find(|r| r.contains(&i) || r.end == i && i == self.text.len());
            match w {
                Some(r) => self.select_range(r, cx),
                None => self.select_all_text(cx),
            }
            return;
        }
        self.selecting = true;
        if ev.modifiers.shift { self.select_to(i, cx) } else { self.move_to(i, cx) }
    }

    pub(super) fn on_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && ev.pressed_button == Some(MouseButton::Left) {
            let i = self.index_for(ev.position);
            self.select_to(i, cx);
        }
    }

    pub(super) fn on_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }
}

fn line_rtl_at(text: &str, offset: usize) -> bool {
    let o = offset.min(text.len());
    let start = text[..o].rfind('\n').map_or(0, |i| i + 1);
    crate::bidi::rtl_line(text[start..].split('\n').next().unwrap_or(""))
}

/// Where ⌥⌫ (back) or ⌥⌦ (forward) from `cursor` deletes to.
fn word_end(text: &str, cursor: usize, forward: bool) -> usize {
    move_h_offset(text, &(cursor..cursor), cursor, forward, true, true)
}

fn move_h_offset(text: &str, sel: &Range<usize>, cursor: usize, forward: bool, word: bool, extend: bool) -> usize {
    if !extend && !sel.is_empty() {
        return if forward { sel.end } else { sel.start };
    }
    match (forward, word) {
        (true, false) => text[cursor..].chars().next().map_or(cursor, |c| cursor + c.len_utf8()),
        (false, false) => text[..cursor].chars().next_back().map_or(0, |c| cursor - c.len_utf8()),
        (true, true) => next_word(text, cursor),
        (false, true) => prev_word(text, cursor),
    }
}

#[cfg(test)]
mod tests {
    use super::{line_rtl_at, move_h_offset, word_end};

    /// ⌥⌫ in a rename field takes the word before the caret, ⌥⌦ the one after.
    #[test]
    fn option_delete_takes_a_word() {
        let t = "Weekly notes draft";
        assert_eq!(&t[word_end(t, t.len(), false)..], "draft");
        assert_eq!(&t[..word_end(t, 0, true)], "Weekly");
        assert_eq!(word_end("", 0, false), 0);
    }

    #[test]
    fn rtl_arrow_keys_follow_visual_direction() {
        let text = "مرحبا عالم\nhello world";
        // Line 1 is RTL: pressing Left (right=false) moves logically forward, Right (right=true) backward.
        let rtl = line_rtl_at(text, 0);
        assert!(rtl);
        assert_eq!(move_h_offset(text, &(0..0), 0, rtl, false, false), 2);
        // Word left on RTL line advances to end of "مرحبا" (10 bytes).
        assert_eq!(move_h_offset(text, &(0..0), 0, true, true, false), 10);
        // Word right from end of "مرحبا" returns to 0.
        assert_eq!(move_h_offset(text, &(10..10), 10, false, true, false), 0);
        // Collapsing a selection with Left (forward=true in RTL) goes to sel.end; Right goes to sel.start.
        assert_eq!(move_h_offset(text, &(0..10), 10, true, false, false), 10);
        assert_eq!(move_h_offset(text, &(0..10), 10, false, false, false), 0);
        // Line 2 is LTR: line_rtl_at is false.
        let line2 = text.find("hello").unwrap();
        assert!(!line_rtl_at(text, line2));
        assert_eq!(move_h_offset(text, &(line2..line2), line2, true, false, false), line2 + 1);
    }
}
