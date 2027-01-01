//! The toolbar over selected cells, and a table's own menu.

use crate::design::toolbar::{TOOLBAR_H, toolbar_layout};
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, Popover, TipExt, Toggle, Toolbar, icon};
use crate::editor::block_menu::BlockAct;
use crate::editor::format::Mark;
use crate::editor::menus::TURN_ITEMS;
use crate::editor::overlays::{MENU_W, Probe, at, kind_icon, row, row_off};
use crate::editor::slash::{add_below_row, separator_h};
use crate::editor::table::CellSelKind;
use crate::editor::toolbar::bar_left;
use crate::editor::view::{BlockSub, Editor, Menu};
use crate::model::{Align, BlockId, BlockKind, Marks};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// The table toolbar's items: merge, |, palette, |, T▾, |, ≡▾, |, five marks,
/// A▾; + |, delete for whole rows / columns. Markdown drops the palette and A▾.
fn table_toolbar_widths(whole: bool) -> Vec<f32> {
    use crate::design::toolbar::w;
    let mut v = vec![];
    v.extend([w::DROPDOWN, w::SEPARATOR, w::DROPDOWN, w::SEPARATOR]);
    v.extend([w::TOGGLE; 6]);
    if whole {
        v.extend([w::SEPARATOR, w::BUTTON])
    }
    v
}

impl Editor {
    /// Window bounds of the selected cells and of the table's top edge.
    fn cell_sel_rect(&self) -> Option<(Bounds<Pixels>, Pixels)> {
        let (id, r) = self.core.cell_range()?;
        let l = self.probed(Probe::Bar(id, true, r.left))?;
        let rr = self.probed(Probe::Bar(id, true, r.right))?;
        let t = self.probed(Probe::Bar(id, false, r.top))?;
        let b = self.probed(Probe::Bar(id, false, r.bottom))?;
        let table_top = self.probed(Probe::Bar(id, true, 0))?.bottom();
        Some((Bounds::from_corners(point(l.left(), t.top()), point(rr.right(), b.bottom())), table_top))
    }

    /// The toolbar over selected table cells: no text toolbar and no
    /// context menu, so this bar carries the cell operations.
    pub(crate) fn table_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.core.cell_sel?;
        let dropdown = match &self.menu {
            None => None,
            Some(m @ (Menu::TurnInto | Menu::Align)) => Some(m.clone()),
            _ => return None,
        };
        if self.toolbar_hidden || self.dragging || self.tables.drag.is_some() || !self.toolbar_focused(window) {
            return None;
        }
        let (range_top, whole) = {
            let (_, r) = self.core.cell_range()?;
            (r.top, s.kind != CellSelKind::Range)
        };
        let (rect, table_top) = self.cell_sel_rect()?;
        // A Markdown file keeps only a column's alignment, no colours or
        // vertical alignment, so those are left out (as on the text toolbar).
        let (at_x, w) = toolbar_layout(&table_toolbar_widths(whole));
        let viewport = self.list.viewport_bounds();
        // Same two-sided clamp as the text toolbar.
        let x = bar_left(rect.center().x, px(w), viewport, px(12.));
        let bottom = if range_top == 0 { table_top - px(22.) } else { rect.top() - px(15.) };
        let y = if bottom - px(TOOLBAR_H) >= viewport.top() { bottom - px(TOOLBAR_H) } else { rect.bottom() + px(15.) };

        let head_kind = self
            .core
            .cell_text_blocks()
            .first()
            .and_then(|id| self.core.kind_of(*id).cloned())
            .unwrap_or(BlockKind::Text);
        let align = self.current_align();

