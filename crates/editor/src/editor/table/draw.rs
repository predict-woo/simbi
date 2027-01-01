//! A table in the page.

use crate::design::{Pointer, TipExt};
use crate::editor::block::{Env, R};
use crate::editor::table::BAR;
use crate::editor::table::drag::{Drag, Lift};
use crate::editor::table::fill::fill_knob;
use crate::editor::table::rows::{LONG, Near};
use crate::editor::table::sticky::{Sticky, StickyClip, StickyState};
use crate::editor::table_ops::CellSelKind;
use crate::editor::view::Editor;
use crate::model::{Block, BlockId, Table};
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

impl Editor {
    fn table_insert_at(&mut self, table: BlockId, cols: bool, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.core.block_sel = None;
        self.core.table_insert(table, cols, at);
        self.tables.insert = None;
        window.focus(&self.focus, cx);
        self.changed_preserving_viewport(window, cx);
    }
}

/// Places a child of a row-bar segment `top` px below its top edge, or, for
/// the boundary under the last row, the same distance from its bottom edge.
pub(super) fn place(d: Stateful<Div>, top: f32, h: f32, at_bottom: bool) -> Stateful<Div> {
    if at_bottom { d.bottom(px(-(top + h))).h(px(h)) } else { d.top(px(top)).h(px(h)) }
}

/// Column-insert hot zone `(left, top, w, h)` relative to a column-bar segment
/// (`y = 0..BAR`) at boundary `bx`. Extends flush to `y = BAR` where the column
/// resizer begins (no dead zone, no overlap), centered on `bx`, and stays within
/// the 16px band above the column bar (`pt(16)` / `STICKY_TOP - BAR`).
pub(super) fn col_insert_zone(bx: f32, hovered: bool) -> (f32, f32, f32, f32) {
    let w = if hovered { 22. } else { 16. };
    (bx - w / 2., -16., w, 16. + BAR)
}

