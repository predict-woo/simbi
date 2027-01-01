//! Text as the system gives it: typed, composed by an input method, or dictated.

use crate::editor::core::{Pos, Selection};
use crate::editor::view::Editor;
use crate::input::compose::{clamp_range, live_marked};
use crate::input::compose::{from16, to16};
use gpui::*;
use std::ops::Range;

impl Editor {
    fn type_text(&mut self, s: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.core.extra.is_empty() && self.multi_allowed() {
            self.core.multi_insert(s, false);
            return self.changed(window, cx);
        }
        self.core.cell_sel = None;
        if s.is_empty() {
            self.core.delete_selection();
            return self.changed(window, cx);
        }
        let s = s.replace('\r', "\n");
        if s == "\n" {
            return;
        }
        // A dead key (` and ~ on French and other AZERTY keyboards) commits its mark with the
        // key after it, `` `t `` or `` `. ``: the mark goes in first on its own, so the closing
        // backtick of `code` still turns it into inline code.
        if let Some(first) = s.chars().next().filter(|c| matches!(c, '`' | '~'))
            && s.len() > first.len_utf8()
            && !s.contains('\n')
        {
            let (mark, rest) = s.split_at(first.len_utf8());
            self.type_text(mark, window, cx);
            return self.type_text(rest, window, cx);
        }
        self.sync_typing();
        // Pair brackets and quotes: a closing one steps over the one already there, an opening one wraps a selection.
        if self.core.pair_before(&s) {
            self.vim.note_inserted_text(&s);
            self.core.markdown_inline_shortcut();
            self.toolbar_hidden = true;
            self.goal_x = None;
            return self.changed(window, cx);
        }
        self.core.insert_text(&s);
        self.vim.note_inserted_text(&s);
        self.core.smart_typed(&s);
        self.core.calc_typed(&s);
        self.core.pair_typed(&s);
        if s == " " {
            let _ = self.core.markdown_block_shortcut() || self.core.markdown_divider() || self.core.autolink();
        } else if s == "-" {
            self.core.markdown_divider();
        }
        self.core.markdown_inline_shortcut();
        if s == "/" || s == "、" {
            self.maybe_open_slash(s.len(), cx);
        } else if let Some(c) = s.chars().last().filter(|c| matches!(c, '@' | '＠')) {
            self.maybe_open_mention(c.len_utf8(), cx);
        }
        self.toolbar_hidden = true;
        self.goal_x = None;
        self.changed(window, cx);
    }

    /// the preferences's typing options, for the `Core` to type with.
    pub(super) fn sync_typing(&mut self) {
        let p = crate::prefs::prefs();
        self.core.typing = fdl_core::editor::core::Typing {
            md_shortcuts: p.markdown_shortcuts,
            auto_pair: p.auto_pair,
            smart_punct: p.smart_punctuation,
            calc: p.calculate,
            code_indent: 4,
        };
    }

    fn head_text(&self) -> Option<String> {
        if self.core.in_block_mode() {
            return None;
        }
        self.core.text_of(self.core.sel.head.block).map(|t| t.text.clone())
    }

