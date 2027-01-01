//! Code block names, image descriptions and table captions: a single-line
//! field per block, created when the block is first rendered and kept in step
//! with the document (undo, other edits) while it isn't being typed in.

use super::core::{self, Pos};
use super::table::{CellSel, CellSelKind};
use super::view::{Editor, EditorEvent};
use crate::input::{TextField, TextFieldEvent};
use crate::model::{Align, Block, BlockId, BlockKind, InlineKind, Marks, RichText};
use crate::rich_text::math;
use crate::rich_text::runs::TextSpec;
use crate::rich_text::text::RichTextElement;
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;

/// The name a code block of no known language shows until it is named.
pub(crate) const CODE_CAPTION: &str = "Code block";

/// What a code block's header shows: its name, else its language (Python), else Code block.
pub(crate) fn code_name(caption: Option<&str>, lang: &str) -> String {
    match caption {
        Some(c) => c.to_string(),
        None if !lang.trim().is_empty() && lang != fdl_core::lang::PLAIN => lang.to_string(),
        None => CODE_CAPTION.into(),
    }
}

/// Which block a caption field belongs to; the kinds differ only in how the
/// field is styled and where Enter and Esc send the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptionKind {
    Code,
    Image,
    Table,
}

/// The placeholder of an empty table caption.
pub(super) fn table_caption_placeholder() -> &'static str {
    "Table caption"
}

/// The text a caption field shows for a block, if the block has one.
fn caption_text(b: &Block) -> Option<(CaptionKind, String)> {
    match &b.kind {
        BlockKind::Code { caption, lang, .. } => Some((CaptionKind::Code, code_name(caption.as_deref(), lang))),
        BlockKind::Image { caption, .. } => Some((CaptionKind::Image, caption.clone().unwrap_or_default())),
        BlockKind::Table(t) => Some((CaptionKind::Table, t.caption.clone().unwrap_or_default())),
        _ => None,
    }
}

/// One piece of a caption: literal text, or the source between a pair of
/// single `$`. Only inline formulas exist here: `$$` and unclosed pairs stay
/// literal text, and a formula never spans a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CaptionPart {
    Text(String),
    Math(String),
}

pub(super) fn caption_parts(src: &str) -> Vec<CaptionPart> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    let mut prev_close = usize::MAX;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && chars.get(i + 1) == Some(&'$') {
            text.push('$');
            i += 2;
            continue;
        }
        if c == '$' && chars.get(i + 1).is_some_and(|n| *n != '$') && (i == 0 || chars[i - 1] != '$' || prev_close == i)
        {
            // The closing `$` must be on the same line and leave a non-empty body.
            let mut j = i + 1;
            let mut close = None;
            while j < chars.len() {
                match chars[j] {
                    '\n' => break,
                    '\\' if chars.get(j + 1) == Some(&'$') => {
                        j += 2;
                        continue;
                    }
                    '$' => {
                        close = Some(j);
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            if let Some(j) = close
                && !chars[i + 1..j].iter().all(|c| c.is_whitespace())
            {
                if !text.is_empty() {
                    out.push(CaptionPart::Text(std::mem::take(&mut text)));
                }
                out.push(CaptionPart::Math(chars[i + 1..j].iter().collect()));
                prev_close = j + 1;
                i = j + 1;
                continue;
            }
        }
        text.push(c);
        i += 1;
    }
    if !text.is_empty() {
        out.push(CaptionPart::Text(text));
    }
    out
}

/// The caption string as rich text with its inline formulas. Clipboard and
/// storage keep the original string; this is display only.
pub(super) fn caption_rich(src: &str) -> RichText {
    let mut text = RichText::default();
    for part in caption_parts(src) {
        match part {
            CaptionPart::Text(s) => {
                if !s.is_empty() {
                    text.push(&s, Marks::default())
                }
            }
            CaptionPart::Math(source) => text.push(
                "\u{fffc}",
                Marks { inline: Some(crate::docxml::to_inline(InlineKind::Equation(source))), ..Default::default() },
            ),
        }
    }
    text
}

fn caption_placeholder(kind: CaptionKind) -> &'static str {
    match kind {
        CaptionKind::Code => "Enter code block name",
        CaptionKind::Image => "Enter image caption",
        CaptionKind::Table => table_caption_placeholder(),
    }
}