/// A line's grip, centred on its bar segment: a small card of six dots (three along the bar, two
/// across), shown while the segment is hovered or its line selected; pressed, it picks the line up.
pub(super) fn grip(cols: bool, on: bool, group: SharedString, id: (&'static str, u64)) -> Stateful<Div> {
    let dots = |n: usize| {
        div()
            .flex()
            .gap(px(2.))
            .when(!cols, |d| d.flex_col())
            .children((0..n).map(|_| div().size(px(2.)).rounded_full().bg(Theme::text_placeholder())))
    };
    let (w, h) = if cols { (20., 12.) } else { (12., 20.) };
    let card = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .when(cols, |d| d.flex_col())
        .w(px(w))
        .h(px(h))
        .rounded(px(3.))
        .bg(Theme::bg_body())
        .border_1()
        .border_color(Theme::table_line())
        .cursor(CursorStyle::OpenHand)
        .child(dots(3))
        .child(dots(3))
        .when(!on, |d| d.invisible().group_hover(group, |s| s.visible()));
    // its own row: across the bar, the card's middle on the bar's
    div()
        .id((id.0, id.1 ^ 1))
        .absolute()
        .flex()
        .items_center()
        .justify_center()
        .map(|d| {
            if cols {
                d.left_0().right_0().top(px((BAR - h) / 2.)).h(px(h))
            } else {
                d.top_0().bottom_0().left(px((BAR - w) / 2.)).w(px(w))
            }
        })
        .child(card)
}

impl R<'_> {
    /// Table `t` in a text column `avail` wide.
    pub(crate) fn table(&self, b: &Block, t: &Table, root: bool, avail: f32, cx: &mut Context<Editor>) -> AnyElement {
        let ed = self.ed;
        let id = b.id;
        let env = Env {
            depth: 0,
            cell: true,
            color: None,
            in_callout: false,
            root: false,
            row: false,
            quote: false,
            width: 0.,
            nowrap: false,
        };
        let widths = ed.table_widths(id, t, avail);
        let n = widths.len();
        let nrows = t.rows.len();
        let total: f32 = widths.iter().sum();
        let sel = ed.core.cell_sel.filter(|s| s.table == id);
        let range = sel.map(|s| t.expand(s.raw(t)));
        let bar_sel = sel.map(|s| s.kind).filter(|k| *k != CellSelKind::Range);
        let danger = ed.tables.danger && bar_sel.is_some();
        let insert = ed.tables.insert.filter(|i| i.0 == id);
        let busy = ed.tables.drag.as_ref().is_some_and(|d| d.table() == id);
        let moving = match &ed.tables.drag {
            Some(Drag::Move { table, cols, started: true, drop, .. }) if *table == id => Some((*cols, *drop)),
            _ => None,
        };
        // the fill handle: the cells a drag of the range's corner would fill, framed dashed round them all
        let filling = match (&ed.tables.drag, range) {
            (Some(Drag::Fill { table, to: Some(to) }), Some(g)) if *table == id => Editor::fill_region(g, *to),
            _ => None,
        };
        let corner = range
            .filter(|_| {
                !ed.read_only
                    && self.focused
                    && !danger
                    && moving.is_none()
                    && sel.is_some_and(|s| s.kind == CellSelKind::Range)
            })
            .filter(|_| ed.tables.drag.as_ref().is_none_or(|d| matches!(d, Drag::Fill { .. })))
            .map(|g| (g.bottom, g.right));
        // Only cells selected as cells have it (one cell too: Esc in a cell): never the cell the
        // caret types in, which read as a stray blue dot.
        let filled = ed
            .tables
            .filled
            .filter(|f| f.before.table == id && f.generation == ed.core.generation && ed.tables.drag.is_none());
        let caret_in = !ed.core.in_block_mode() && ed.core.cell_of(ed.core.sel.head.block).is_some_and(|c| c.0 == id);
        // The whole table selected as a block (or inside a text range).
        let whole = self.selected.contains(&id)
            || (!ed.core.in_block_mode()
                && !ed.core.sel.is_collapsed()
                && ed.core.atomic_selected_by(id, || self.units()));
        let active = !ed.read_only
            && (whole
                || (self.focused && caret_in)
                || sel.is_some()
                || busy
                || insert.is_some()
                || (ed.hover == Some(id) && !ed.dragging));
        let key = |kind: u64, i: usize| id.0.wrapping_mul(1 << 24).wrapping_add(kind * (1 << 20) + i as u64);
        let x_of = |c: usize| widths[..c].iter().sum::<f32>();

        // A long one draws the rows near the page, gaps for the rest (table_rows.rs). The rows the caret, a
        // selection's ends, moving lines and what is scrolled to are in are always there to be found.
        let long = (nrows >= LONG).then(|| {
            let head = |s: crate::editor::core::BlockSel| [s.anchor, s.head];
            let mut held: Vec<usize> = [ed.core.sel.anchor.block, ed.core.sel.head.block]
                .into_iter()
                .chain(ed.core.block_sel.into_iter().flat_map(head))
                .filter_map(|b| ed.core.cell_in(id, b))
                .map(|c| c.0)
                .collect();
            held.sort_unstable();
            held.dedup();
            let mut keep: Vec<usize> = held.iter().flat_map(|&r| [r.saturating_sub(1), r, r + 1]).collect();
            keep.extend(
                sel.iter()
                    .flat_map(|s| [s.anchor.0, s.head.0])
                    .chain(range.into_iter().flat_map(|g| [g.top, g.bottom])),
            );
            keep.extend(ed.reveal_block().and_then(|b| ed.core.cell_in(id, b)).map(|c| c.0));
            if let Some(Drag::Move { table, cols: false, a, b, .. }) = ed.tables.drag
                && table == id
            {
                keep.extend(a..=b)
            }
            let seed = {
                use std::hash::{Hash, Hasher};
                let mut h = rustc_hash::FxHasher::default();
                widths.iter().for_each(|w| w.to_bits().hash(&mut h));
                (t.header_rows, t.header_col, &t.nowrap, true, ed.height_seed()).hash(&mut h);
                h.finish()
            };
            let mut all = ed.tables.rows.borrow_mut();
            let rows = all.entry(id).or_default();
            // While a column is dragged the rows out of sight keep the height they had: measured again once it is let go.
            let live = matches!(ed.tables.drag, Some(Drag::Resize { table, .. }) if table == id);
            let seed = if live { rows.seed().unwrap_or(seed) } else { seed };
            let keys = rows.sync(t, seed, ed.core.generation, &held);
            let known = rows.known(&keys);
            let near = if self.ghost {
                Near::Span(0., 2. * ed.tables.page.1)
            } else {
                ed.tables.near.unwrap_or(Near::Span(0., 2. * ed.tables.page.1))
            };
            let plan = rows.plan(t, &known, near, &keep);
            (Rc::new(plan), if live { vec![] } else { keys }, known)
        });
        let plan = long.as_ref().map(|l| l.0.clone());
        let line = |r: usize| plan.as_ref().map_or(r, |p| p.line[r.min(nrows)]);

        let mut cols_tpl = vec![BAR];
        cols_tpl.extend(&widths);
        let mut grid = div().relative().grid().grid_col_widths(cols_tpl).w(px(BAR + total));

        // A header row whose cells all end in it stays in view while the
        // table scrolls under it; painted after the body so it covers it.
        // (a card has no page top to pin its header to)
        let sticky = t.header_rows > 0 && t.cells().all(|(r, _, c)| r > 0 || c.rowspan <= 1);
        let st = Rc::new(StickyState::default());
        let pin_el = |el: AnyElement, lead: bool| {
            Sticky { child: el, st: st.clone(), lead: lead.then(|| (id, ed.tables.stuck.clone())) }.into_any_element()
        };
        let mut head: Vec<AnyElement> = vec![];
        if sticky {
            let st = st.clone();
            grid = grid
                .child(canvas(move |b, _, _| st.grid.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        }

        // Lines being moved ride the pointer over the rest : drawn
        // last, carried along the table, opaque (the pinned header row's would show through), with a shadow under them.
        let lift = ed.tables.lift.filter(|l| l.table == id && ed.tables.drag.is_some());
        let (mut lifted, mut head_lifted): (Vec<AnyElement>, Vec<AnyElement>) = (vec![], vec![]);
        for (r, c, cell) in t.cells() {
            let (rs, cs) = (cell.rowspan.max(1) as usize, cell.colspan.max(1) as usize);
            if plan.as_ref().is_some_and(|p| !p.any(r, r + rs)) {
                continue;
            }
            let carried = lift
                .filter(|l| if l.cols { c >= l.a && c + cs - 1 <= l.b } else { r >= l.a && r + rs - 1 <= l.b })
                .map(|l| (l.cols, l.off));
            let w: f32 = widths[c..(c + cs).min(n)].iter().sum();
            let header = r < t.header_rows || (t.header_col && c == 0);
            let selected = range.is_some_and(|g| g.contains(r, c));
            let bg = if selected && danger {
                Some(Theme::danger_cell())
            } else {
                cell.bg.as_ref().and_then(|x| crate::theme::block_bg(&x.0)).or(header.then(Theme::table_header))
            };
            let table_r = 0.;
            // Wrap off and not being typed in: the whole text on hover once the ellipsis cut it
            let nowrap = cs == 1
                && t.nowrap(c)
                && !(caret_in && ed.core.cell_of(ed.core.sel.head.block).is_some_and(|x| x.1 == r && x.2 == c));
            let cut_tip = nowrap.then(|| {
                fn walk(bs: &[Block], ids: &mut Vec<BlockId>, text: &mut Vec<String>) {
                    for b in bs {
                        ids.push(b.id);
                        if !b.text.is_empty() {
                            text.push(b.text.text.replace('\n', " "));
                        }
                        walk(&b.children, ids, text);
                    }
                }
                let (mut ids, mut text) = (vec![], vec![]);
                walk(&cell.blocks, &mut ids, &mut text);
                (ids, text.join("\n"))
            });
            let el = div()
                .id(("table-cell", (id.0 << 36) ^ (r as u64) << 12 ^ c as u64))
                .map(|d| match cut_tip {
                    Some((ids, text)) => crate::design::tooltip::tip_cut_text(d, text.into(), move || {
                        ids.iter().any(|b| crate::rich_text::text::was_cut(*b))
                    }),
                    None => d,
                })
                .relative()
                // (`row_span` / `col_span` would reset the start line.)
                .row_start(line(r) as i16 + 2)
                .row_end(line(r + rs) as i16 + 2)
                .col_start(c as i16 + 2)
                .col_end((c + cs) as i16 + 2)
                .w(px(w))
                .flex()
                .flex_col()
                .map(|d| match cell.valign.as_deref() {
                    Some("middle") => d.justify_center(),
                    Some("bottom") => d.justify_end(),
                    _ => d,
                })
                // The table: 14 / 20 text, 9 / 10 padding, hairline grid,
                // the outer corners rounded.
                .px(px(8.))
                .pt(px(8.))
                .pb(px(9.))
                .when(r == 0, |d| d.border_t_1())
                .when(c == 0, |d| d.border_l_1())
                .border_r_1()
                .border_b_1()
                .border_color(Theme::table_line())
                .when(r == 0 && c == 0, |d| d.rounded_tl(px(table_r)))
                .when(r == 0 && c + cs >= n, |d| d.rounded_tr(px(table_r)))
                .when(r + rs >= t.rows.len() && c == 0, |d| d.rounded_bl(px(table_r)))
                .when(r + rs >= t.rows.len() && c + cs >= n, |d| d.rounded_br(px(table_r)))
                .when_some(bg, |d, c| d.bg(c))
                .when(selected && moving.is_some() && carried.is_none(), |d| d.opacity(0.8))
                .when_some(carried, |d, (cols, off)| {
                    d.map(|d| if cols { d.left(off) } else { d.top(off) }).bg(bg.unwrap_or_else(Theme::bg_body))
                })
                // Wrap off: one row a line, cut with an ellipsis; the cell being typed in wraps, so all of it can be edited
                .child(self.blocks(&cell.blocks, Env { width: w - 17., nowrap, ..env }, cx))
                .when(selected && !danger, |d| d.child(div().absolute().inset_0().bg(Theme::selection())))
                .when_some(filling.filter(|g| g.contains(r, c)), |d, g| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .border_dashed()
                            .border_color(Theme::primary())
                            .when(r == g.top, |d| d.border_t_2())
                            .when(r + rs - 1 == g.bottom, |d| d.border_b_2())
                            .when(c == g.left, |d| d.border_l_2())
                            .when(c + cs - 1 == g.right, |d| d.border_r_2()),
                    )
                })
                .when(corner == Some((r + rs - 1, c + cs - 1)), |d| d.child(fill_knob(id, filled, cx)));
            if carried.is_some() && sticky && r == 0 {
                // (over the pinned header row, painted with it)
                head_lifted.push(pin_el(el.into_any_element(), false));
            } else if carried.is_some() {
                lifted.push(el.into_any_element());
            } else if sticky && r == 0 {
                head.push(pin_el(el.into_any_element(), head.is_empty()));
            } else {
                grid = grid.child(el);
            }
        }

        let geo = |cols: bool, i: usize| {
            let g = ed.tables.geo.clone();
            canvas(
                move |bounds, _, _| {
                    g.borrow_mut().insert((id, cols, i), bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        let set_insert = move |cols: bool, k: usize| {
            move |e: &mut Editor, hovered: &bool, _: &mut Window, cx: &mut Context<Editor>| {
                let me = (id, cols, k);
                if *hovered {
                    e.tables.insert = Some(me);
                } else if e.tables.insert == Some(me) {
                    e.tables.insert = None;
                } else {
                    return;
                }
                cx.notify();
            }
        };
        let do_insert = move |cols: bool, k: usize| {
            move |e: &mut Editor, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Editor>| {
                cx.stop_propagation();
                e.table_insert_at(id, cols, k, window, cx);
            }
        };
        // Only where the pointer is: a round "+" centred at (cx, cy) of its zone, growing from its centre
        // (scale 0 → 1, 0.15s), as Feishu's table does. Nothing marks the other insert points.
        let plus = |cx0: f32, cy0: f32, k: u64| {
            const D: f32 = 16.;
            div()
                .absolute()
                .rounded_full()
                .bg(Theme::primary_500())
                .flex()
                .items_center()
                .justify_center()
                .child(crate::design::icon("plus", 11., gpui::white()))
                .with_animation(("table-plus", k), Animation::new(Duration::from_millis(150)), move |d, t| {
                    d.left(px(cx0 - D / 2. * t)).top(px(cy0 - D / 2. * t)).size(px(D * t))
                })
        };
        let segment_color = |on: bool| {
            if whole {
                Theme::table_bar_selected()
            } else if on && danger {
                Theme::danger_bar()
            } else if on {
                Theme::primary()
            } else {
                Theme::handle_active()
            }
        };

        // Column bar: one segment per column; insert points on its boundaries.
        let mut col_segs: Vec<AnyElement> = vec![];
        for (c, &width) in widths.iter().enumerate() {
            let on = bar_sel == Some(CellSelKind::Cols) && range.is_some_and(|g| (g.left..=g.right).contains(&c));
            let gname = SharedString::from(format!("tcol-g-{}", key(0, c)));
            let mut seg = div()
                .id(("tcol", key(0, c)))
                .group(gname.clone())
                .relative()
                .row_start(1)
                .col_start(c as i16 + 2)
                .h(px(BAR))
                .child(geo(true, c));
            if active {
                seg = seg
                    .when(c == 0, |d| d.rounded_tl(px(4.)))
                    .when(c + 1 == n, |d| d.rounded_tr(px(4.)))
                    .bg(segment_color(on))
                    .when(!on, |d| d.hover(|s| s.bg(Theme::table_bar_hover())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.bar_down(id, true, c, ev, window, cx);
                        }),
                    )
                    .when(moving.is_none(), |d| {
                        d.child(grip(true, on, gname, ("tcol-grip", key(6, c))).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                e.grip_down(id, true, c, ev.position, window, cx);
                            }),
                        ))
                    });
                if moving.is_none() {
                    let ks: &[usize] = if c + 1 == n { &[c, c + 1] } else { &[c] };
                    for &k in ks {
                        let bx = if k == c { 0. } else { width };
                        let hovered = insert == Some((id, true, k));
                        let (l, t, w, h) = col_insert_zone(bx, hovered);
                        let zone = div()
                            .id(("tcol-ins", key(1, k)))
                            .absolute()
                            .left(px(l))
                            .top(px(t))
                            .w(px(w))
                            .h(px(h))
                            .cursor_control()
                            .when(hovered, |d| d.child(plus(w / 2., 9., key(1, k))));
                        seg = seg.child(
                            zone.tip_above("Insert column", None)
                                .on_hover(cx.listener(set_insert(true, k)))
                                .on_mouse_down(MouseButton::Left, cx.listener(do_insert(true, k))),
                        );
                    }
                }
            }
            col_segs.push(if sticky { pin_el(seg.into_any_element(), false) } else { seg.into_any_element() });
        }

        // Row bar.
        for r in 0..nrows {
            if plan.as_ref().is_some_and(|p| !p.drawn[r]) {
                continue;
            }
            let on = bar_sel == Some(CellSelKind::Rows) && range.is_some_and(|g| (g.top..=g.bottom).contains(&r));
            let gname = SharedString::from(format!("trow-g-{}", key(2, r)));
            let mut seg = div()
                .id(("trow", key(2, r)))
                .group(gname.clone())
                .relative()
                .col_start(1)
                .row_start(line(r) as i16 + 2)
                .child(geo(false, r))
                .when_some(plan.as_ref().map(|p| p.least[r]).filter(|h| *h > 0.), |d, h| d.min_h(px(h)));
            if active {
                seg = seg
                    .when(r == 0, |d| d.rounded_tl(px(4.)))
                    .when(r + 1 == nrows, |d| d.rounded_bl(px(4.)))
                    .bg(segment_color(on))
                    .when(!on, |d| d.hover(|s| s.bg(Theme::table_bar_hover())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.bar_down(id, false, r, ev, window, cx);
                        }),
                    )
                    .when(moving.is_none(), |d| {
                        d.child(grip(false, on, gname, ("trow-grip", key(7, r))).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                e.grip_down(id, false, r, ev.position, window, cx);
                            }),
                        ))
                    });
                let ks: &[usize] = if r + 1 == nrows { &[r, r + 1] } else { &[r] };
                // a card's edge is nearer than a page's: the "+" keeps inside it
                let left = -15.5;
                for &k in ks {
                    let below = k > r;
                    let hovered = insert == Some((id, false, k));
                    let zone = div().id(("trow-ins", key(3, k))).absolute().cursor_control();
                    // An unmarked zone 19 × 15 left of the bar on the boundary; hovered, 24 × 22 with
                    // the round "+" on the boundary.
                    let zone = if hovered {
                        place(zone.left(px(left)).w(px(24.)), -11.5, 22., below).child(plus(9., 11.5, key(3, k)))
                    } else {
                        place(zone.left(px(left)).w(px(19.)), -8., 15., below)
                    };
                    seg = seg.child(
                        zone.tip_above("Insert row", None)
                            .on_hover(cx.listener(set_insert(false, k)))
                            .on_mouse_down(MouseButton::Left, cx.listener(do_insert(false, k))),
                    );
                    if hovered {
                        seg = seg.child(
                            place(
                                div().id(("trow-line", key(4, k))).absolute().left(px(BAR + 1.)).w(px(total - 1.)),
                                -1.,
                                2.,
                                below,
                            )
                            .bg(Theme::primary_500()),
                        );
                    }
                }
            }
            grid = grid.child(seg);
        }
        // The rows not drawn: as tall as they are, their places worked out from the drawn ones'.
        if let Some((plan, keys, known)) = long {
            grid = grid.children(plan.gaps.iter().map(|&(l, h)| div().col_start(1).row_start(l as i16 + 2).h(px(h))));
            let (geo, rows, top, ghost) =
                (ed.tables.geo.clone(), ed.tables.rows.clone(), ed.tables.row_top.clone(), self.ghost);
            grid = grid.child(
                canvas(
                    move |b, _, _| {
                        if ghost {
                            return;
                        }
                        let (mut geo, mut rows) = (geo.borrow_mut(), rows.borrow_mut());
                        let Some(rows) = rows.get_mut(&id) else { return };
                        if let Some(top) = top.get() {
                            rows.lead = f32::from(b.top() - top) + BAR;
                        }
                        let mut y = b.top() + px(BAR);
                        for r in 0..plan.drawn.len() {
                            if let Some(at) = geo.get(&(id, false, r)).filter(|_| plan.drawn[r]) {
                                if let Some(k) = keys.get(r) {
                                    rows.keep(*k, f32::from(at.size.height));
                                }
                                y = at.bottom();
                            } else if let Some(h) = known[r] {
                                geo.insert((id, false, r), Bounds::new(point(b.left(), y), size(px(BAR), px(h))));
                                y += px(h);
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        // Under the lines being moved: the place they left, shaded, and their shadow where they are.
        if let Some(Lift { cols, off, lo, hi, .. }) = lift {
            let rect = |d: Pixels| {
                if cols {
                    div().absolute().top(px(BAR)).bottom_0().left(lo + d).w(hi - lo)
                } else {
                    div().absolute().left(px(BAR)).w(px(total)).top(lo + d).h(hi - lo)
                }
            };
            grid = grid
                .child(rect(px(0.)).bg(Theme::fill_hover()))
                .child(rect(off).bg(Theme::bg_body()).shadow(crate::design::shadow::toast()));
        }
        grid = grid.children(lifted).children(head).children(head_lifted).children(col_segs);

        // Column-insert indicator and column resizers: clipped to the cell grid
        // below any pinned header row so blue lines and resize hitboxes never
        // spill above the table over the column bar and "+" insert buttons.
        let mut cell_overlays = div().absolute().inset_0();
        if let Some((_, true, k)) = insert {
            cell_overlays = cell_overlays.child(
                div()
                    .absolute()
                    .left(px(BAR + x_of(k.min(n)) - 1.))
                    .top(px(BAR + 1.))
                    .bottom_0()
                    .w(px(2.))
                    .bg(Theme::primary_500()),
            );
        }

        if whole {
            grid =
                grid.child(div().absolute().left(px(BAR)).top(px(BAR)).right_0().bottom_0().bg(Theme::block_hover()));
        }

        // Column resizers: 10px hot zones whose right edge is 3px past each border.
        let resizing = match &ed.tables.drag {
            Some(Drag::Resize { table, col, .. }) if *table == id => Some(*col),
            _ => None,
        };
        for (c, &w0) in widths.iter().enumerate() {
            let bx = BAR + x_of(c + 1);
            let group = SharedString::from(format!("tres-{}", key(5, c)));
            cell_overlays = cell_overlays.child(
                div()
                    .id(("tres", key(5, c)))
                    .absolute()
                    .left(px(bx - 7.))
                    .top(px(BAR))
                    .bottom_0()
                    .w(px(10.))
                    .group(group.clone())
                    .cursor(CursorStyle::ResizeLeftRight)
                    .child(
                        div()
                            .ml(px(5.))
                            .w(px(2.))
                            .h_full()
                            .when(resizing == Some(c), |d| d.bg(Theme::primary_500()))
                            .when(ed.tables.drag.is_none() && !ed.dragging && insert.is_none(), |d| {
                                d.group_hover(group, |s| s.bg(Theme::primary_500()))
                            }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            e.tables.insert = None;
                            e.tables.drag = Some(Drag::Resize {
                                table: id,
                                col: c,
                                x0: f32::from(ev.position.x),
                                w0,
                                live: w0,
                                avail,
                            });
                            cx.notify();
                        }),
                    ),
            );
        }
        grid = grid.child(StickyClip { child: cell_overlays.into_any_element(), st: st.clone(), top_inset: BAR });

        // Where moving lines would go: a 2px line from the bar's outer edge.
        if let Some((cols, Some(d))) = moving {
            let line = div().absolute().bg(Theme::primary_500());
            if cols {
                let wrap = div().absolute().inset_0().child(line.left(d.off).top_0().bottom_0().w(px(2.)));
                grid = grid.child(StickyClip { child: wrap.into_any_element(), st: st.clone(), top_inset: 0. });
            } else {
                grid = grid.child(line.top(d.off).left_0().right_0().h(px(2.)));
            }
        }

        // The scroller's padding leaves room for the bars and pins (its clip
        // would cut them off); negative margins keep the block's bounds on
        // the table itself. A page-level table may also use the side margins
        // (Feishu): it starts at the text column, runs on to the right one,
        // and scrolling sideways slides it over the left one.
        // Each reach also holds a pin: the row-insert one (L−25.5) needs 26
        // on the left, the last column's insert one 12 on the right. With
        // more to bleed into, the clip sits on the page margin.
        let (bl, br) = if root { ed.bleed() } else { (0., 0.) };
        let (reach, reach_r) = (bl.max(26.), br.max(12.));
        // Where the cells are drawn this frame (scroll included): a side the
        // clip cuts gets a closing line and a shade inward, as in Feishu
        // (measured there: a border-coloured line, then black 5% → 0 over 10px).
        let cells_at = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let c = cells_at.clone();
        grid = grid.child(
            canvas(move |b, _, _| c.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .left(px(BAR))
                .top(px(BAR))
                .right_0()
                .bottom_0(),
        );
        let edges = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                let Some(t) = cells_at.get() else { return };
                // Only as much as shows: on a quad thousands of points tall the gradient comes out flat.
                let page = window.content_mask().bounds;
                let (top, bottom) =
                    (t.top().max(b.top()).max(page.top()), t.bottom().min(b.bottom()).min(page.bottom()));
                if bottom <= top {
                    return;
                }
                let h = bottom - top;
                // the edge shade deepens in the dark, as the other shadows do (5% black is lost on the dark page)
                let edge = if crate::theme::dark() { 0.35 } else { 0.05 };
                let shade = |deg| {
                    linear_gradient(
                        deg,
                        linear_color_stop(crate::theme::rgbaf(0, 0, 0, edge), 0.),
                        linear_color_stop(crate::theme::rgbaf(0, 0, 0, 0.), 1.),
                    )
                };
                if t.left() < b.left() - px(0.5) {
                    window.paint_quad(fill(Bounds::new(point(b.left() + px(1.), top), size(px(10.), h)), shade(90.)));
                    window.paint_quad(fill(Bounds::new(point(b.left(), top), size(px(1.), h)), Theme::table_line()));
                }
                if t.right() > b.right() + px(0.5) {
                    window
                        .paint_quad(fill(Bounds::new(point(b.right() - px(11.), top), size(px(10.), h)), shade(270.)));
                    window.paint_quad(fill(
                        Bounds::new(point(b.right() - px(1.), top), size(px(1.), h)),
                        Theme::table_line(),
                    ));
                }
            },
        );
        let (scroll, bar) = ed
            .tables
            .hscroll
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| (ScrollHandle::new(), Default::default()))
            .clone();
        // table caption: one centred line above the table, as wide as the grid, like an
        // image description under its image. Inline formulas render unless the
        // field is being typed in. An empty one takes no room: clicking into the
        // table or picking its rows moves nothing (as in Feishu, Notion and Google Docs); the table menu's Add caption opens it, and it stays
        // while its field has the caret.
        let caption_text = t.caption.as_deref().unwrap_or_default();
        let caption_active =
            !ed.read_only && (ed.caption_is_editing(id) || ed.tables.caption_open.is_some_and(|(o, _)| o == id));
        let show_caption = root && (!caption_text.trim().is_empty() || caption_active);
        let caption_row = (show_caption && !self.ghost).then(|| ed.caption_field(id)).flatten().map(|_| {
            div()
                .id(("table-caption", id.0))
                .w_full()
                .flex()
                .mb(px(6.))
                .font_family(crate::theme::UI_FONT)
                .child(ed.caption_view(id, crate::editor::caption::CaptionKind::Table, BAR + total, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|e, _, _, cx| {
                        cx.stop_propagation();
                        e.core.clear_block_sel();
                        e.menu = None;
                        cx.notify();
                    }),
                )
        });
        div()
            .flex()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .ml(px(-reach))
                    .mt(px(-26.))
                    .mr(px(-reach_r))
                    .mb(px(-12.))
                    .child(
                        div()
                            .id(("table", id.0))
                            .w_full()
                            .pl(px(reach - BAR))
                            .pt(px(16.))
                            .pr(px(reach_r - br))
                            .pb(px(12.))
                            .overflow_x_scroll()
                            .track_scroll(&scroll)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w(px(BAR + total))
                                    .when_some(caption_row, |d, c| d.child(c))
                                    .child(grid),
                            ),
                    )
                    .child(edges.absolute().top_0().left_0().size_full())
                    // In the 12 below the cells, under the text column.
                    .child(
                        crate::editor::scrollbar::table_scrollbar(scroll, bar)
                            .absolute()
                            .left(px(reach))
                            .right(px(reach_r))
                            .bottom_0()
                            .h(px(12.)),
                    ),
            )
            .into_any_element()
    }
}
