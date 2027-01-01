//! A block's menu, opened from its handle.

use crate::design::menu::{PAD, ROW_H, SEP_H};
use crate::design::{Popover, TipExt};
use crate::editor::core::{Pos, Selection};
use crate::editor::menus;
use crate::editor::overlays::{MENU_W, at, menu_json, row, row_off};
use crate::editor::slash::{add_below_row, separator_h};
use crate::editor::toolbar::tool;
use crate::editor::view::{BlockSub, Editor, Menu};
use crate::model::{BlockId, BlockKind};
use fdl_core::editor::json::JsonFormat;
use gpui::prelude::FluentBuilder;
use gpui::*;

impl Editor {
    /// Handle (⋮⋮) click: select the block and open its menu; "+" opens the add panel.
    pub(crate) fn open_block_menu(&mut self, block: BlockId, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.slash = None;
        self.menu_hovered = false;
        if add {
            self.core.clear_block_sel();
            self.core.sel = Selection::caret(Pos::new(block, 0));
            // No autoSelect: nothing is highlighted until hover or ↑↓.
            self.menu = Some(Menu::Add { block, selected: usize::MAX });
            self.take_moment(cx);
            self.size_pick = (0, 0);
            self.slash_scroll.set_offset(Point::default());
        } else {
            // A handle of one of the selected blocks keeps them all: the menu acts on them.
            self.core.menu_targets(block);
            self.menu = Some(Menu::Block { block, sub: None });
        }
        cx.notify();
    }

    pub(crate) fn block_menu_action(
        &mut self,
        block: BlockId,
        act: BlockAct,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.extra.clear();
        self.menu = None;
        match act {
            BlockAct::Cut => {
                self.core.menu_targets(block);
                self.copy_selection(cx);
                self.core.delete_selected_blocks();
            }
            BlockAct::Copy => {
                self.core.menu_targets(block);
                self.copy_selection(cx);
            }
            BlockAct::Delete => {
                self.core.menu_targets(block);
                self.core.delete_selected_blocks();
            }
            BlockAct::Json(f) => {
                self.core.block_sel = None;
                self.core.sel = Selection::caret(Pos::new(block, 0));
                return self.format_json(f, window, cx);
            }
            BlockAct::Indent => {
                self.core.menu_targets(block);
                self.core.indent();
            }
            BlockAct::Outdent => {
                self.core.menu_targets(block);
                self.core.outdent();
            }
            BlockAct::Turn(kind) => {
                let kind = match kind {
                    BlockKind::Code { .. } => menus::code_block(&self.last_lang),
                    BlockKind::Callout { .. } => self.new_callout_kind(),
                    k => k,
                };
                // A callout's grid acts on its content; callout itself unwraps it.
                let children: Option<Vec<BlockId>> = self
                    .core
                    .block(block)
                    .filter(|b| matches!(b.kind, BlockKind::Callout { .. }))
                    .map(|b| b.children.iter().map(|c| c.id).collect());
                match children {
                    Some(ids) if matches!(kind, BlockKind::Callout { .. }) => self.core.unwrap_container(&ids),
                    Some(ids) => self.core.turn_into(&ids, kind),
                    None => {
                        let ids = self.core.menu_targets(block);
                        self.core.turn_into(&ids, kind)
                    }
                }
                self.core.clear_block_sel();
                // The caret lands in the block that was turned, not wherever it was before.
                let sel = self.core.sel;
                if sel.anchor.block != block || sel.head.block != block {
                    let end = self.core.text_of(block).map_or(0, |t| t.len());
                    self.core.sel = Selection::caret(Pos::new(block, end));
                }
            }
            BlockAct::DistributeCols => {
                self.core.table_distribute_in(block, None);
            }
            BlockAct::Caption => {
                self.core.clear_block_sel();
                self.core.cell_sel = None;
                self.tables.caption_open = Some((block, false));
                self.focus_caption(block, super::caption::CaptionKind::Table, window, cx);
                return;
            }
        }
        window.focus(&self.focus, cx);
        self.changed(window, cx);
    }
}

