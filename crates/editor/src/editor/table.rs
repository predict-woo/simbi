//! Tables, whose cells are edited in place.

use fdl_core::{
    editor::table_ops::{CellSel, CellSelKind},
    model::{Align, BlockId, BlockKind, Table},
};
use gpui_kit::{
    component::{
        ActiveTheme as _,
        menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};

use super::Editor;
use crate::outline::{self, Role};

/// A change to a table's shape, at the cell it was asked for.
#[derive(Clone, Copy)]
enum Reshape {
    InsertRow(usize),
    InsertColumn(usize),
    DeleteRow(usize),
    DeleteColumn(usize),
}

impl Editor {
    pub(super) fn render_table(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(table) = self.core.table(id).cloned() else { return Empty.into_any_element() };
        let border = cx.theme().border;
        let rows: Vec<_> = (0..table.rows.len()).map(|row| self.render_row(id, &table, row, window, cx)).collect();
        let grid = div()
            .min_w_full()
            .border_1()
            .border_color(border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .children(rows);
        div().id(("table", id.0)).w_full().overflow_x_scroll().child(grid).into_any_element()
    }

    fn render_row(
        &mut self,
        id: BlockId,
        table: &Table,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_header = row < table.header_rows;
        let selected = self.core.selected_cells();
        let in_this = self.core.cell_sel.is_some_and(|selection| selection.table == id);
        let mut cells = Vec::with_capacity(table.ncols());
        for (column, cell) in table.rows[row].iter().enumerate() {
            if cell.is_covered() {
                continue;
            }
            let lines = outline::lines_in(&cell.blocks);
            let content: Vec<_> = lines
                .iter()
                .enumerate()
                .map(|(i, line)| {
                    let above = i.checked_sub(1).map(|above| &lines[above]);
                    let align = match self.core.block(line.id).map(|block| block.align) {
                        Some(Align::Center) => TextAlign::Center,
                        Some(Align::Right) => TextAlign::Right,
                        _ => TextAlign::Left,
                    };
                    if line.role == Role::Paragraph {
                        let role = if is_header { Role::TableHeader } else { Role::Paragraph };
                        self.render_text(line.id, &role, align, window, cx)
                    } else {
                        self.render_framed(line, above, window, cx)
                    }
                })
                .collect();
            let theme = cx.theme();
            let width = table.col_widths.get(column).copied().unwrap_or(Table::DEFAULT_WIDTH);
            let editor = cx.weak_entity();
            let (row_count, column_count) = (table.rows.len(), table.ncols());
            let cell = div()
                .id(("cell", (row * column_count + column) as u64))
                // Columns share the page by the length of their text.
                .flex_grow(width)
                .flex_basis(px(width))
                .min_w(px(64.))
                .px_3()
                .py_2()
                .when(column > 0, |cell| cell.border_l_1().border_color(theme.border))
                .when(is_header, |cell| cell.bg(theme.muted.opacity(0.6)))
                .when(in_this && selected.contains(&(row, column)), |cell| cell.bg(theme.selection.opacity(0.4)))
                .children(content);
            cells.push(if self.read_only {
                cell.into_any_element()
            } else {
                let size = (row_count, column_count);
                cell.context_menu(move |menu, _, _| cell_menu(menu, &editor, id, (row, column), size))
                    .into_any_element()
            });
        }
        div()
            .flex()
            .w_full()
            .when(row > 0, |line| line.border_t_1().border_color(cx.theme().border))
            .children(cells)
            .into_any_element()
    }

    fn reshape_table(&mut self, table: BlockId, change: Reshape, cx: &mut Context<Self>) {
        self.edit(cx, |core| {
            let mut delete = |kind: CellSelKind, cell: (usize, usize)| {
                core.select_cells(CellSel { table, anchor: cell, head: cell, kind });
                core.table_delete_selected();
            };
            match change {
                Reshape::DeleteRow(row) => delete(CellSelKind::Rows, (row, 0)),
                Reshape::DeleteColumn(column) => delete(CellSelKind::Cols, (0, column)),
                Reshape::InsertRow(at) => {
                    core.table_insert(table, false, at);
                    core.caret_in_cell(table, at, 0);
                }
                Reshape::InsertColumn(at) => {
                    core.table_insert(table, true, at);
                    core.caret_in_cell(table, 0, at);
                }
            }
            core.cell_sel = None;
        });
    }

    fn delete_table(&mut self, table: BlockId, cx: &mut Context<Self>) {
        if matches!(self.core.kind_of(table), Some(BlockKind::Table(_))) {
            self.edit(cx, |core| core.delete_block(table));
        }
    }
}

fn cell_menu(
    menu: PopupMenu,
    editor: &WeakEntity<Editor>,
    table: BlockId,
    (row, column): (usize, usize),
    (rows, columns): (usize, usize),
) -> PopupMenu {
    let item = |label: &'static str, change: Reshape| {
        let editor = editor.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = editor.update(cx, |editor, cx| editor.reshape_table(table, change, cx));
        })
    };
    let editor = editor.clone();
    menu.item(item("Insert Row Above", Reshape::InsertRow(row)))
        .item(item("Insert Row Below", Reshape::InsertRow(row + 1)))
        .item(item("Insert Column Left", Reshape::InsertColumn(column)))
        .item(item("Insert Column Right", Reshape::InsertColumn(column + 1)))
        .separator()
        .item(item("Delete Row", Reshape::DeleteRow(row)).disabled(rows == 1))
        .item(item("Delete Column", Reshape::DeleteColumn(column)).disabled(columns == 1))
        .item(PopupMenuItem::new("Delete Table").on_click(move |_, _, cx| {
            let _ = editor.update(cx, |editor, cx| editor.delete_table(table, cx));
        }))
}
