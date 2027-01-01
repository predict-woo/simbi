//! The right-click menu: what a right-click in the page offers for text (a selection, or
//! the caret) and for Table cells.
//!
//! Every row dispatches the action the keyboard runs — never a second
//! implementation — so a click and a shortcut cannot drift apart. The few
//! items with no action (table rows and columns, Turn into) call the same core
//! operations the toolbars do.
//!
//! Three groups at most, destructive items last in red, no shortcut hints
//! (Apple HIG: a context menu *is* the shortcut; the menu bar carries the
//! key equivalents).

use super::keymap as k;
use super::menus::{TURN_ITEMS, TurnItem};
use super::overlays::{MENU_W, at, row};
use super::table::{CellSel, CellSelKind};
use super::view::{CtxKind, CtxSub, Editor, Menu};
use crate::design::menu::{PAD as MENU_PAD_Y, ROW_H as MENU_ROW_H, SEP_H};
use crate::design::{MenuItem, Popover};
use crate::editor::block_menu::BlockAct;
use crate::editor::slash::separator_h;
use crate::model::BlockKind;
use gpui::*;

/// How far a submenu sits right of its menu: off its row's edge (shadcn's `sideOffset=0`).
const SUB_DX: f32 = crate::design::menu::place::SUB_GAP;

/// The menu being built: rows and group rules, one child at a time.
struct Panel {
    div: Popover,
}

impl Panel {
    fn new() -> Self {
        Self { div: Popover::new("ctx-menu").menu().w(px(MENU_W)) }
    }

    fn push(mut self, el: impl IntoElement) -> Self {
        self.div = self.div.child(el);
        self
    }

    fn rule(mut self) -> Self {
        self.div = self.div.child(separator_h());
        self
    }
}

/// A submenu panel, to hang at `top` beside the main one (`hang_sub`).
fn sub_menu(id: &'static str) -> Popover {
    Popover::new(id).menu().submenu().w(px(MENU_W))
}

/// `sub` beside the main menu by its row whose top is `top`: its own top `SUB_RISE` above it
/// (`alignOffset=-3`), on the right, or on the left when the right has no room (`design::beside`).
fn hang_sub(top: f32, sub: Popover) -> AnyElement {
    crate::design::beside_in(MENU_W, top - crate::design::menu::place::SUB_RISE, SUB_DX, sub)
}

fn item(id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>) -> MenuItem {
    row(id, icon_name, label, false, false)
}

/// A destructive row: red label and glyph.
fn danger_row(id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>) -> MenuItem {
    MenuItem::new(id).icon(icon_name).label(label.into()).destructive(true)
}

/// A click: close the menu, then run `a` exactly as its shortcut would.
fn fire<A: Action + Clone + 'static>(
    cx: &Context<Editor>,
    a: A,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        e.menu = None;
        window.dispatch_action(Box::new(a.clone()), cx);
        cx.notify();
    })
}

/// A click that calls the editor directly, for the items with no action.
fn act<F>(cx: &Context<Editor>, f: F) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static
where
    F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
{
    cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        e.menu = None;
        f(e, window, cx);
        cx.notify();
    })
}

/// Hovering a row opens (`Some`) or closes (`None`) its submenu.
fn hover(s: Option<CtxSub>, cx: &Context<Editor>) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
    crate::design::sub_move(cx.listener(move |e: &mut Editor, _: &MouseMoveEvent, _, cx| {
        if let Some(Menu::Ctx { sub, .. }) = &mut e.menu
            && *sub != s
        {
            *sub = s;
            cx.notify();
        }
    }))
}

/// A row that runs an action.
fn fire_row<A: Action + Clone + 'static>(
    cx: &Context<Editor>,
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<SharedString>,
    a: A,
) -> MenuItem {
    item(id, icon_name, label).on_mouse_move(hover(None, cx)).on_mouse_down(MouseButton::Left, fire(cx, a))
}

/// A row of the open submenu `s`: hovering it keeps that submenu (a main row's `hover(None)`
/// would shut it under the pointer).
fn sub_fire<A: Action + Clone + 'static>(
    cx: &Context<Editor>,
    s: CtxSub,
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<SharedString>,
    a: A,
) -> MenuItem {
    item(id, icon_name, label).on_mouse_move(hover(Some(s), cx)).on_mouse_down(MouseButton::Left, fire(cx, a))
}