        let sep = ButtonGroupSeparator::new;
        // Hover opens the dropdowns; a press keeps them open.
        let open = |m: Menu| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                e.menu = Some(m.clone());
                cx.notify();
            })
        };
        let hover = |m: Menu| cx.listener(move |e: &mut Editor, h: &bool, _, cx| e.tb_drop_over(m.clone(), 0, *h, cx));
        let turn_below = (window.viewport_size().height - y - px(52.)).max(px(0.));
        let turn_above = (y - px(8.)).max(px(0.));
        let turn_up = turn_below < px(338.) && turn_above > turn_below;
        let turn_height = if turn_up { turn_above } else { turn_below }.min(px(338.));
        let drop = |m: Menu, x: f32| {
            div()
                .id("ttb-drop")
                .absolute()
                .when(matches!(m, Menu::TurnInto) && turn_up, |d| d.bottom(px(TOOLBAR_H + 4.)))
                .when(!matches!(m, Menu::TurnInto) || !turn_up, |d| d.top(px(TOOLBAR_H + 4.)))
                .left(px(x))
                .on_hover(cx.listener(move |e: &mut Editor, h: &bool, _, cx| e.tb_drop_over(m.clone(), 1, *h, cx)))
        };
        // A menu's trigger: its glyph and a chevron, `muted` while the menu is open.
        let trigger = |id: &'static str, ic: &str, m: Menu| {
            Button::ghost(id)
                .sized(ButtonSize::Sm)
                .icon(ic.to_string())
                .icon_end("chevron-down")
                .has_popup()
                .selected(dropdown.as_ref() == Some(&m))
        };
        let mark_btn = |id: &'static str,
                        ic: &'static str,
                        tip: &'static str,
                        keys: &'static str,
                        md: Option<&'static str>,
                        mark: Mark,
                        get: fn(&Marks) -> bool| {
            let active = self.mark_active(get);
            Toggle::tool(id).icon(ic).pressed(active).tip_md(tip, Some(keys), md).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    e.menu = None;
                    e.toggle_mark(mark, window, cx);
                }),
            )
        };

        let align_icon = match align {
            Align::Left | Align::Justify => "align-left",
            Align::Center => "align-center",
            Align::Right => "align-right",
        };
        let mut bar = Toolbar::new("table-toolbar")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                trigger("ttb-turn", kind_icon(&head_kind), Menu::TurnInto)
                    .on_hover(hover(Menu::TurnInto))
                    .on_mouse_down(MouseButton::Left, open(Menu::TurnInto)),
            )
            .child(sep())
            .child(
                trigger("ttb-align", align_icon, Menu::Align)
                    .on_hover(hover(Menu::Align))
                    .on_mouse_down(MouseButton::Left, open(Menu::Align)),
            )
            .child(sep())
            .child(mark_btn("ttb-b", "bold", "Bold", "⌘ + B", Some("**text** Space"), Mark::Bold, |m| m.bold))
            .child(mark_btn(
                "ttb-s",
                "strikethrough",
                "Strikethrough",
                "⌘ + Shift + X",
                Some("~~text~~ Space"),
                Mark::Strike,
                |m| m.strike,
            ))
            .child(mark_btn("ttb-i", "italic", "Italic", "⌘ + I", Some("*text* Space"), Mark::Italic, |m| m.italic))
            .child(mark_btn("ttb-u", "underline", "Underline", "⌘ + U", Some("~text~ Space"), Mark::Underline, |m| {
                m.underline
            }))
            .child(mark_btn("ttb-code", "code", "Code", "⌘ + Control + C", Some("`code`"), Mark::Code, |m| m.code))
            .child(
                // Turn into equation, as on the text toolbar: each selected cell's words (Feishu's)
                Toggle::tool("ttb-equation")
                    .icon("sigma")
                    .tip_md("Convert to equation", None, Some("$$text$$"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _, window, cx| {
                            cx.stop_propagation();
                            e.menu = None;
                            if e.core.cells_to_equations() > 0 {
                                e.changed_preserving_viewport(window, cx)
                            } else {
                                e.toast_kind(
                                    crate::design::ToastTone::Info,
                                    "No text in these cells can become an equation",
                                    cx,
                                )
                            }
                        }),
                    ),
            );
        if whole {
            let label = if s.kind == CellSelKind::Cols { "Delete columns" } else { "Delete rows" };
            bar = bar.child(sep()).child(
                // the hover on an element around it: the button's own listener is its tooltip's
                div()
                    .id("ttb-del-hover")
                    .on_hover(cx.listener(|e, hovered: &bool, _, cx| {
                        if e.tables.danger != *hovered {
                            e.tables.danger = *hovered;
                            cx.notify();
                        }
                    }))
                    .child(
                        Button::ghost("ttb-del")
                            .sized(ButtonSize::Sm)
                            .tip_above(label, None)
                            .child(icon(
                                "bin",
                                16.,
                                if self.tables.danger {
                                    crate::design::color::destructive()
                                } else {
                                    crate::design::color::foreground()
                                },
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|e, _, window, cx| {
                                    cx.stop_propagation();
                                    e.menu = None;
                                    e.tables.danger = false;
                                    e.core.table_delete_selected();
                                    e.changed_preserving_viewport(window, cx);
                                }),
                            ),
                    ),
            );
        }

        // merge, |, (palette, |,) T▾, |, ≡▾, |, five marks, Σ, (A▾)
        let x_turn = at_x[0];
        let x_align = at_x[2];
        let drop_el: Option<AnyElement> = match dropdown {
            Some(Menu::TurnInto) => {
                let mut list = Popover::new("ttb-turn-menu")
                    .menu()
                    .w(px(crate::design::menu_w::SM))
                    .fit(f32::from(turn_height))
                    .on_scroll(|_, _, cx| cx.stop_propagation());
                for (i, it) in TURN_ITEMS.iter().enumerate() {
                    let k = (it.kind)();
                    if matches!(k, BlockKind::Callout { .. }) {
                        continue;
                    }
                    let active = crate::editor::menus::same_kind(&head_kind, &k);
                    list = list.child(row(("ttt", i), it.icon, it.label, false, false).checked(active).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            e.menu = None;
                            e.turn(k.clone(), false, window, cx);
                        }),
                    ));
                }
                Some(drop(Menu::TurnInto, x_turn).child(list).into_any_element())
            }
            Some(Menu::Align) => {
                let item = |id: &'static str,
                            ic: &'static str,
                            label: &'static str,
                            active: bool,
                            keys: Option<&'static str>| {
                    let r = row(id, ic, label, false, false).checked(active);
                    match keys {
                        Some(k) => r.shortcut(k),
                        None => r,
                    }
                };
                let h = |id, ic, label, keys, a: Align| {
                    item(id, ic, label, align == a, Some(keys)).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            e.menu = None;
                            e.align(a, window, cx);
                        }),
                    )
                };
                let list = Popover::new("ttb-align-menu")
                    .menu()
                    .w(px(MENU_W))
                    .child(h("tta-l", "align-left", "Align left", "⌘ + Shift + L", Align::Left))
                    .child(h("tta-c", "align-center", "Align center", "⌘ + Shift + E", Align::Center))
                    .child(h("tta-r", "align-right", "Align right", "⌘ + Shift + R", Align::Right));
                Some(drop(Menu::Align, x_align).child(list).into_any_element())
            }
            _ => None,
        };
        Some(at(self.rel(point(x, y)), Anchor::TopLeft, bar.overlays(drop_el)))
    }

    /// The handle menu of a table: Indent›, Cut / Copy / Delete, the Header row /
    /// Header column switches, Equal column widths and Add below.
    pub(crate) fn table_block_menu(
        &self,
        block: BlockId,
        sub: Option<BlockSub>,
        origin: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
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
        let plain = |id: &'static str, ic: &'static str, label: &'static str, a: BlockAct| {
            row(id, ic, label, false, false).on_mouse_move(set_sub(None)).on_mouse_down(MouseButton::Left, act(a))
        };
        let has_caption = self.core.block(block).is_some_and(
            |b| matches!(&b.kind, BlockKind::Table(t) if t.caption.as_deref().is_some_and(|c| !c.trim().is_empty())),
        );
        let m = Popover::new("block-menu")
            .menu()
            .w(px(MENU_W))
            .child(
                row("bm-indent", "indent-align", "Indent", true, sub == Some(BlockSub::Indent))
                    .on_mouse_move(set_sub(Some(BlockSub::Indent))),
            )
            .child(separator_h().on_mouse_move(set_sub(None)))
            .child(plain("bm-cut", "scissors", "Cut", BlockAct::Cut))
            .child(plain("bm-copy", "copy", "Copy", BlockAct::Copy))
            .child(plain("bm-del", "trash-2", "Delete", BlockAct::Delete))
            .child(separator_h().on_mouse_move(set_sub(None)))
            .child(plain("bm-dist", "distribute-cols", "Distribute columns evenly", BlockAct::DistributeCols))
            .child(plain(
                "bm-caption",
                "caption",
                if has_caption { "Edit caption" } else { "Add caption" },
                BlockAct::Caption,
            ))
            .child(separator_h().on_mouse_move(set_sub(None)))
            .child(add_below_row(matches!(sub, Some(BlockSub::Add(_))), cx));
        let sub_el = (sub == Some(BlockSub::Indent)).then(|| {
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
            crate::design::beside_in(
                MENU_W,
                0.,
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
                        self.core.can_indent(block),
                        BlockAct::Indent,
                    ))
                    .child(indent_row(
                        "in-dec",
                        "indent-decrease",
                        "Decrease indent",
                        Some("Shift + Tab"),
                        self.core.can_outdent(block),
                        BlockAct::Outdent,
                    )),
            )
        });
        let el = div()
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(m)
            .children(sub_el);
        Some(at(self.rel(origin), Anchor::TopLeft, el))
    }
}