fn caption_spec() -> TextSpec {
    let mut spec = TextSpec::body();
    spec.size = 13.;
    spec.line_height = 20.;
    spec.weight = FontWeight::LIGHT;
    spec.color = Theme::caption();
    spec.wrap = true;
    spec.doc_font = false;
    spec.caption_math = true;
    spec
}

/// A caption's text drawn read-only, with its inline formulas.
fn caption_label(id: BlockId, text: &str) -> RichTextElement {
    RichTextElement {
        id,
        text: caption_rich(text),
        spec: caption_spec(),
        align: Align::Center,
        placeholder: None,
        placeholder_color: None,
        placeholder_dx: 0.,
        selection: None,
        caret: None,
        caret_row_end: false,
        marked: None,
        cache: Default::default(),
        secondary: Vec::new(),
        secondary_ends: Vec::new(),
        show_caret: false,
        block_caret: false,
        line_select: false,
        highlight: None,
        found: vec![],
        spelling: vec![],
        eq_counter: 0,
        scroll: None,
        fit_content: false,
        inert: false,
        glide: None,
    }
}

/// (block, kind, caption text) for the captioned blocks drawn in `b`'s list row.
pub(super) fn captions_in(b: &Block) -> Vec<(BlockId, CaptionKind, String)> {
    fn walk(b: &Block, out: &mut Vec<(BlockId, CaptionKind, String)>) {
        if let Some((kind, t)) = caption_text(b) {
            out.push((b.id, kind, t));
        }
        if let BlockKind::Table(t) = &b.kind {
            for cell in t.rows.iter().flatten() {
                cell.blocks.iter().for_each(|c| walk(c, out));
            }
        }
        b.children.iter().for_each(|c| walk(c, out));
    }
    let mut out = vec![];
    // The children of a flattened row are rows of their own.
    if crate::editor::rows::flattens(b) {
        out.extend(caption_text(b).map(|(k, t)| (b.id, k, t)));
    } else {
        walk(b, &mut out);
    }
    out
}

