//! Copying out of the page and pasting into it.

use crate::docxml;
use crate::editor::core::TITLE;
use crate::editor::keymap as k;
use crate::editor::view::Editor;
use crate::markdown::{keepable, parse_file, write_file};
use crate::model::{Block, BlockId, BlockKind, Document, Marks};
use gpui::*;

/// What of `blocks` a Markdown file can hold, looking the way it will once it was saved.
pub(crate) fn kept_by_markdown(blocks: Vec<Block>) -> Vec<Block> {
    let keep = |mut block: Block| match block.kind {
        // The engine takes them apart, but it writes them too.
        BlockKind::Callout { .. } => {
            block.children = kept_by_markdown(block.children);
            vec![block]
        }
        // One header row, and no merged cells.
        BlockKind::Table(_) => {
            let table = Document { blocks: keepable(vec![block]), ..Document::default() };
            parse_file(&write_file(&table, "", None), "", None).blocks
        }
        _ => keepable(vec![block]),
    };
    blocks.into_iter().flat_map(keep).collect()
}

impl Editor {
    pub(super) fn on_select_all(&mut self, _: &k::SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        if !self.guard(window, cx) {
            return;
        }
        if self.cropping() {
            self.save_crop(false, window, cx);
        }
        self.slash = None;
        self.core.select_all();
        self.toolbar_hidden = false;
        self.changed(window, cx);
    }

    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.core.extra.is_empty() {
            let Some(text) = self.core.multi_text() else { return false };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return true;
        }
        let Some((text, blocks)) = self.core.copied() else { return false };
        let doc = Document { blocks, ..Default::default() };
        cx.write_to_clipboard(crate::clipboard::copied(
            text,
            docxml::serialize(&doc),
            &crate::editor::picture::remote::with_local_copies(
                &doc.blocks,
                &crate::editor::picture::remote::remote_dir(),
            ),
            &self.folder,
        ));
        true
    }

    /// Copy a single attachment without changing the current selection.
    pub(super) fn copy_single_block(&mut self, id: BlockId, cx: &mut Context<Self>) -> bool {
        let Some(b) = self.core.block(id).cloned() else { return false };
        let doc = Document { blocks: vec![b], ..Default::default() };
        let (text, xml) = (doc.plain_text(), docxml::serialize(&doc));
        cx.write_to_clipboard(crate::clipboard::copied(
            text,
            xml,
            &crate::editor::picture::remote::with_local_copies(
                &doc.blocks,
                &crate::editor::picture::remote::remote_dir(),
            ),
            &self.folder,
        ));
        true
    }

    /// Copy as Markdown: the selection, or the whole document when
    /// nothing is selected, as Markdown text only.
    pub(crate) fn copy_markdown(&mut self, cx: &mut Context<Self>) {
        let cells = self.core.cell_sel.is_some();
        let whole = !cells && !self.core.in_block_mode() && self.core.sel.is_collapsed();
        let blocks = if cells {
            self.core.selected_cells_content()
        } else if whole {
            self.core.doc.blocks.clone()
        } else {
            self.core.selected_blocks_content()
        };
        let text = crate::markdown::clipboard(None, &blocks, &self.folder, Some(fdl_core::table::block_markdown));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    pub(super) fn on_copy_markdown(&mut self, _: &k::CopyMarkdown, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.copy_markdown(cx);
        }
    }

    pub(super) fn on_copy(&mut self, _: &k::Copy, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.copy_selection(cx);
    }

    pub(super) fn on_cut(&mut self, _: &k::Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || !self.copy_selection(cx) {
            return;
        }
        self.marked = None;
        if !self.core.extra.is_empty() {
            self.core.multi_insert("", false);
            return self.changed(window, cx);
        }
        if self.core.cell_sel.is_some() {
            self.core.table_clear_cells();
        } else if self.core.in_block_mode() {
            self.core.delete_selected_blocks();
        } else if self.core.caret_on_atomic() {
            self.core.backspace();
        } else {
            self.core.delete_selection();
        }
        self.changed(window, cx);
    }

    /// ⌘V. Our own copies paste as DocxXML; other apps' HTML is converted;
    /// images win over their text fallback; plain text is read as Markdown.
    /// the preference to paste only the words: other apps' text pastes as ⌘⇧V's.
    pub(super) fn on_paste(&mut self, _: &k::Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_with(false, window, cx);
    }

    /// ⌘⇧V Paste as plain text: the characters as they are, no Markdown parsing.
    pub(super) fn on_paste_plain(&mut self, _: &k::PastePlain, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_with(true, window, cx);
    }

    fn paste_with(&mut self, plain: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.marked = None;
        let Some(item) = cx.read_from_clipboard() else { return };
        let s = item.entries().iter().find_map(|e| match e {
            ClipboardEntry::String(s) => Some(s),
            _ => None,
        });
        let images: Vec<_> = item
            .entries()
            .iter()
            .filter_map(|e| match e {
                ClipboardEntry::Image(img) => Some(img),
                _ => None,
            })
            .collect();
        let image = (!images.is_empty()).then_some(images);
        let (text, meta) = (s.map(|s| s.text().clone()), s.and_then(|s| s.metadata_json::<String>()));
        if !self.core.extra.is_empty() {
            if let Some(t) = text.as_ref().filter(|t| !t.is_empty()) {
                self.core.multi_insert(&t.replace("\r\n", "\n").replace('\r', "\n"), true);
                return self.changed(window, cx);
            }
            self.core.extra.clear();
        }
        // A macOS file copy (including WeChat) can contain only native file
        // references. GPUI returns these before looking for bitmap data.
        let file_refs = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(files) => Some(files.paths()),
            _ => None,
        });
        let text_clip = image.is_none() && file_refs.is_none_or(|f| f.is_empty());
        if !plain
            && crate::prefs::paste_url_as_link()
            && text_clip
            && let Some(s) = &text
            && super::link::paste_url(&mut self.core, s)
        {
            self.slash = None;
            return self.changed(window, cx);
        }
        // A picture file copied in the Finder comes with a bitmap too (its icon, a small thumbnail):
        // the file itself wins while it can be read; WeChat's, out of reach, still gives its bitmap
        // (from Acaibird's patch).
        let originals = file_refs
            .is_some_and(|f| !f.is_empty() && f.iter().all(|p| crate::pictures::store::is_local_image_file(p)));
        // Over selected blocks (⌘A twice) the paste replaces them, in one undo step.
        let over_blocks = self.core.in_block_mode();
        if over_blocks {
            self.core.begin_group();
            self.core.paste_over_block_sel();
        }
        let head = self.core.sel.head.block;
        let rich_target = head != TITLE && !self.core.is_code(head);
        let internal =
            meta.and_then(|xml| docxml::parse(&xml).ok()).map(|d| kept_by_markdown(d.blocks)).filter(|b| !b.is_empty());
        // HTML that lost the text's formulas gives way to the text (`paste::rich_paste`).
        let html = if !plain && internal.is_none() && rich_target { crate::clipboard::html(&item) } else { None };
        // The image writer makes the directory only after it validates the bytes.
        let dir = self.files_dir();
        let html = html.filter(|_| !plain && rich_target).map(|h| {
            let mut b = kept_by_markdown(crate::paste::html_to_blocks(&h));
            crate::editor::picture::remote::localize_images_in(&dir, &mut b);
            b
        });
        let html = if plain || !rich_target {
            None
        } else {
            crate::paste::rich_paste(html, text.as_deref(), image.is_some())
                .map(kept_by_markdown)
                .filter(|b| !b.is_empty())
        };
        // HTML that only restates the text (a lone link to it, or the text
        // itself) pastes as text, so Markdown in it still converts.
        let restates = |b: &Vec<Block>| match (b.as_slice(), &text) {
            ([one], Some(t)) => {
                matches!(one.kind, BlockKind::Text)
                    && one.children.is_empty()
                    && one.text.text == t.trim()
                    && one.text.spans().all(|(_, m)| {
                        m.link.as_deref().is_none_or(|l| l == t.trim())
                            && Marks { link: None, ..m.clone() } == Marks::default()
                    })
            }
            _ => false,
        };
        if plain {
            // ⌘⇧V: Paste as it is. Markdown markers stay literal here — `# title`
            // pastes as text, not as a heading. Anything that should become
            // structure goes through ⌘V, which is the parsing path.
            if let Some(s) = text.filter(|s| !s.is_empty()) {
                self.core.paste_text(&s);
            }
        } else if let Some(b) = internal {
            self.core.paste_blocks(b);
        } else if let Some(svg) = text.as_deref().filter(|t| rich_target && crate::editor::picture::is_svg_text(t)) {
            // SVG code (ChatGPT's Copy on an SVG block): the picture it draws; ⌘⇧V keeps the code.
            match crate::editor::picture::insert::image_block_from(&dir, svg.trim().as_bytes(), "svg") {
                Ok(b) => self.core.paste_blocks(vec![b, Block::text("")]),
                Err(msg) => self.toast(msg, cx),
            }
        } else if let Some(files) = file_refs.filter(|f| {
            rich_target && !f.is_empty() && !f.iter().all(|p| crate::pictures::store::is_local_image_file(p))
        }) {
            // Files besides pictures (a PDF copied in the Finder): in as a drop puts them, the pictures first and the rest as attachments after them.
            let (files, target) = (files.to_vec(), self.caret_drop());
            self.slash = None;
            if over_blocks {
                self.core.end_group();
            }
            return self.insert_files(&files, target, window, cx);
        } else if let Some(b) = html.filter(|b| !restates(b)) {
            let remote = crate::editor::picture::remote::pasted_remote(&b);
            crate::editor::picture::remote::note_pasted_page(&remote, crate::clipboard::source_page(&item));
            self.core.paste_blocks(b);
            self.adopt_pasted(remote, cx);
        } else if let Some(images) = image.filter(|_| rich_target && !originals) {
            let mut blocks = Vec::new();
            for img in images {
                match crate::pictures::store::clipboard_image_data(img)
                    .and_then(|(bytes, ext)| crate::editor::picture::insert::image_block_from(&dir, &bytes, ext))
                {
                    Ok(b) => blocks.push(b),
                    Err(msg) => self.toast(msg, cx),
                }
            }
            if !blocks.is_empty() {
                // Split at the caret, replace the selection and keep a typing
                // position after the images, all in one undo step.
                blocks.push(Block::text(""));
                self.core.paste_blocks(blocks);
            }
        } else {
            let files = if !rich_target {
                None
            } else if let Some(paths) = file_refs.filter(|paths| !paths.is_empty()) {
                paths.iter().all(|p| crate::pictures::store::is_local_image_file(p)).then(|| paths.to_vec())
            } else {
                text.as_deref()
                    .and_then(|s| {
                        s.lines()
                            .map(str::trim)
                            .filter(|line| !line.is_empty())
                            .map(crate::editor::picture::insert::local_image_path)
                            .collect::<Option<Vec<_>>>()
                    })
                    .filter(|paths| !paths.is_empty())
            };
            if let Some(files) = files {
                let mut blocks = Vec::new();
                for file in files {
                    match crate::editor::picture::insert::image_block_from_file_in(&dir, &file) {
                        Ok(b) => blocks.push(b),
                        Err(msg) => self.toast(msg, cx),
                    }
                }
                if !blocks.is_empty() {
                    blocks.push(Block::text(""));
                    self.core.paste_blocks(blocks);
                }
            } else if let Some(s) = text.filter(|s| !s.is_empty()) {
                self.core.paste_markdown(&s);
            }
        }
        if over_blocks {
            self.core.end_group();
        }
        if let Some(msg) = self.core.notice.take() {
            self.toast(
                match msg {
                    "请选中足够的空白单元格再粘贴" => "Select enough empty cells to paste the data.",
                    "请先拆分目标区域的合并单元格再粘贴" => {
                        "Split the merged destination cells before pasting."
                    }
                    _ => msg,
                },
                cx,
            );
        }
        self.slash = None;
        self.changed(window, cx);
    }
}
