//! Text from the keyboard and from input methods.

use std::ops::Range;

use fdl_core::{
    editor::core::{Core, Pos, Selection},
    model::BlockId,
};
use gpui_kit::*;

use super::Editor;
use crate::links::{insert_note_link, target_and_shown, typed_note_link};

impl Editor {
    /// Inserts typed text and turns the Markdown it completes into formatting.
    pub(super) fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let is_known_target = self.options.is_known_target;
        self.edit(cx, |core| {
            if text.is_empty() {
                core.delete_selection();
                return;
            }
            core.insert_text(text);
            match text {
                " " => {
                    let _ = core.markdown_block_shortcut() || core.markdown_divider() || core.autolink();
                }
                "-" => {
                    core.markdown_divider();
                }
                "]" => link_typed_target(core, is_known_target),
                _ => {}
            }
            core.markdown_inline_shortcut();
        });
        if text == "/" {
            self.open_insert_menu(cx);
        }
    }

    /// The text around the caret, which is all an input method gets to see.
    fn input_block(&self) -> (BlockId, &str) {
        let block = self.core.sel.head.block;
        (block, self.text_of(block))
    }

    fn select_in_block(core: &mut Core, block: BlockId, range: Range<usize>) {
        core.sel = Selection { anchor: Pos::new(block, range.start), head: Pos::new(block, range.end) };
    }
}

/// Makes a link of a `[[target]]` whose last bracket was just typed.
fn link_typed_target(core: &mut Core, is_known_target: fn(&str) -> bool) {
    let Pos { block, offset } = core.sel.head;
    let Some(text) = core.text_of(block).filter(|_| !core.is_code(block)) else { return };
    let typed = typed_note_link(&text.text[..offset]).map(|(range, inside)| (range, inside.to_owned()));
    if let Some((range, inside)) = typed.filter(|(_, inside)| is_known_target(target_and_shown(inside).0)) {
        insert_note_link(core, block, range, &inside);
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (_, text) = self.input_block();
        let range = from_utf16(text, &range);
        *adjusted = Some(to_utf16(text, &range));
        Some(text[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let (block, text) = self.input_block();
        let Selection { anchor, head } = self.core.sel;
        // A selection from another block shows as one from this block's edge.
        let anchor = if anchor.block == block { anchor.offset } else { head.offset };
        let range = anchor.min(head.offset)..anchor.max(head.offset);
        Some(UTF16Selection { range: to_utf16(text, &range), reversed: head.offset < anchor })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let (block, range) = self.composing.as_ref()?;
        Some(to_utf16(self.text_of(*block), range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Return arrives as an action. As text it would skip the lists' own handling.
        if self.read_only || matches!(text, "\n" | "\r") {
            return;
        }
        if let Some((block, range)) = self.composing.take() {
            Self::select_in_block(&mut self.core, block, range);
        } else if let Some(range) = range {
            let (block, content) = self.input_block();
            let range = from_utf16(content, &range);
            Self::select_in_block(&mut self.core, block, range);
        }
        self.type_text(text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let composing = self.composing.take();
        if let (None, Some(range)) = (&composing, range) {
            let (block, content) = self.input_block();
            let range = from_utf16(content, &range);
            Self::select_in_block(&mut self.core, block, range);
        }
        let mut composed = None;
        self.edit(cx, |core| {
            if composing.is_none() && (!core.sel.is_collapsed() || core.caret_on_atomic()) {
                // Makes room as typing would: in place of the selection, or below an image.
                core.insert_text("");
            }
            let Pos { block, offset } = core.sel.head;
            let range = composing.map_or(offset..offset, |(_, range)| range);
            let start = range.start;
            core.replace_in_block(block, range, text);
            let caret = selected.map_or(0..text.len(), |selected| from_utf16(text, &selected));
            Self::select_in_block(core, block, start + caret.start..start + caret.end);
            composed = Some((block, start..start + text.len()));
        });
        self.composing = composed.filter(|(_, range)| !range.is_empty());
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (block, text) = self.input_block();
        let range = from_utf16(text, &range);
        let layouts = self.layouts.borrow();
        let layout = layouts.get(&block)?;
        let first = layout.boxes(&range).into_iter().next();
        Some(first.unwrap_or_else(|| layout.caret_bounds(self.caret_stop())))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (block, text) = self.input_block();
        let offset = self.layouts.borrow().get(&block)?.stop_at(point).offset;
        Some(to_utf16(text, &(0..offset)).end)
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        !self.read_only
    }
}

fn to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let count = |end: usize| text[..text.floor_char_boundary(end)].encode_utf16().count();
    count(range.start)..count(range.end)
}

fn from_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let offset = |target: usize| {
        let mut units = 0;
        text.char_indices()
            .find(|(_, c)| {
                let found = units >= target;
                units += c.len_utf16();
                found
            })
            .map_or(text.len(), |(at, _)| at)
    };
    let start = offset(range.start);
    start..offset(range.end).max(start)
}

#[cfg(test)]
mod tests {
    use super::{from_utf16, to_utf16};

    #[test]
    fn utf16_ranges_convert_both_ways() {
        let text = "a가😀b";
        assert_eq!(to_utf16(text, &(1..8)), 1..4);
        assert_eq!(from_utf16(text, &(1..4)), 1..8);
        assert_eq!(from_utf16(text, &(0..99)), 0..text.len());
    }
}