impl Editor {
    /// Creates or refreshes the fields of `captions_in`'s blocks.
    pub(super) fn ensure_captions(
        &mut self,
        found: Vec<(BlockId, CaptionKind, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (id, kind, text) in found {
            if let Some((f, _)) = self.captions.get(&id) {
                // A field being typed in is ahead of the document until its
                // change events are delivered.
                if f.read(cx).text != text && !f.read(cx).focus_handle(cx).is_focused(window) {
                    f.update(cx, |f, cx| f.set_text(&text, cx));
                }
                continue;
            }
            let f = cx.new(|cx| {
                let mut f = TextField::new(caption_placeholder(kind), cx);
                // The caption: 13pt in the caption grey (its weight 300 needs
                // a weight on TextField; the field draws regular).
                f.color = Theme::caption();
                f.size = 13.;
                f.line_height = if kind == CaptionKind::Code { 30. } else { 20. };
                // Image descriptions and table captions are centred and wrap.
                if kind != CaptionKind::Code {
                    f.align = Align::Center;
                    f.wrap = true;
                }
                f.set_text(&text, cx);
                f
            });
            let subs = vec![cx.subscribe_in(&f, window, move |e, _, ev: &TextFieldEvent, window, cx| {
                e.on_caption_event(id, ev, window, cx)
            })];
            self.captions.insert(id, (f, subs));
        }
    }

    fn caption_kind(&self, id: BlockId) -> Option<CaptionKind> {
        caption_text(self.core.block(id)?).map(|(k, _)| k)
    }

    pub(super) fn caption_field(&self, id: BlockId) -> Option<Entity<TextField>> {
        self.captions.get(&id).map(|(f, _)| f.clone())
    }

    /// Whether the caption is being typed in: it then shows its `$…$` source.
    /// Read-only views always render.
    pub(super) fn caption_is_editing(&self, id: BlockId) -> bool {
        !self.read_only && self.caption_editing == Some(id)
    }

    /// A caption as drawn on the page: the editable field while focused,
    /// otherwise the text with its inline formulas rendered. A formula KaTeX
    /// rejects falls back to the whole caption's source text, still clickable.
    pub(super) fn caption_view(
        &self,
        id: BlockId,
        kind: CaptionKind,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.caption_is_editing(id)
            && let Some(f) = self.caption_field(id)
        {
            return div().w(px(width)).flex().child(f).into_any_element();
        }
        let text = self.core.block(id).and_then(caption_text).map_or_else(String::new, |(_, t)| t);
        // An empty caption keeps the field itself: one click edits it, exactly
        // as before formulas existed.
        if text.trim().is_empty()
            && let Some(f) = self.caption_field(id)
        {
            return div().w(px(width)).flex().child(f).into_any_element();
        }
        let content = if text.trim().is_empty() {
            div()
                .w(px(width))
                .text_size(px(13.))
                .line_height(px(20.))
                .font_weight(FontWeight::LIGHT)
                .text_color(Theme::caption())
                .text_center()
                .child(caption_placeholder(kind).to_string())
                .into_any_element()
        } else {
            let parts = caption_parts(&text);
            let readable = parts.iter().all(|p| match p {
                CaptionPart::Math(src) => math::valid(src),
                CaptionPart::Text(_) => true,
            });
            if readable {
                // A definite width is what the element's alignment centres in;
                // a plain row would measure it at its content width instead.
                div().w(px(width)).flex().flex_col().child(caption_label(id, &text)).into_any_element()
            } else {
                // Invalid equation: the source stays visible (and editable on click).
                div()
                    .w(px(width))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::LIGHT)
                    .text_color(Theme::caption())
                    .text_center()
                    .child(text.clone())
                    .into_any_element()
            }
        };
        div()
            .w(px(width))
            .when(!self.read_only, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        e.focus_caption(id, kind, window, cx);
                    }),
                )
            })
            .child(content)
            .into_any_element()
    }

    /// A click on a rendered caption puts the caret back into its source field.
    pub(super) fn focus_caption(
        &mut self,
        id: BlockId,
        kind: CaptionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        self.core.clear_block_sel();
        self.menu = None;
        if kind == CaptionKind::Image {
            self.edit_caption(id, window, cx);
        }
        // The click position is not part of the rendered caption, so the
        // source opens with the caret at its end (the usual place to append).
        if let Some(f) = self.caption_field(id) {
            f.update(cx, |f, cx| f.caret_to_end(cx));
            window.focus(&f.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn on_caption_event(&mut self, id: BlockId, ev: &TextFieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.caption_kind(id);
        match ev {
            TextFieldEvent::Changed => {
                let Some((f, _)) = self.captions.get(&id) else { return };
                let text = f.read(cx).text.clone();
                self.core.checkpoint(core::EditKind::Typing);
                if let Some(b) = self.core.block_mut(id) {
                    match &mut b.kind {
                        BlockKind::Code { caption, .. } | BlockKind::Image { caption, .. } => *caption = Some(text),
                        BlockKind::Table(t) => t.caption = (!text.is_empty()).then_some(text),
                        _ => {}
                    }
                }
                self.core.dirty = false;
                cx.emit(EditorEvent::Changed);
                cx.notify();
            }
            // Enter / down / Esc leave a code name for the start of the code.
            TextFieldEvent::Submit | TextFieldEvent::Down | TextFieldEvent::Cancel
                if kind == Some(CaptionKind::Code) =>
            {
                window.focus(&self.focus, cx);
                self.core.clear_block_sel();
                self.core.cell_sel = None;
                self.core.sel = core::Selection::caret(Pos::new(id, 0));
                self.changed(window, cx);
            }
            // A table caption: Enter puts the caret in the first cell, Esc, up
            // and Backspace on an empty one select the table.
            TextFieldEvent::Submit if kind == Some(CaptionKind::Table) => {
                window.focus(&self.focus, cx);
                self.core.clear_block_sel();
                self.core.select_cells(CellSel { table: id, anchor: (0, 0), head: (0, 0), kind: CellSelKind::Range });
                self.changed(window, cx);
            }
            TextFieldEvent::Cancel | TextFieldEvent::Up | TextFieldEvent::BackspaceEmpty
                if kind == Some(CaptionKind::Table) =>
            {
                window.focus(&self.focus, cx);
                self.core.select_block(id);
                self.changed(window, cx);
            }
            // Image description: Enter starts a paragraph below the image;
            // Esc, up and Backspace on an empty description select the image.
            TextFieldEvent::Submit => {
                window.focus(&self.focus, cx);
                let nid = self.core.insert_paragraph_after(id);
                self.core.clear_block_sel();
                self.core.cell_sel = None;
                self.core.sel = core::Selection::caret(Pos::new(nid, 0));
                self.changed(window, cx);
            }
            TextFieldEvent::Cancel | TextFieldEvent::Up | TextFieldEvent::BackspaceEmpty => {
                window.focus(&self.focus, cx);
                self.core.select_block(id);
                self.changed(window, cx);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CaptionKind, CaptionPart, caption_parts, caption_rich, captions_in};
    use crate::model::{Block, BlockKind, RichText, Table, TableCell};

    #[test]
    fn captions_split_text_and_inline_formulas() {
        assert_eq!(
            caption_parts("图 1 $x^2$ 示意"),
            vec![CaptionPart::Text("图 1 ".into()), CaptionPart::Math("x^2".into()), CaptionPart::Text(" 示意".into())]
        );
        assert_eq!(caption_parts("$a$$b$"), vec![CaptionPart::Math("a".into()), CaptionPart::Math("b".into())]);
        assert_eq!(
            caption_parts("价格 \\$5 和 $x$"),
            vec![CaptionPart::Text("价格 $5 和 ".into()), CaptionPart::Math("x".into())]
        );
    }

    #[test]
    fn only_single_line_inline_dollars_are_formulas() {
        assert_eq!(caption_parts("a $$b$$ c"), vec![CaptionPart::Text("a $$b$$ c".into())], "$$ 不是行内公式");
        assert_eq!(caption_parts("未闭合 $x"), vec![CaptionPart::Text("未闭合 $x".into())]);
        assert_eq!(caption_parts("跨行 $x\ny$"), vec![CaptionPart::Text("跨行 $x\ny$".into())], "公式不跨行");
        assert_eq!(caption_parts("空 $$ 对"), vec![CaptionPart::Text("空 $$ 对".into())]);
    }

    #[test]
    fn rich_caption_keeps_text_and_equation_sources() {
        let rich = caption_rich("图 1 $x^2$ 示意");
        let inlines: Vec<_> = rich
            .spans()
            .filter_map(|(_, m)| m.inline.as_ref().and_then(|i| i.equation().map(str::to_string)))
            .collect();
        assert_eq!(inlines, vec!["x^2".to_string()]);
        assert_eq!(rich.text, "图 1 \u{fffc} 示意");
        assert!(rich.runs.iter().map(|r| r.len).sum::<usize>() == rich.text.len());
        // KaTeX A formula that is refused stays as its source and isn't typeset.
        assert!(!crate::rich_text::math::valid("x^"));
        assert!(crate::rich_text::math::valid("x^2"));
    }

    #[test]
    fn captions_cover_tables_and_their_cells() {
        let image = Block::new(
            BlockKind::Image {
                src_kind: "src".into(),
                src: "a.png".into(),
                width: None,
                height: None,
                caption: Some("图注".into()),
                crop: None,
                share: None,
            },
            RichText::default(),
        );
        let mut cell = TableCell::empty();
        cell.blocks = vec![image];
        let table = Block::new(
            BlockKind::Table(Table {
                markdown_widths: None,
                col_widths: vec![100.],
                header_rows: 0,
                header_col: false,
                caption: Some("表注".into()),
                rows: vec![vec![cell]],
                nowrap: vec![],
            }),
            RichText::default(),
        );
        let found = captions_in(&table);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!((found[0].1, found[0].2.as_str()), (CaptionKind::Table, "表注"));
        assert_eq!((found[1].1, found[1].2.as_str()), (CaptionKind::Image, "图注"));
        // A table without a caption has an empty field too, so its placeholder has a place.
        let bare = Block::new(
            BlockKind::Table(Table {
                markdown_widths: None,
                col_widths: vec![100.],
                header_rows: 0,
                header_col: false,
                caption: None,
                rows: vec![vec![TableCell::empty()]],
                nowrap: vec![],
            }),
            RichText::default(),
        );
        assert_eq!(captions_in(&bare), vec![(bare.id, CaptionKind::Table, String::new())]);
    }
}