    /// Selection reported to the platform: within the head block only.
    fn reported_range(&self, text: &str) -> (Range<usize>, bool) {
        let s = self.core.sel;
        let h = s.head.offset.min(text.len());
        if s.anchor.block == s.head.block {
            let a = s.anchor.offset.min(text.len());
            (a.min(h)..a.max(h), h < a)
        } else {
            (h..h, false)
        }
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let t = self.head_text()?;
        let r = clamp_range(&t, from16(&t, range.start)..from16(&t, range.end));
        actual.replace(to16(&t, r.start)..to16(&t, r.end));
        Some(t[r].to_string())
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.head_text()?.encode_utf16().count())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let t = self.head_text()?;
        let (r, reversed) = self.reported_range(&t);
        Some(UTF16Selection { range: to16(&t, r.start)..to16(&t, r.end), reversed })
    }

    // UIKit's selection is relative to the head block, like selected_text_range. Within
    // a composition it can move without committing or discarding the marked text.

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let (b, r) = self.marked.as_ref()?;
        if *b != self.core.sel.head.block {
            return None;
        }
        let t = self.core.text_of(*b)?;
        let r = live_marked(&t.text, Some(r.clone()))?;
        Some(to16(&t.text, r.start)..to16(&t.text, r.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.multi_ime.is_some() {
            let text =
                self.marked.as_ref().and_then(|(b, r)| self.core.text_of(*b)?.text.get(r.clone())).map(str::to_owned);
            if self.restore_multi_ime() {
                if let Some(t) = text {
                    self.core.multi_insert(&t, false);
                }
                return self.changed(window, cx);
            }
        }
        // A dead key's mark left standing as typed: a closing backtick closes `code`.
        let Some((b, r)) = self.marked.take() else { return };
        let s = self.core.sel;
        if s.is_collapsed()
            && s.head == Pos::new(b, r.end)
            && self.core.text_of(b).and_then(|t| t.text.get(r.clone())).is_some_and(|m| m == "`" || m == "~")
            && self.core.markdown_inline_shortcut()
        {
            self.changed(window, cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_hidden = true;
        if self.menu_holds_keys() {
            return;
        }
        if self.core.in_block_mode() {
            // Over whole blocks (⌘A twice) the text takes their place, in one undo step.
            self.core.begin_group();
            self.core.paste_over_block_sel();
            self.type_text(text, window, cx);
            return self.core.end_group();
        }
        if self.restore_multi_ime() {
            if !text.is_empty() {
                self.core.multi_insert(text, false);
            }
            return self.changed(window, cx);
        }
        let head = self.core.sel.head.block;
        if let Some((b, r)) = self.marked.take()
            && let Some(r) = self.core.text_of(b).and_then(|t| live_marked(&t.text, Some(r)))
        {
            self.core.sel = Selection { anchor: Pos::new(b, r.start), head: Pos::new(b, r.end) };
        } else if let Some(r16) = range
            && let Some(t) = self.head_text()
        {
            let (rep, _) = self.reported_range(&t);
            let r = from16(&t, r16.start)..from16(&t, r16.end);
            if r != rep {
                self.core.sel = Selection { anchor: Pos::new(head, r.start), head: Pos::new(head, r.end) };
            }
        }
        self.type_text(text, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_sel: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_hidden = true;
        if self.menu_holds_keys() {
            return;
        }
        if self.core.in_block_mode() && !text.is_empty() {
            self.core.paste_over_block_sel();
        }
        if text.is_empty() && (self.restore_multi_ime() || !self.core.extra.is_empty()) {
            return self.changed(window, cx);
        }
        // Only the primary range participates in platform composition. Keep
        // the original history and selections until the IME commits or cancels.
        if !self.core.extra.is_empty() && self.multi_allowed() && !text.is_empty() {
            self.multi_ime = Some((Box::new(self.core.clone()), self.core.generation));
            self.core.extra.clear();
        }
        if self.core.text_of(self.core.sel.head.block).is_none()
            || self.core.sel.head.block != self.core.sel.anchor.block
        {
            // Atomic caret or a cross-block selection: clear it first.
            if !self.core.sel.is_collapsed() {
                self.core.delete_selection();
            }
            if self.core.text_of(self.core.sel.head.block).is_none() {
                self.core.insert_text("");
            }
        }
        let head = self.core.sel.head.block;
        let t = self.core.text_of(head).map(|t| t.text.clone()).unwrap_or_default();
        let marked =
            self.marked.as_ref().filter(|(b, _)| *b == head).and_then(|(_, r)| live_marked(&t, Some(r.clone())));
        let r = clamp_range(
            &t,
            match (marked, range) {
                (Some(r), _) => r,
                (_, Some(r16)) => from16(&t, r16.start)..from16(&t, r16.end),
                _ => self.reported_range(&t).0,
            },
        );
        self.core.replace_in_block(head, r.clone(), text);
        self.marked = (!text.is_empty()).then(|| (head, r.start..r.start + text.len()));
        if let Some(ns) = new_sel {
            let t2 = self.core.text_of(head).map(|t| t.text.clone()).unwrap_or_default();
            let base = to16(&t2, r.start);
            let a = from16(&t2, base + ns.start);
            let b = from16(&t2, base + ns.end);
            self.core.sel = Selection { anchor: Pos::new(head, a), head: Pos::new(head, b) };
        }
        if let Some((_, generation)) = &mut self.multi_ime {
            *generation = self.core.generation;
            self.core.dirty = false;
            self.toolbar_hidden = true;
            self.autoscroll = true;
            self.restart_blink(window, cx);
            return cx.notify();
        }
        // The "/" menu filters by what is being composed too (`table`, `biao` before the input
        // method commits it), as by typed text; it closes only on what would close it then.
        self.sync_slash();
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let head = self.core.sel.head.block;
        let t = self.core.text_of(head)?.text.clone();
        let cache = self.cache.borrow();
        let l = cache.get(&head)?;
        let at = |ix: usize| {
            if self.caret_row_end == Some((head, ix)) { l.position_at_row_end(ix) } else { l.position_for(ix) }
        };
        let a = at(from16(&t, range.start));
        let b = at(from16(&t, range.end));
        let r = Bounds::from_corners(a, point(b.x.max(a.x), b.y + l.line_height));
        Some(r)
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let head = self.core.sel.head.block;
        let t = self.core.text_of(head)?.text.clone();
        let cache = self.cache.borrow();
        let l = cache.get(&head)?;
        Some(to16(&t, l.index_for(p).min(t.len())))
    }
}
