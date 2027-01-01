//! Contents written in the page: a line with only `[TOC]`, as Typora writes it, is drawn as the
//! page's headings. The document keeps the line as it is (so does the file): with the caret in it, or in a
//! page without headings, it shows as the words it is.

use super::core::{Pos, Selection, TITLE};
use super::view::Editor;
use crate::editor::block::R;
use crate::model::{Block, BlockId};
use crate::theme::Theme;
use gpui::{prelude::FluentBuilder, *};
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};

/// A level's indent, in ems of the page's text.
const INDENT: f32 = 1.5;

impl Editor {
    /// Whether `b` is drawn as the page's headings now.
    pub(super) fn toc_shown(&self, b: &Block, focused: bool) -> bool {
        b.is_toc() && self.cat_entries.len() > 1 && !(focused && !self.read_only && self.core.sel.head.block == b.id)
    }

    /// The rows of the `[TOC]` lines measure again as the headings change, and as the caret comes and goes.
    pub(super) fn toc_nonces(&mut self, focused: bool) -> Vec<(BlockId, u64)> {
        if self.tocs.0 != Some(self.core.generation) && self.plain_since(self.tocs.0) {
            self.tocs.0 = Some(self.core.generation);
        }
        if self.tocs.0 != Some(self.core.generation) {
            let mut ids = vec![];
            self.core.doc.for_each_block(|b| {
                if b.is_toc() {
                    ids.push(b.id)
                }
            });
            self.tocs = (Some(self.core.generation), ids);
        }
        if self.tocs.1.is_empty() {
            return vec![];
        }
        let mut h = FxHasher::default();
        self.cat_entries.iter().for_each(|e| (&e.text, e.level).hash(&mut h));
        let n = h.finish();
        self.tocs
            .1
            .iter()
            .filter_map(|id| self.core.block(*id))
            .filter(|b| self.toc_shown(b, focused))
            .map(|b| (b.id, n ^ (b.id.0 | 1).wrapping_mul(0x746f_6321)))
            .collect()
    }
}

impl R<'_> {
    /// The page's headings, a press on one going to it; a press beside them edits the line.
    pub(super) fn toc(&self, b: &Block, size: f32, line_height: f32, cx: &mut Context<Editor>) -> AnyElement {
        let id = b.id;
        div()
            .id(("toc", id.0))
            .w_full()
            .flex()
            .flex_col()
            .text_size(px(size))
            .line_height(px(line_height))
            .when(!self.ed.read_only, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&e.focus, cx);
                        e.menu = None;
                        e.core.block_sel = None;
                        e.core.cell_sel = None;
                        e.core.sel = Selection::caret(Pos::new(id, e.core.len_of(id)));
                        cx.notify();
                    }),
                )
            })
            .children(self.ed.cat_entries.iter().filter(|e| e.id != TITLE).enumerate().map(|(i, h)| {
                let to = h.id;
                div().pl(px((h.level.max(1) - 1) as f32 * INDENT * size)).flex().child(
                    div()
                        .id(("toc-row", (id.0 << 16) ^ i as u64))
                        .min_w_0()
                        .cursor_pointer()
                        .text_color(Theme::link())
                        .hover(|s| s.text_color(Theme::link_hover()).underline())
                        .child(h.text.clone())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |e, _, _, cx| e.go_to_heading(to, cx))),
                )
            }))
            .into_any_element()
    }
}
