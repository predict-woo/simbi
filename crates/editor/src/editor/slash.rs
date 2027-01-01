//! The "/" menu: what it offers, how it is walked with the keyboard, and what each item puts in.

use crate::design::menu::{LABEL_H, PAD, ROW_H};
use crate::design::{MenuItem, MenuLabel, MenuSeparator, Pointer, Popover, TipExt, color, icon};
use crate::editor::core::{Pos, Selection, TITLE};
use crate::editor::menus;
use crate::editor::menus::{SLASH_ITEMS, SlashKind};
use crate::editor::overlays::{MENU_W, at, at_beside, row};
use crate::editor::toolbar::{picker_height, picker_width, tool};
use crate::editor::view::{BlockSub, Editor, Menu, Slash, looks_like_url};
use crate::model::{Block, BlockKind, ColorName, RichText, Table, TableCell};
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;

impl Editor {
    pub(super) fn sync_slash(&mut self) {
        let Some(s) = self.slash.clone() else { return };
        let sel = self.core.sel;
        let text = self.core.text_of(s.block).map(|t| t.text.clone()).unwrap_or_default();
        let close = !sel.is_collapsed()
            || self.core.in_block_mode()
            || sel.head.block != s.block
            || sel.head.offset < s.start
            || sel.head.offset > text.len()
            || !matches!(text.get(s.trigger..s.start), Some("/") | Some("、"))
            || text.get(s.start..sel.head.offset).is_none_or(|q| q.ends_with("  ") || looks_like_url(q));
        if close {
            self.slash = None;
            return;
        }
        let n = self.slash_results().len();
        if let Some(s) = &mut self.slash {
            s.selected = s.selected.min(n.saturating_sub(1));
        }
    }

    pub(crate) fn slash_query(&self) -> String {
        let Some(s) = &self.slash else { return String::new() };
        let text = self.core.text_of(s.block).map(|t| t.text.as_str()).unwrap_or("");
        text.get(s.start..self.core.sel.head.offset).unwrap_or("").to_string()
    }