/// `sub_fire` for a row that runs editor code.
fn sub_act<F>(
    cx: &Context<Editor>,
    s: CtxSub,
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<SharedString>,
    f: F,
) -> MenuItem
where
    F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
{
    item(id, icon_name, label).on_mouse_move(hover(Some(s), cx)).on_mouse_down(MouseButton::Left, act(cx, f))
}

/// A row that runs editor code.
fn act_row<F>(
    cx: &Context<Editor>,
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<SharedString>,
    f: F,
) -> MenuItem
where
    F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
{
    item(id, icon_name, label).on_mouse_move(hover(None, cx)).on_mouse_down(MouseButton::Left, act(cx, f))
}

/// A destructive row that runs editor code.
fn danger_act<F>(
    cx: &Context<Editor>,
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<SharedString>,
    f: F,
) -> MenuItem
where
    F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
{
    danger_row(id, icon_name, label).on_mouse_move(hover(None, cx)).on_mouse_down(MouseButton::Left, act(cx, f))
}

/// A row that opens a submenu.
fn sub_row(
    cx: &Context<Editor>,
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<SharedString>,
    s: CtxSub,
    open: bool,
) -> MenuItem {
    row(id, icon_name, label, true, open).on_mouse_move(hover(Some(s), cx))
}

/// Spelling and grammar's rows over a flagged word's menu: a grammar issue's explanation,
/// the corrections (each replaces the word), Learn spelling and Ignore.
fn spell_rows(mut p: Panel, m: &super::proof::SpellMenu, cx: &Context<Editor>) -> Panel {
    use crate::design::color;
    use crate::spelling::Kind;
    if m.kind == Kind::Grammar && !m.detail.is_empty() {
        p = p.push(
            div()
                .pl(px(36.))
                .pr(px(8.))
                .py(px(4.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(color::muted_foreground())
                .child(m.detail.clone()),
        );
    }
    if m.guesses.is_empty() {
        let none = if m.kind == Kind::Grammar { "No Grammar Suggestions" } else { "No Guesses Found" };
        p = p.push(MenuItem::new("ctx-sp-none").label(none).inset().disabled(true));
    }
    for (i, g) in m.guesses.iter().enumerate() {
        let g = g.clone();
        p = p.push(
            MenuItem::new(("ctx-sp-guess", i))
                .label(g.clone())
                .inset()
                .on_mouse_move(hover(None, cx))
                .on_mouse_down(MouseButton::Left, act(cx, move |e, window, cx| e.spell_replace(&g, window, cx))),
        );
    }
    p = p.rule();
    if m.kind == Kind::Spelling {
        p = p.push(act_row(cx, "ctx-sp-learn", "check", "Learn Spelling", |e, _, cx| e.spell_learn(cx)));
    }
    let ignore = if m.kind == Kind::Grammar { "Ignore Grammar" } else { "Ignore Spelling" };
    p.push(act_row(cx, "ctx-sp-ignore", "eye", ignore, |e, _, cx| e.spell_ignore(cx)))
}

/// Turn into's rows: text through Heading 3, lists, Quote, Code block (by kind, not label).
fn turn_items() -> impl Iterator<Item = (usize, &'static TurnItem)> {
    TURN_ITEMS
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.action.is_empty() && !matches!((t.kind)(), BlockKind::Heading { level: 4.., .. }))
}

impl Editor {
    /// The right-click menu at `pos` (page coordinates).
    pub(super) fn ctx_menu(
        &self,
        pos: Point<Pixels>,
        kind: CtxKind,
        sub: Option<CtxSub>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut p = Panel::new();
        // a ContextMenu is modal (Base UI): a press outside only closes it
        p.div = p.div.modal(super::view::on_editor(cx, |e, cx| {
            e.menu = None;
            cx.notify();
        }));
        // The caret menu's rows, top down: Paste / Paste as plain text / Select all, a rule,
        // Insert, a rule, Turn into, Move block up, Move block down. Each submenu hangs at its
        // own row, so these follow the same constants the panel is built from.
        let (insert_y, turn_y) = (MENU_PAD_Y + 3. * MENU_ROW_H + SEP_H, MENU_PAD_Y + 4. * MENU_ROW_H + 2. * SEP_H);

        match kind {
            CtxKind::Selection => {
                if let Some(m) = self.spell_menu() {
                    p = spell_rows(p, m, cx).rule()
                }
                p = p
                    .push(fire_row(cx, "ctx-cut", "scissors", "Cut", k::Cut))
                    .push(fire_row(cx, "ctx-copy", "copy", "Copy", k::Copy))
                    .push(fire_row(cx, "ctx-paste", "import", "Paste", k::Paste))
                    .push(fire_row(cx, "ctx-paste-plain", "baseline", "Paste as plain text", k::PastePlain))
                    .rule()
                    .push(fire_row(cx, "ctx-md", "export", "Copy as Markdown", k::CopyMarkdown))
                    .push(fire_row(cx, "ctx-all", "batch", "Select all", k::SelectAll))
                    .rule()
                    .push(fire_row(cx, "ctx-link", "link", "Insert link", k::Link))
                    .push(fire_row(cx, "ctx-code", "code", "Inline code", k::InlineCode));
                p = p.push(
                    danger_row("ctx-delete", "trash-2", "Delete")
                        .on_mouse_move(hover(None, cx))
                        .on_mouse_down(MouseButton::Left, fire(cx, k::Delete)),
                );
            }
            CtxKind::ReadOnly { sel } => {
                if sel {
                    p = p.push(fire_row(cx, "ctx-copy", "copy", "Copy", k::Copy)).push(fire_row(
                        cx,
                        "ctx-md",
                        "export",
                        "Copy as Markdown",
                        k::CopyMarkdown,
                    ));
                }
                p = p.push(fire_row(cx, "ctx-all", "batch", "Select all", k::SelectAll));
            }
            CtxKind::Caret => {
                p = p
                    .push(fire_row(cx, "ctx-paste", "import", "Paste", k::Paste))
                    .push(fire_row(cx, "ctx-paste-plain", "baseline", "Paste as plain text", k::PastePlain))
                    .push(fire_row(cx, "ctx-all", "batch", "Select all", k::SelectAll))
                    .rule()
                    .push(sub_row(cx, "ctx-insert", "plus", "Insert", CtxSub::Insert, sub == Some(CtxSub::Insert)));
                if kind == CtxKind::Caret {
                    p = p
                        .rule()
                        // Turn into / Align / the two block moves: what a caret can do
                        // to its own paragraph.
                        .push(sub_row(cx, "ctx-turn", "type", "Turn into", CtxSub::Turn, sub == Some(CtxSub::Turn)))
                        .push(fire_row(cx, "ctx-up", "caret-up", "Move block up", k::MoveBlockUp))
                        .push(fire_row(cx, "ctx-down", "caret-down", "Move block down", k::MoveBlockDown));
                }
            }
            CtxKind::Cell { block, row, col } => {
                p = p
                    .push(act_row(cx, "ctx-row-above", "row-insert-above", "Insert row above", move |e, window, cx| {
                        e.core.table_insert(block, false, row);
                        e.changed_preserving_viewport(window, cx);
                    }))
                    .push(act_row(cx, "ctx-row-below", "row-insert-below", "Insert row below", move |e, window, cx| {
                        e.core.table_insert(block, false, row + 1);
                        e.changed_preserving_viewport(window, cx);
                    }))
                    .push(act_row(cx, "ctx-col-left", "col-insert-left", "Insert column left", move |e, window, cx| {
                        e.core.table_insert(block, true, col);
                        e.changed_preserving_viewport(window, cx);
                    }))
                    .push(act_row(
                        cx,
                        "ctx-col-right",
                        "col-insert-right",
                        "Insert column right",
                        move |e, window, cx| {
                            e.core.table_insert(block, true, col + 1);
                            e.changed_preserving_viewport(window, cx);
                        },
                    ))
                    .rule();
                // Wrap: this column's, or every selected column's when it is among them
                let cols = self
                    .core
                    .cell_range()
                    .filter(|(t, r)| *t == block && (r.left..=r.right).contains(&col))
                    .map_or(col..col + 1, |(_, r)| r.left..r.right + 1);
                let wraps = !self.core.table(block).is_some_and(|t| t.nowrap(col));
                p = p
                    .push(
                        item("ctx-wrap", "wrap-text", "Wrap lines")
                            .switch(wraps)
                            .on_mouse_move(hover(None, cx))
                            .on_mouse_down(
                                MouseButton::Left,
                                act(cx, move |e, window, cx| {
                                    if e.core.table_set_nowrap(block, cols.clone(), wraps) {
                                        e.changed_preserving_viewport(window, cx);
                                    }
                                }),
                            ),
                    )
                    .rule();
                p = p.push(act_row(cx, "ctx-clear", "minus", "Clear contents", move |e, window, cx| {
                    // The core clears the cell selection, so select this one
                    // cell, clear it and put the old selection back.
                    let (sel, cells, blocks) = (e.core.sel, e.core.cell_sel, e.core.block_sel);
                    let s = CellSel { table: block, anchor: (row, col), head: (row, col), kind: CellSelKind::Range };
                    e.core.select_cells(s);
                    e.core.table_clear_cells();
                    (e.core.sel, e.core.cell_sel, e.core.block_sel) = (sel, cells, blocks);
                    e.changed_preserving_viewport(window, cx);
                }));
                p = p
                    .rule()
                    .push(danger_act(cx, "ctx-del-row", "trash-2", "Delete rows", move |e, window, cx| {
                        let s = CellSel { table: block, anchor: (row, 0), head: (row, 0), kind: CellSelKind::Rows };
                        e.core.select_cells(s);
                        e.core.table_delete_selected();
                        e.changed_preserving_viewport(window, cx);
                    }))
                    .push(danger_act(cx, "ctx-del-col", "trash-2", "Delete columns", move |e, window, cx| {
                        let s = CellSel { table: block, anchor: (0, col), head: (0, col), kind: CellSelKind::Cols };
                        e.core.select_cells(s);
                        e.core.table_delete_selected();
                        e.changed_preserving_viewport(window, cx);
                    }))
                    .push(danger_act(cx, "ctx-del-table", "trash-2", "Delete table", move |e, window, cx| {
                        e.block_menu_action(block, BlockAct::Delete, window, cx);
                    }));
            }
        }

        // The open submenu, hung beside the row that opened it.
        let sub_el: Option<AnyElement> = match (kind, sub) {
            (CtxKind::Caret, Some(CtxSub::Insert)) => Some(hang_sub(
                insert_y,
                sub_menu("ctx-insert-sub")
                    .child(sub_act(cx, CtxSub::Insert, "ctx-ins-image", "image", "Image", |e, window, cx| {
                        e.pick_image(window, cx)
                    }))
                    .child(sub_fire(cx, CtxSub::Insert, "ctx-ins-link", "link", "Link", k::Link))
                    .child(sub_fire(cx, CtxSub::Insert, "ctx-ins-table", "table", "Table", k::InsertTable))
                    .child(sub_fire(cx, CtxSub::Insert, "ctx-ins-divider", "divider", "Divider", k::InsertDivider)),
            )),
            (CtxKind::Caret, Some(CtxSub::Turn)) => {
                // text through Heading 3, lists, Quote, Code block: Heading 4–9 and callout
                // stay in the handle menu, which can hold a whole grid.
                let mut m = sub_menu("ctx-turn-sub");
                for (i, it) in turn_items() {
                    let kind = (it.kind)();
                    m = m.child(sub_act(cx, CtxSub::Turn, ("ctx-turn", i), it.icon, it.label, move |e, window, cx| {
                        e.turn(kind.clone(), false, window, cx);
                    }));
                }
                Some(hang_sub(turn_y, m))
            }
            _ => None,
        };

        let el = div()
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(p.div)
            .children(sub_el);
        // `ContextMenuContent`: 4 below the pointer
        Some(at(crate::design::menu::place::at_pointer(pos), Anchor::TopLeft, el))
    }
}

#[cfg(test)]
mod tests {
    use super::{BlockKind, turn_items};

    #[test]
    fn turn_into_leaves_deep_headings_and_callouts_to_the_handle_menu() {
        let kinds: Vec<BlockKind> = turn_items().map(|(_, t)| (t.kind)()).collect();
        assert!(kinds.iter().any(|k| matches!(k, BlockKind::Heading { level: 3, .. })));
        assert!(!kinds.iter().any(|k| matches!(k, BlockKind::Heading { level: 4.., .. } | BlockKind::Callout { .. })));
        assert!(kinds.iter().any(|k| matches!(k, BlockKind::Code { .. })) && kinds.contains(&BlockKind::Quote));
    }
}
