//! Tables, whose cells are edited in place.

mod columns;

use std::{collections::HashMap, rc::Rc};

use fdl_core::{
    editor::table_ops::{CellSel, CellSelKind},
    model::{BlockId, BlockKind, Table},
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
use crate::{
    outline::{self, Line, Role},
    style,
    text::TextStyle,
};
use columns::{CELL_INSET, Column};

/// What the rows of each table have in common.
#[derive(Default)]
pub(super) struct Tables(HashMap<BlockId, TableLayout>);

#[derive(Default)]
struct TableLayout {
    /// None until the next row is drawn.
    columns: Option<Rc<[Column]>>,
    scroll: ScrollHandle,
}

impl Tables {
    pub fn content_changed(&mut self) {
        for layout in self.0.values_mut() {
            layout.columns = None;
        }
    }

    fn layout(
        &mut self,
        id: BlockId,
        table: &Table,
        style: &TextStyle,
        window: &Window,
    ) -> (Rc<[Column]>, ScrollHandle) {
        let layout = self.0.entry(id).or_default();
        let columns = layout.columns.get_or_insert_with(|| columns::measure(table, style, window).into());
        (columns.clone(), layout.scroll.clone())
    }
}

/// A change to a table's shape, at the cell it was asked for.
#[derive(Clone, Copy)]
enum Reshape {
    InsertRow(usize),
    InsertColumn(usize),
    DeleteRow(usize),
    DeleteColumn(usize),
}

impl Editor {
    pub(super) fn render_table_row(
        &mut self,
        id: BlockId,
        row: usize,
        is_last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(table) = self.core.table(id) else { return Empty.into_any_element() };
        let style = style::text_style(&Role::TableHeader, cx);
        let (columns, scroll) = self.tables.layout(id, table, &style, window);
        let is_header = row < table.header_rows;
        let size = (table.rows.len(), table.ncols());
        let cells = table.rows.get(row).into_iter().flatten().enumerate().filter(|(_, cell)| !cell.is_covered());
        let cells: Vec<_> = cells.map(|(column, cell)| (column, outline::lines_in(&cell.blocks))).collect();
        let selected = match self.core.cell_sel {
            Some(selection) if selection.table == id => self.core.selected_cells(),
            _ => Vec::new(),
        };

        let mut drawn = Vec::with_capacity(cells.len());
        for (column, lines) in cells {
            let content = self.render_cell(&lines, is_header, window, cx);
            let theme = cx.theme();
            let Column { word, line } = columns.get(column).copied().unwrap_or_default();
            let cell = div()
                .id(("cell", (row * size.1 + column) as u64))
                // Columns share the page by the length of their text.
                .flex_grow(f32::from(line))
                .flex_basis(line)
                .min_w(word)
                .px(CELL_INSET)
                .py_2()
                .when(column > 0, |cell| cell.border_l_1().border_color(theme.border))
                .when(selected.contains(&(row, column)), |cell| cell.bg(theme.selection.opacity(0.4)))
                .children(content);
            drawn.push(if self.read_only {
                cell.into_any_element()
            } else {
                let editor = cx.weak_entity();
                cell.context_menu(move |menu, _, _| cell_menu(menu, &editor, id, (row, column), size))
                    .into_any_element()
            });
        }

        let theme = cx.theme();
        let narrowest = columns.iter().map(|column| column.word).sum::<Pixels>();
        div()
            .id(("table", id.0))
            .w_full()
            // All rows are at the same place, as they have the handle in common.
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&scroll)
            .border_color(theme.border)
            .border_x_1()
            .border_t_1()
            .when(row == 0, |line| line.rounded_t(theme.radius))
            .when(is_last, |line| line.border_b_1().rounded_b(theme.radius))
            .when(is_header, |line| line.bg(theme.muted.opacity(0.6)))
            .child(div().flex().w_full().min_w(narrowest).children(drawn))
            .into_any_element()
    }

    fn render_cell(
        &mut self,
        lines: &[Line],
        is_header: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let above = std::iter::once(None).chain(lines.iter().map(Some));
        lines
            .iter()
            .zip(above)
            .map(|(line, above)| {
                if line.role == Role::Paragraph {
                    let role = if is_header { Role::TableHeader } else { Role::Paragraph };
                    self.render_text(line.id, &role, window, cx)
                } else {
                    self.render_framed(line, above, window, cx)
                }
            })
            .collect()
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
