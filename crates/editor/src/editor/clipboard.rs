//! Copying as Markdown and pasting it.

use fdl_core::{
    editor::core::Core,
    markdown::write_file,
    model::{Block, BlockKind, Document},
};
use gpui_kit::{
    component::input::{Copy, Cut, Paste},
    *,
};

use super::Editor;
use crate::actions::PasteWithoutFormatting;

impl Editor {
    pub(super) fn on_copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_markdown() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn on_cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.on_copy(&Copy, window, cx);
        if self.core.cell_sel.is_some() {
            self.edit(cx, Core::table_clear_cells);
        } else if !self.core.sel.is_collapsed() {
            self.edit(cx, Core::delete_selection);
        }
    }

    pub(super) fn on_paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        self.insert_menu = None;
        // A URL pasted over words links them.
        if !self.core.sel.is_collapsed() && is_url(&text) {
            let url = text.trim();
            return self.edit(cx, |core| core.apply_marks(|marks| marks.link = Some(url.to_owned())));
        }
        self.edit(cx, |core| core.paste_markdown(&text));
    }

    pub(super) fn on_paste_plain(&mut self, _: &PasteWithoutFormatting, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        self.edit(cx, |core| core.paste_text(&text));
    }

    /// The selection as Markdown. Part of one unformatted block is copied as
    /// the plain text it looks like, without escapes or list markers.
    pub(super) fn selected_markdown(&self) -> Option<String> {
        let (plain, blocks) = self.core.copied()?;
        let formatted = |block: &Block| block.text.spans().any(|(_, marks)| *marks != Default::default());
        let blocks = match <[Block; 1]>::try_from(blocks) {
            Ok([block]) if block.kind.has_text() && block.children.is_empty() => {
                if !formatted(&block) || matches!(block.kind, BlockKind::Code { .. }) {
                    return Some(plain);
                }
                vec![Block { kind: BlockKind::Text, ..block }]
            }
            Ok(block) => block.into(),
            Err(blocks) => blocks,
        };
        let document = Document { blocks, ..Document::default() };
        Some(write_file(&document, "", Some(self.source.folder())).trim_end().to_owned())
    }
}

fn is_url(text: &str) -> bool {
    let text = text.trim();
    let known = ["https://", "http://", "mailto:"].iter().any(|scheme| text.starts_with(scheme));
    known && !text.contains(char::is_whitespace)
}