    /// Matching items in display order: grouped under their group title,
    /// groups ordered by their best hit.
    pub(crate) fn slash_results(&self) -> Vec<usize> {
        let ranked = if self.slash.is_some() {
            crate::editor::menus::filter_slash(&self.slash_query())
        } else {
            (0..crate::editor::menus::SLASH_ITEMS.len()).collect()
        };
        let (grid, with_text) = (self.slash_grid(), self.slash_grid_text());
        let ranked: Vec<usize> = ranked
            .into_iter()
            .filter(|i| self.moment.is_some() || SLASH_ITEMS[*i].kind != SlashKind::Timestamp)
            .filter(|i| {
                crate::editor::menus::SLASH_ITEMS[*i].group != 0
                    || crate::editor::menus::basic_visible(crate::editor::menus::SLASH_ITEMS[*i].kind, grid, with_text)
            })
            .collect();
        let mut groups: Vec<usize> = vec![];
        for i in &ranked {
            let g = crate::editor::menus::SLASH_ITEMS[*i].group;
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        groups
            .iter()
            .flat_map(|g| ranked.iter().copied().filter(move |i| crate::editor::menus::SLASH_ITEMS[*i].group == *g))
            .collect()
    }

    /// The "+" panel, and the slash menu before anything is typed after "/",
    /// pack the basic group into one icon grid; a filtered list stays flat.
    pub(crate) fn slash_grid(&self) -> bool {
        match &self.slash {
            Some(_) => self.slash_query().is_empty(),
            None => matches!(self.menu, Some(Menu::Add { .. }) | Some(Menu::Block { sub: Some(BlockSub::Add(_)), .. })),
        }
    }

    /// Whether the grid offers Text: not on an empty line, where the block
    /// already is one.
    pub(crate) fn slash_grid_text(&self) -> bool {
        match &self.slash {
            Some(s) => self.core.text_of(s.block).is_some_and(|t| t.text.len() > s.start - s.trigger),
            None => matches!(self.menu, Some(Menu::Block { .. })),
        }
    }

    pub(super) fn maybe_open_slash(&mut self, trigger_len: usize, cx: &App) {
        let h = self.core.sel.head;
        if h.block == TITLE || self.core.is_code(h.block) || h.offset < trigger_len {
            return;
        }
        if !self.core.kind_of(h.block).is_some_and(|k| k.has_text()) {
            return;
        }
        let trigger = h.offset - trigger_len;
        let text = &self.core.text_of(h.block).unwrap().text;
        let before = &text[..trigger];
        if before.is_empty() || before.ends_with(char::is_whitespace) {
            self.take_moment(cx);
            self.slash = Some(Slash { block: h.block, trigger, start: h.offset, selected: 0, pick: false });
            self.slash_scroll.set_offset(Point::default());
        }
    }

    /// Keys while the slash menu or the "+" panel is open. Returns true when consumed.
    pub(super) fn list_menu_key(&mut self, key: ListKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.mention.is_some() {
            return match key {
                ListKey::Up | ListKey::Down => {
                    self.mention_key(Some(matches!(key, ListKey::Up)), false, false, window, cx)
                }
                ListKey::Enter => self.mention_key(None, true, false, window, cx),
                ListKey::Close | ListKey::Left | ListKey::Right => false,
                ListKey::CloseAndPass => {
                    self.mention = None;
                    false
                }
            };
        }
        let add = matches!(self.menu, Some(Menu::Add { .. }));
        if self.slash.is_none() && !add {
            return false;
        }
        // While the input method composes, its keys are its own (Enter commits the letters); the
        // menu keeps the match for the Enter after.
        if self.marked.is_some() && self.slash.is_some() {
            return false;
        }
        let grid = self.slash_grid();
        let results = self.slash_results();
        let n = results.len();
        let cur = match (&self.slash, &self.menu) {
            (Some(s), _) => s.selected,
            (None, Some(Menu::Add { selected, .. })) => *selected,
            _ => 0,
        };
        let set = |e: &mut Editor, v: usize| {
            if let Some(s) = &mut e.slash {
                s.selected = v;
                s.pick = false;
            } else if let Some(Menu::Add { selected, .. }) = &mut e.menu {
                *selected = v;
            }
            // Children of the scrolled list are group titles and items interleaved;
            // the icon grid holds the whole basic group.
            let mut child = 0;
            let mut last = usize::MAX;
            for (k, i) in results.iter().enumerate() {
                let g = crate::editor::menus::SLASH_ITEMS[*i].group;
                if g != last {
                    last = g;
                    child += 1;
                }
                if k == v {
                    break;
                }
                if !(grid && g == 0) {
                    child += 1;
                }
            }
            if grid && results.get(v).is_some_and(|i| crate::editor::menus::SLASH_ITEMS[*i].group > 0) {
                child += 1;
            }
            e.slash_scroll.scroll_to_item(child);
        };
        // The icon grid (rows of GRID_COLS, then the list): ← / → step through
        // items in order, ↑ / ↓ move a whole row inside the grid.
        let cells = if grid {
            results.iter().take_while(|i| crate::editor::menus::SLASH_ITEMS[**i].group == 0).count()
        } else {
            0
        };
        let (prev, next) = (
            if cur >= n { n.saturating_sub(1) } else { (cur + n - 1) % n.max(1) },
            if cur >= n { 0 } else { (cur + 1) % n.max(1) },
        );
        // In the filtered list → on Table or columns opens its size picker, ← shuts it.
        let sized = results.get(cur).is_some_and(|i| {
            matches!(crate::editor::menus::SLASH_ITEMS[*i].kind, crate::editor::menus::SlashKind::Table)
        });
        if let Some(s) = self.slash.as_mut().filter(|_| !grid && !add) {
            match key {
                ListKey::Right if sized => {
                    s.pick = true;
                    cx.notify();
                    return true;
                }
                ListKey::Left if s.pick => {
                    s.pick = false;
                    cx.notify();
                    return true;
                }
                _ => {}
            }
        }
        let key = match key {
            ListKey::Left | ListKey::Right if !grid => ListKey::Close,
            k => k,
        };
        match key {
            _ if n == 0 && matches!(key, ListKey::Up | ListKey::Down | ListKey::Left | ListKey::Right) => {}
            ListKey::Left => set(self, prev),
            ListKey::Right => set(self, next),
            // Up: a row up in the grid; from the list's first item, back to the
            // grid's last row; from the grid's top row, around to the last item.
            ListKey::Up if cur < cells => set(
                self,
                if cur >= crate::editor::menus::GRID_COLS { cur - crate::editor::menus::GRID_COLS } else { n - 1 },
            ),
            ListKey::Up if cur == cells && cells > 0 => {
                set(self, (cells - 1) / crate::editor::menus::GRID_COLS * crate::editor::menus::GRID_COLS)
            }
            ListKey::Up => set(self, prev),
            // Down: a row down in the grid; from its last row, into the list.
            ListKey::Down if cur < cells => set(
                self,
                if cur + crate::editor::menus::GRID_COLS < cells {
                    cur + crate::editor::menus::GRID_COLS
                } else if cells < n {
                    cells
                } else {
                    0
                },
            ),
            ListKey::Down => set(self, next),
            ListKey::Enter => match results.get(cur) {
                Some(i) => {
                    let kind = crate::editor::menus::SLASH_ITEMS[*i].kind;
                    self.run_slash(kind, window, cx);
                    return true;
                }
                // Nothing matches: Enter is the page's again (a new line), the menu gone.
                None if !add => {
                    self.slash = None;
                    cx.notify();
                    return false;
                }
                None => {
                    self.slash = None;
                    self.menu = None;
                }
            },
            ListKey::Close => {
                self.slash = None;
                if add {
                    self.menu = None;
                }
            }
            ListKey::CloseAndPass => {
                self.slash = None;
                if add {
                    self.menu = None;
                }
                cx.notify();
                return false;
            }
        }
        cx.notify();
        true
    }

    /// Remembers the moment an insert menu opens, which is what its timestamp is about.
    pub(super) fn take_moment(&mut self, cx: &App) {
        self.moment = self.options.current_moment.as_ref().and_then(|current| current(cx));
    }

    pub(crate) fn new_callout_kind(&self) -> BlockKind {
        // The last callout colours, and the last picked emoji (else a
        // random one).
        let s = crate::editor::emoji::callout_setting();
        let mut k = crate::editor::menus::callout(s.emoji.as_deref());
        if let BlockKind::Callout { bg: b, border: bo, .. } = &mut k
            && (s.bg.is_some() || s.border.is_some())
        {
            *b = s.bg.map(ColorName);
            *bo = s.border.map(ColorName);
        }
        k
    }

    /// Run a slash / "+" item at the caret.
    pub(crate) fn run_slash(&mut self, kind: SlashKind, window: &mut Window, cx: &mut Context<Self>) {
        self.run_slash_sized(kind, None, window, cx)
    }

    /// `size` is the (rows, cols) picked in the "+" panel's size picker.
    pub(crate) fn run_slash_sized(
        &mut self,
        kind: SlashKind,
        size: Option<(usize, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.extra.clear();
        if let Some(s) = self.slash.take() {
            let end = self.core.sel.head.offset.max(s.start);
            self.core.sel = Selection { anchor: Pos::new(s.block, s.trigger), head: Pos::new(s.block, end) };
            self.core.delete_selection();
        }
        // Add below runs the item on a fresh line under the block.
        if let Some(Menu::Block { block, sub: Some(BlockSub::Add(_)) }) = self.menu {
            self.core.clear_block_sel();
            let b = Block::text("");
            let id = b.id;
            self.core.checkpoint(crate::editor::core::EditKind::Other);
            self.core.insert_after(block, b);
            self.menu = Some(Menu::Add { block: id, selected: 0 });
        }
        if let Some(Menu::Add { block, .. }) = self.menu {
            self.core.clear_block_sel();
            self.core.sel = Selection::caret(Pos::new(block, 0));
        }
        self.menu = None;
        self.hover = None;
        let id = self.core.sel.head.block;
        let empty = self
            .core
            .block(id)
            .is_some_and(|b| matches!(b.kind, BlockKind::Text) && b.text.is_empty() && b.children.is_empty());
        let turn = match kind {
            SlashKind::Text => Some(BlockKind::Text),
            SlashKind::Heading(l) => Some(crate::editor::menus::heading(l)),
            SlashKind::Ordered => Some(BlockKind::Ordered { seq: None }),
            SlashKind::Bullet => Some(BlockKind::Bullet),
            SlashKind::Todo => Some(BlockKind::Todo { done: false }),
            SlashKind::Code => Some(crate::editor::menus::code_block(&self.last_lang)),
            SlashKind::Quote => Some(BlockKind::Quote),
            SlashKind::Callout => Some(self.new_callout_kind()),
            _ => None,
        };
        if let Some(k) = turn {
            if empty {
                self.core.turn_into(&[id], k);
            } else {
                let container = matches!(k, BlockKind::Quote | BlockKind::Callout { .. });
                let b = if container {
                    Block::new(k, RichText::default()).with_children(vec![Block::text("")])
                } else {
                    Block::new(k, RichText::default())
                };
                let child = b.children.first().map(|c| c.id);
                let nid = self.core.insert_block(b);
                self.core.sel = Selection::caret(Pos::new(child.unwrap_or(nid), 0));
            }
            return self.changed(window, cx);
        }
        match kind {
            SlashKind::Formula => {
                if let Some(p) = self.core.insert_equation("") {
                    self.changed(window, cx);
                    return self.open_equation_editor(p, window, cx);
                }
            }
            SlashKind::Divider => {
                let k = BlockKind::Divider;
                let nid = self.core.insert_block(Block::new(k, RichText::default()));
                let p = self.core.ensure_paragraph_after(nid);
                self.core.sel = Selection::caret(Pos::new(p, 0));
            }
            SlashKind::Table => {
                let (rows, cols) = size.unwrap_or((3, 3));
                self.insert_table(rows, cols)
            }
            SlashKind::Timestamp => {
                if let Some(moment) = self.moment.take() {
                    self.core.insert_text(&format!("[[{moment}]]"));
                }
            }
            SlashKind::Image => self.pick_image(window, cx),
            SlashKind::Link => {
                let h = self.core.sel.head;
                self.open_link_panel(h.block, h.offset..h.offset, false, window, cx);
            }
            _ => {}
        }
        self.changed(window, cx);
    }

    fn insert_table(&mut self, rows: usize, cols: usize) {
        let t = Table {
            markdown_widths: None,
            col_widths: vec![100.; cols],
            // A table in Markdown always begins with one.
            header_rows: 1,
            header_col: false,
            caption: None,
            rows: (0..rows).map(|_| (0..cols).map(|_| TableCell::empty()).collect()).collect(),
            nowrap: vec![],
        };
        let first = t.rows[0][0].blocks[0].id;
        let nid = self.core.insert_block(Block::new(BlockKind::Table(t), RichText::default()));
        self.core.ensure_paragraph_after(nid);
        self.core.sel = Selection::caret(Pos::new(first, 0));
    }

    pub(super) fn on_insert_divider(
        &mut self,
        _: &crate::editor::keymap::InsertDivider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.extra.clear();
        if self.guard(window, cx) {
            self.core.clear_block_sel();
            self.run_slash(SlashKind::Divider, window, cx);
        }
    }

    pub(super) fn on_insert_table(
        &mut self,
        _: &crate::editor::keymap::InsertTable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.core.extra.clear();
        if self.guard(window, cx) {
            self.core.clear_block_sel();
            self.run_slash(SlashKind::Table, window, cx);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ListKey {
    Up,
    Down,
    /// ← / →: step through the icon grid; elsewhere they close the menu.
    Left,
    Right,
    Enter,
    Close,
    CloseAndPass,
}

const SLASH_W: f32 = crate::design::menu_w::MD;

const SLASH_MAX_H: f32 = 351.;

/// Add below ›: hovering opens the insert panel next to the handle menu.
pub(super) fn add_below_row(open: bool, cx: &Context<Editor>) -> MenuItem {
    row("bm-add", "square-plus", "Add below", true, open)
        .on_mouse_move(crate::design::sub_move(cx.listener(|e: &mut Editor, _: &MouseMoveEvent, _, cx| {
            if let Some(Menu::Block { sub, .. }) = &mut e.menu
                && !matches!(sub, Some(BlockSub::Add(_)))
            {
                *sub = Some(BlockSub::Add(usize::MAX));
                e.take_moment(cx);
                e.size_pick = (0, 0);
                e.slash_scroll.set_offset(Point::default());
                cx.notify();
            }
        })))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Split the basic grid into rows of 6, a plain 6-column grid, so items
/// just flow with no forced breaks.
fn grid_rows<T>(cells: Vec<(menus::SlashKind, T)>) -> Vec<Vec<T>> {
    let mut rows: Vec<Vec<T>> = vec![];
    for (_, c) in cells {
        match rows.last_mut() {
            Some(r) if r.len() < menus::GRID_COLS => r.push(c),
            _ => rows.push(vec![c]),
        }
    }
    rows
}

/// A menu separator that can take the pointer (leaving a submenu's row).
pub(super) fn separator_h() -> Div {
    div().flex_none().child(MenuSeparator::new())
}

fn group_title(t: &str) -> MenuLabel {
    MenuLabel::new(t)
}

impl Editor {
    /// The menu, plus the size picker when one is open.
    pub(super) fn slash_menu(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        self.slash_menu_into(window, cx, &mut out);
        out
    }

    fn slash_menu_into(&self, window: &Window, cx: &mut Context<Self>, out: &mut Vec<AnyElement>) -> Option<()> {
        // `beside`: the handle menu's Add below row (its top-left in window
        // coordinates); the panel opens right next to the menu.
        let (anchor_top, anchor_bottom, selected, beside) = match (&self.slash, &self.menu) {
            (Some(s), _) => {
                let (p, lh) = self.point_of(Pos::new(s.block, s.trigger))?;
                (p, point(p.x, p.y + lh), s.selected, None)
            }
            (None, Some(Menu::Add { block, selected })) => {
                let r = self.handle_rect(*block, true)?;
                (point(r.right() + px(4.), r.top()), point(r.right() + px(4.), r.top()), *selected, None)
            }
            (None, Some(Menu::Block { block, sub: Some(BlockSub::Add(selected)) })) => {
                let o = self.block_menu_origin(*block)?;
                let p = point(o.x + px(MENU_W), o.y + px(self.block_menu_add_y(*block)));
                (p, p, *selected, Some(p))
            }
            _ => return None,
        };
        // Tiled (the insert menu's look) when the pane has room for three columns, else the list. It hangs
        // off what opened it (`design::hang`): the caret's line for "/", the "+" button, or beside
        // the block menu for Add below.
        let results = self.slash_results();
        let grid_basic = self.slash_grid();
        // The menu goes under the line when that leaves it room, else over it, and is no taller than
        // where it went.
        let vh = f32::from(window.viewport_size().height);
        let (floor, ceiling) = (vh - 8., 8.);
        let below = floor - f32::from(anchor_bottom.y);
        let over = below < 240. && f32::from(anchor_top.y) - ceiling > below;
        let max_h = SLASH_MAX_H.min(if over { f32::from(anchor_top.y) - ceiling } else { below }).max(ROW_H * 2.);
        // the scrollbar's lane, while the menu scrolls, widens it: the rows keep their width
        let lane = self.slash_bar.room(PAD);
        let mut list = self.slash_bar.make_room(
            div()
                .id("slash-list")
                .w(px(SLASH_W))
                .max_h(px(max_h))
                .overflow_y_scroll()
                .track_scroll(&self.slash_scroll)
                .py(px(PAD))
                .flex()
                .flex_col(),
            PAD,
        );
        let hover_sel = |n: usize| {
            crate::design::sub_move(cx.listener(move |e: &mut Editor, _: &MouseMoveEvent, _, cx| {
                let cur = match (&mut e.slash, &mut e.menu) {
                    (Some(s), _) => &mut s.selected,
                    (None, Some(Menu::Add { selected, .. })) => selected,
                    (None, Some(Menu::Block { sub: Some(BlockSub::Add(selected)), .. })) => selected,
                    _ => return,
                };
                if *cur != n {
                    *cur = n;
                    e.size_pick = (0, 0);
                    cx.notify();
                }
            }))
        };
        // In the "+" panel Table and columns open a size picker instead of inserting.
        let add_panel = self.slash.is_none();
        // In the "/" menu → asks for it (`Slash::pick`); button opens its type menu in both.
        let picking = add_panel || self.slash.as_ref().is_some_and(|s| s.pick);
        let has_picker = |k: menus::SlashKind| picking && k == menus::SlashKind::Table;
        let mut picker_at: Option<(menus::SlashKind, f32)> = None;
        let run = |kind: menus::SlashKind| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                e.run_slash(kind, window, cx);
            })
        };
        let mut last_group = usize::MAX;
        let mut content_h: f32 = 2. * PAD;
        // Basic group as one 6-per-row grid of 24px icon buttons
        // (spread across the 214px row, 12px between rows, 8px under the grid).
        let mut grid: Option<Vec<(menus::SlashKind, AnyElement)>> = None;
        // Rows hold 6 and Divider always starts a new one; short rows are padded
        // so every row keeps the same columns.
        let grid_el = |cells: Vec<(menus::SlashKind, AnyElement)>| {
            let mut rows = div().flex_none().mb(px(8.)).px(px(PAD + 4.)).flex().flex_col().gap(px(12.));
            for r in grid_rows(cells) {
                let pad = 6 - r.len();
                rows = rows
                    .child(div().flex().justify_between().children(r).children((0..pad).map(|_| div().size(px(24.)))));
            }
            rows
        };
        let grid_h = |kinds: &[menus::SlashKind]| {
            let n = grid_rows(kinds.iter().map(|k| (*k, ())).collect()).len() as f32;
            24. * n + 12. * (n - 1.).max(0.) + 8.
        };
        for (n, i) in results.iter().enumerate() {
            let it = &SLASH_ITEMS[*i];
            if it.group != last_group {
                last_group = it.group;
                if let Some(g) = grid.take() {
                    list = list.child(grid_el(g));
                }
                list = list.child(group_title(menus::GROUPS[it.group].title));
                content_h += LABEL_H;
                if grid_basic && it.group == 0 {
                    grid = Some(vec![]);
                    let kinds: Vec<menus::SlashKind> =
                        results.iter().map(|i| &SLASH_ITEMS[*i]).filter(|it| it.group == 0).map(|it| it.kind).collect();
                    content_h += grid_h(&kinds);
                }
            }
            let kind = it.kind;
            if let Some(g) = &mut grid {
                let (keys, md) = menus::basic_tip(kind);
                g.push((
                    kind,
                    tool(("slash", n), it.icon, n == selected)
                        .tip_md(it.label, keys, md)
                        .on_mouse_move(hover_sel(n))
                        .on_mouse_down(MouseButton::Left, run(kind))
                        .into_any_element(),
                ));
                continue;
            }
            let sub = has_picker(kind);
            if sub && n == selected {
                picker_at = Some((kind, content_h - PAD));
            }
            content_h += ROW_H;
            list = list.child(
                MenuItem::new(("slash", n))
                    .leading(icon(it.icon, 16., crate::theme::c(it.color)))
                    .label(it.label)
                    .submenu(sub)
                    .selected(n == selected)
                    .open(sub && n == selected)
                    .on_mouse_move(hover_sel(n))
                    .when(!sub, |d| d.on_mouse_down(MouseButton::Left, run(kind)))
                    .when(sub, |d| d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())),
            );
        }
        if let Some(g) = grid.take() {
            list = list.child(grid_el(g));
        }
        if results.is_empty() {
            content_h += ROW_H;
            list = list.child(
                div()
                    .flex_none()
                    .h(px(ROW_H))
                    .px(px(PAD + 8.))
                    .flex()
                    .items_center()
                    .text_color(color::muted_foreground())
                    .child("No results found"),
            );
        }
        let view_h = content_h.min(max_h);
        // The shared scrollbar (shadcn's ScrollArea): shows while the pointer is over the menu or it scrolls.
        let thumb = self.slash_bar.render(&self.slash_scroll);
        // beside the handle menu's Add below it is that row's submenu
        let menu = Popover::new("slash-menu")
            .when(beside.is_some(), |d| d.submenu())
            .relative()
            .w(px(SLASH_W + lane))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(list)
            .child(thumb);
        // The picker hangs 4pt off the menu's side (as submenus do), centred on its row: it goes
        // with the menu, wherever that landed, and is kept inside the window (`design::beside`).
        let picker = picker_at.map(|(kind, row_top)| {
            let (picker, ph) = (self.size_picker(kind, cx).into_any_element(), picker_height(kind));
            let off = -f32::from(self.slash_scroll.offset().y);
            crate::design::beside_in(
                SLASH_W + lane,
                row_top - off + ROW_H / 2. - ph / 2.,
                4.,
                div().relative().child(picker).child(crate::design::submenu_area()),
            )
        });
        let el = div().relative().child(menu).children(picker);
        out.push(if let Some(p) = beside {
            // The panel's padding lines up with the row's top, inside the window; right next to the
            // block menu, or on its left when the right has no room.
            let top = (f32::from(p.y) - PAD).min(floor - view_h).max(ceiling);
            at_beside(Bounds::new(self.rel(point(p.x - px(MENU_W), px(top))), size(px(MENU_W), px(0.))), 0., el)
        } else if over {
            at(self.rel(anchor_top), Anchor::BottomLeft, el)
        } else {
            // The menu hangs right off the line box, no gap.
            at(self.rel(anchor_bottom), Anchor::TopLeft, el)
        });
        Some(())
    }

    /// The insert-size picker: 9×9 for Table, 1×5 for columns.
    /// Hovering a cell picks rows × cols; leaving the grid resets to 0 × 0;
    /// a click inserts unless the pick is within the default counts.
    fn size_picker(&self, kind: menus::SlashKind, cx: &mut Context<Self>) -> Popover {
        let table = kind == menus::SlashKind::Table;
        let (title, rows, cols, def) =
            if table { ("Insert a rich text table", 9, 9, (0, 0)) } else { ("Choose number of columns", 1, 5, (1, 1)) };
        let (r, c) = self.size_pick;
        let disabled = r <= def.0 && c <= def.1;
        let cell_h = if rows == 1 { 80. } else { 24. };
        let mut grid = div()
            .id("size-grid")
            .mx(px(12.))
            .mb(px(12.))
            .cursor_control()
            .on_hover(cx.listener(|e, hovered: &bool, _, cx| {
                if !*hovered && e.size_pick != (0, 0) {
                    e.size_pick = (0, 0);
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _, window, cx| {
                let (r, c) = e.size_pick;
                if r > def.0 || c > def.1 {
                    e.run_slash_sized(kind, Some((r, c)), window, cx);
                }
            }));
        for i in 0..rows {
            let mut line = div().flex().h(px(cell_h)).when(i > 0, |d| d.mt(px(6.)));
            for j in 0..cols {
                let (ri, cj) = (i + 1, j + 1);
                let (bg, border) = if ri <= def.0 && cj <= def.1 {
                    (Theme::size_cell_disabled(), Theme::size_cell_disabled())
                } else if !disabled && ri <= r && cj <= c {
                    (Theme::size_cell_active(), Theme::size_cell_active())
                } else {
                    (Theme::size_cell(), Theme::size_cell_border())
                };
                line = line.child(
                    div()
                        .id(("size-cell", i * cols + j))
                        .flex_1()
                        .h(px(cell_h))
                        .when(j + 1 < cols, |d| d.mr(px(6.)))
                        .bg(bg)
                        .border_2()
                        .border_color(border)
                        .when(ri <= def.0 && cj <= def.1, |d| d.cursor(CursorStyle::OperationNotAllowed))
                        .on_mouse_move(cx.listener(move |e, _: &MouseMoveEvent, _, cx| {
                            if e.size_pick != (ri, cj) {
                                e.size_pick = (ri, cj);
                                cx.notify();
                            }
                        })),
                );
            }
            grid = grid.child(line);
        }
        let count = if table { format!("{c} x {r}") } else { c.to_string() };
        Popover::new("size-picker")
            .w(px(picker_width(cols)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .my(px(12.))
                    .px(px(12.))
                    .h(px(20.))
                    .flex()
                    .justify_between()
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .text_color(color::muted_foreground())
                    .child(title)
                    .child(
                        div()
                            .flex_none()
                            .w(px(36.))
                            .ml(px(8.))
                            .text_color(color::foreground())
                            .when(disabled, |d| d.opacity(0.))
                            .child(count),
                    ),
            )
            .child(grid)
    }
}