#[derive(Clone)]
pub(crate) enum BlockAct {
    Cut,
    Copy,
    Delete,
    Indent,
    Outdent,
    Turn(BlockKind),
    /// A code block's Format JSON / Compact JSON: the whole block.
    Json(JsonFormat),
    /// A table's columns all get the same width.
    DistributeCols,
    /// A table's Add caption / Edit caption: its caption line opens with the caret in it.
    Caption,
}

impl Editor {
    /// A click on a block's handle: opens its menu, or closes it when open.
    pub(super) fn toggle_block_menu(&mut self, id: BlockId, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        let open = match &self.menu {
            Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) => *block == id,
            _ => false,
        };
        if open {
            self.menu = None;
            self.core.clear_block_sel();
            cx.notify();
        } else {
            self.open_block_menu(id, add, window, cx);
        }
    }

    /// The block menu's top-left: under the block's handle, or (opened from the keyboard
    /// bar) over the bar's ⠿, its foot 4pt above the bar, as high as it is tall.
    pub(super) fn block_menu_origin(&self, block: BlockId) -> Option<Point<Pixels>> {
        let r = self.handle_rect(block, false)?;
        Some(point(r.left(), r.bottom() + px(4.)))
    }

    pub(super) fn block_menu(
        &self,
        block: BlockId,
        sub: Option<BlockSub>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let origin = self.block_menu_origin(block)?;
        let b = self.core.block(block)?;
        let kind = b.kind.clone();
        if matches!(kind, BlockKind::Table(_)) {
            return self.table_block_menu(block, sub, origin, cx);
        }
        let shape = menus::MenuShape::of(&kind);
        let act = |a: BlockAct| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                e.block_menu_action(block, a.clone(), window, cx);
            })
        };
        let set_sub = |s: Option<BlockSub>| {
            crate::design::sub_move(cx.listener(move |e: &mut Editor, _: &MouseMoveEvent, _, cx| {
                if let Some(Menu::Block { sub, .. }) = &mut e.menu
                    && *sub != s
                {
                    *sub = s;
                    cx.notify();
                }
            }))
        };
        // modal (Base UI): a press outside, its handle too, only closes it, as the handle's second click did
        let mut m = Popover::new("block-menu").menu().w(px(MENU_W)).modal(super::view::on_editor(cx, |e, cx| {
            e.menu = None;
            e.core.clear_block_sel();
            cx.notify();
        }));
        let mut turn = shape.turn_items();
        turn.retain(|t| !matches!((t.kind)(), BlockKind::Callout { .. }));
        if !turn.is_empty() {
            // A callout's grid shows what its content is, next to callout itself.
            let current = |k: &BlockKind| match &kind {
                BlockKind::Callout { .. } if !matches!(k, BlockKind::Callout { .. }) => {
                    !b.children.is_empty() && b.children.iter().all(|c| menus::same_kind(&c.kind, k))
                }
                _ => menus::same_kind(&kind, k),
            };
            let mut grid = div().flex().flex_wrap().gap_x(px(12.5)).gap_y(px(12.)).px(px(12.)).py(px(4.));
            for (i, it) in turn.iter().enumerate() {
                let k = (it.kind)();
                let active = current(&k);
                let (tip, keys, md) = (it.tip, it.keys, it.md);
                grid = grid.child(
                    tool(("turn", i), it.icon, active)
                        .tip_md(tip, keys, md)
                        .on_mouse_down(MouseButton::Left, act(BlockAct::Turn(k))),
                );
            }
            m = m.child(grid).child(separator_h().on_mouse_move(set_sub(None)));
        }
        // Grid: 2 rows of 24 + 12 gap + 4+4 padding, then a separator.
        let indent_y = PAD + if turn.is_empty() { 0. } else { 4. + 24. * 2. + 12. + 4. + SEP_H };
        // Text blocks get Indent and align and Color; the rest only indent.
        let (indent_icon, indent_label) = ("indent-increase", "Indent");
        m = m.child(
            row("bm-indent", indent_icon, indent_label, true, sub == Some(BlockSub::Indent))
                .on_mouse_move(set_sub(Some(BlockSub::Indent))),
        );
        let adding = matches!(sub, Some(BlockSub::Add(_)));
        m = m
            .child(separator_h().on_mouse_move(set_sub(None)))
            .child(
                row("bm-cut", "scissors", "Cut", false, false)
                    .on_mouse_move(set_sub(None))
                    .on_mouse_down(MouseButton::Left, act(BlockAct::Cut)),
            )
            .child(
                row("bm-copy", "copy", "Copy", false, false)
                    .on_mouse_move(set_sub(None))
                    .on_mouse_down(MouseButton::Left, act(BlockAct::Copy)),
            )
            .when(menu_json(&kind), |m| {
                use fdl_core::editor::json::JsonFormat;
                m.child(
                    row("bm-json", "indent-increase", "Format JSON", false, false)
                        .shortcut("⌥ + Shift + M")
                        .on_mouse_move(set_sub(None))
                        .on_mouse_down(MouseButton::Left, act(BlockAct::Json(JsonFormat::Pretty))),
                )
                .child(
                    row("bm-json-min", "indent-decrease", "Compact JSON", false, false)
                        .shortcut("⌥ + Shift + N")
                        .on_mouse_move(set_sub(None))
                        .on_mouse_down(MouseButton::Left, act(BlockAct::Json(JsonFormat::Compact))),
                )
            })
            .child(
                row("bm-del", "trash-2", "Delete", false, false)
                    .on_mouse_move(set_sub(None))
                    .on_mouse_down(MouseButton::Left, act(BlockAct::Delete)),
            )
            .child(separator_h().on_mouse_move(set_sub(None)))
            .child(add_below_row(adding, cx));
        let sub_el: Option<AnyElement> = match sub {
            Some(BlockSub::Indent) => {
                // Order: the three alignments, a divider, then indent /
                // outdent. Shortcuts show on the right; indent items
                // are greyed out when they wouldn't apply.
                let can_in = self.core.can_indent(block);
                let can_out = self.core.can_outdent(block);
                let indent_row = |id: &'static str,
                                  ic: &'static str,
                                  label: &'static str,
                                  keys: Option<&'static str>,
                                  enabled: bool,
                                  a: BlockAct| {
                    if enabled {
                        let r = row(id, ic, label, false, false).on_mouse_down(MouseButton::Left, act(a));
                        match keys {
                            Some(k) => r.shortcut(k),
                            None => r,
                        }
                    } else {
                        row_off(id, ic, label).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    }
                };
                Some(crate::design::beside_in(
                    MENU_W,
                    indent_y - crate::design::menu::place::SUB_RISE,
                    crate::design::menu::place::SUB_GAP,
                    Popover::new("bm-indent-sub")
                        .menu()
                        .submenu()
                        .w(px(MENU_W))
                        .child(indent_row(
                            "in-inc",
                            "indent-increase",
                            "Increase indent",
                            None,
                            can_in,
                            BlockAct::Indent,
                        ))
                        .child(indent_row(
                            "in-dec",
                            "indent-decrease",
                            "Decrease indent",
                            Some("Shift + Tab"),
                            can_out,
                            BlockAct::Outdent,
                        )),
                ))
            }
            _ => None,
        };
        let el = div()
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(m)
            .children(sub_el);
        Some(at(self.rel(origin), Anchor::TopLeft, el))
    }

    /// Top of the Add below row inside the handle menu (mirrors its layout).
    pub(super) fn block_menu_add_y(&self, block: BlockId) -> f32 {
        let Some(b) = self.core.block(block) else { return 0. };
        // Cut / Copy / Delete (and an attachment's Download on the web, a JSON or plain code block's
        // Format JSON / Compact JSON) sit between two separators.
        let rows = 3. + if menu_json(&b.kind) { 2. } else { 0. };
        let tail = SEP_H + ROW_H * rows + SEP_H;
        if matches!(b.kind, BlockKind::Table(_)) {
            return PAD + ROW_H + tail + ROW_H * 2. + SEP_H;
        }
        let shape = menus::MenuShape::of(&b.kind);
        let grid = if shape.turn_items().is_empty() { 0. } else { 4. + 24. * 2. + 12. + 4. + SEP_H };
        PAD + grid + ROW_H + tail
    }
}
