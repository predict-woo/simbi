//! Table (table blocks) on screen: the row and column bars with their insert
//! pins, column resizing and moving lines. The operations themselves are
//! `table_ops.rs`.
mod drag;
mod draw;
mod fill;
mod rows;
pub(crate) mod size_picker;
mod sticky;
mod toolbar;

use crate::editor::table::drag::{Drag, Lift};
use crate::editor::table::fill::Filled;
use crate::editor::table::rows::{Near, Rows};
pub(crate) use crate::editor::table_ops::{CellSel, CellSelKind, first_row_text};
use crate::editor::view::Editor;
use crate::model::{BlockId, Table};
use gpui::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// Width of the row bar / height of the column bar.
const BAR: f32 = 10.;

/// How far into a cell from its left border a press selects the cell: its
/// left padding (8 in the Feishu style, 10 otherwise), so never on text.
const CELL_EDGE: f32 = 8.;

/// Window bounds of every bar segment (last frame), keyed by (table,
/// column bar?, index).
pub(crate) type Geo = Rc<RefCell<HashMap<(BlockId, bool, usize), Bounds<Pixels>>>>;

#[derive(Default)]
pub(crate) struct TableUi {
    /// The hovered insert point: (table, between columns?, boundary).
    pub(crate) insert: Option<(BlockId, bool, usize)>,
    pub(crate) drag: Option<Drag>,
    /// Lines being moved, as carried with the pointer (worked out as it moves: the bars' places
    /// are cleared before the table is drawn).
    pub(crate) lift: Option<Lift>,
    /// A table whose empty table caption was asked for (the table menu's Add caption), and whether its field has had the
    /// caret yet: the line shows till the caret has been in it and left (render.rs).
    pub(crate) caption_open: Option<(BlockId, bool)>,
    /// The pointer is on the toolbar's delete button: what would go turns red.
    pub(crate) danger: bool,
    pub(crate) filled: Option<Filled>,
    pub(crate) geo: Geo,
    /// Header rows pinned below the page top this frame, by table.
    pub(crate) stuck: Stuck,
    /// When a moving drag last scrolled the page (it runs while the pointer
    /// stays near the page's top or bottom edge).
    pub(crate) scrolled: Option<Instant>,
    /// Long tables' rows (table_rows.rs), and for them: the page's scroll and height this frame, what it
    /// shows of the list row being drawn, and where that row's top came out.
    pub(crate) rows: Rc<RefCell<HashMap<BlockId, Rows>>>,
    pub(crate) page: (ListOffset, f32),
    pub(crate) near: Option<Near>,
    pub(crate) row_top: Rc<Cell<Option<Pixels>>>,
    /// Each table's sideways scroll and its scrollbar.
    pub(crate) hscroll: RefCell<HashMap<BlockId, (ScrollHandle, Rc<crate::editor::scrollbar::Scrollbar>)>>,
}

impl TableUi {
    /// List row `ix` is drawn next: what the page can show of it, a page more each way (the list may
    /// still move by as much before it draws).
    pub(crate) fn row_at(&mut self, ix: usize) {
        let (top, h) = self.page;
        let off = f32::from(top.offset_in_item);
        self.near = Some(if ix == top.item_ix {
            Near::Span(off - h, off + 2. * h)
        } else if ix > top.item_ix {
            Near::Span(-h, 2. * h)
        } else {
            Near::End(2. * h)
        });
    }
}

pub(crate) type Stuck = Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>;

impl Editor {
    /// Column widths a table is drawn with in a text column `avail` wide (`Table::widths_in`;
    /// live while one is dragged).
    pub(crate) fn table_widths(&self, id: BlockId, t: &Table, avail: f32) -> Vec<f32> {
        let mut w = t.widths_in(avail);
        if let Some(Drag::Resize { table, col, live, .. }) = &self.tables.drag
            && *table == id
            && let Some(x) = w.get_mut(*col)
        {
            *x = *live;
        }
        w
    }

    /// The grid slot under `p`: `clamp` maps points outside the table to the
    /// nearest edge slot instead of None.
    pub(crate) fn slot_at(&self, table: BlockId, p: Point<Pixels>, clamp: bool) -> Option<(usize, usize)> {
        let geo = self.tables.geo.borrow();
        let find = |cols: bool, v: Pixels| -> Option<usize> {
            let span = |b: &Bounds<Pixels>| if cols { (b.left(), b.right()) } else { (b.top(), b.bottom()) };
            let segs: Vec<(Pixels, Pixels)> = (0..).map_while(|i| geo.get(&(table, cols, i)).map(span)).collect();
            if let Some(i) = segs.iter().position(|&(a, z)| v >= a && v < z) {
                return Some(i);
            }
            if !clamp || segs.is_empty() {
                return None;
            }
            Some(if v < segs[0].0 { 0 } else { segs.len() - 1 })
        };
        Some((find(false, p.y)?, find(true, p.x)?))
    }

    /// The cell whose left edge is under `p`, from the cell holding block
    /// `id` outwards (a table inside a cell is checked before the outer one):
    /// a press within `CELL_EDGE` of a cell's left border, in its padding,
    /// selects that one cell, as in Feishu. The column resizer keeps the
    /// border's own 3px.
    pub(crate) fn cell_edge_at(&self, id: BlockId, p: Point<Pixels>) -> Option<CellSel> {
        let mut at = self.core.cell_of(id);
        while let Some((table, _, _)) = at {
            if let Some((r, c)) = self.slot_at(table, p, false)
                && let Some(t) = self.core.table(table)
            {
                let (r, c) = t.origin(r, c);
                let left = self.tables.geo.borrow().get(&(table, true, c)).map(|b| b.left());
                if left.is_some_and(|l| p.x >= l && p.x < l + px(CELL_EDGE)) {
                    return Some(CellSel { table, anchor: (r, c), head: (r, c), kind: CellSelKind::Range });
                }
            }
            at = self.core.cell_of(table);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::BAR;
    use super::draw::col_insert_zone;
    use super::sticky::STICKY_TOP;

    use crate::model::Table;
    use gpui::{point, px};

    /// ⇧ + a mouse wheel over a wide table scrolls it sideways, the page not up or down, though
    /// the platform reports the wheel as vertical; a trackpad's swipe and a plain wheel stay as they were.
    #[test]
    fn shift_and_a_mouse_wheel_scroll_sideways() {
        use gpui::{Modifiers, ScrollDelta, ScrollEvent};
        let ev = |delta, shift| ScrollEvent {
            delta,
            modifiers: Modifiers { shift, ..Default::default() },
            ..Default::default()
        };
        let lines = |d: ScrollDelta| match d {
            ScrollDelta::Lines(p) => Some((p.x, p.y)),
            _ => None,
        };
        assert_eq!(lines(ev(ScrollDelta::Lines(point(0., -3.)), true).scroll_delta()), Some((-3., 0.)));
        assert_eq!(lines(ev(ScrollDelta::Lines(point(0., -3.)), false).scroll_delta()), Some((0., -3.)));
        // a mouse that scrolls sideways itself (or a platform that turned it) is left alone
        assert_eq!(lines(ev(ScrollDelta::Lines(point(-3., 0.)), true).scroll_delta()), Some((-3., 0.)));
        assert!(
            matches!(ev(ScrollDelta::Pixels(point(px(0.), px(-40.))), true).scroll_delta(), ScrollDelta::Pixels(p) if p.x == px(0.) && p.y == px(-40.))
        );
    }

    /// The pointer over a table's edges: its insert points draw, and light up there.
    #[gpui::test]
    fn the_pointer_over_a_tables_edge_finds_an_insert_point(cx: &mut gpui::TestAppContext) {
        use crate::model::{Block, BlockKind, Document, RichText, TableCell};
        use gpui::AppContext;
        let table = Table {
            markdown_widths: None,
            col_widths: vec![100., 100.],
            header_rows: 0,
            header_col: false,
            caption: None,
            rows: vec![vec![TableCell::empty(), TableCell::empty()]; 2],
            nowrap: vec![],
        };
        // under a line: at the window's very top the table's handle is kept inside the window, over the zone
        let blocks = vec![
            Block::new(BlockKind::Text, RichText::plain("above")),
            Block::new(BlockKind::Table(table), RichText::default()),
        ];
        let doc = Document { blocks, ..Default::default() };
        let (editor, mut vcx) = crate::design::kit::test_window(cx, move |window, cx| {
            cx.new(|cx| crate::editor::table::Editor::new(doc, std::env::temp_dir(), window, cx))
        });
        vcx.simulate_resize(gpui::size(px(1000.), px(500.)));
        vcx.run_until_parked();
        let id = vcx.update(|_, cx| editor.read(cx).core.doc.blocks[1].id);
        let draw = |vcx: &mut gpui::VisualTestContext| {
            for _ in 0..2 {
                vcx.update(|window, cx| {
                    window.refresh();
                    let a = window.draw(cx);
                    a.clear(cx);
                })
            }
        };
        for cols in [true, false] {
            draw(&mut vcx);
            let seg = vcx
                .update(|_, cx| editor.read(cx).tables.geo.borrow().get(&(id, cols, 0)).copied())
                .expect("the table's bars are placed");
            // over the first boundary, a little outside the bar
            let p = if cols { point(seg.left(), seg.top() - px(6.)) } else { point(seg.left() - px(6.), seg.top()) };
            for p in [seg.center() + point(px(30.), px(30.)), p, p + point(px(1.), px(0.))] {
                vcx.simulate_mouse_move(p, None, gpui::Modifiers::default());
                vcx.run_until_parked();
                draw(&mut vcx);
            }
            assert_eq!(
                vcx.update(|_, cx| editor.read(cx).tables.insert),
                Some((id, cols, 0)),
                "at {p:?}, the bar at {seg:?}"
            );
        }
    }

    #[test]
    fn col_insert_zone_meets_resizer_without_gap_or_overlap() {
        for hovered in [false, true] {
            let (l, t, w, h) = col_insert_zone(120., hovered);
            // Symmetrically centered on the column boundary.
            assert_eq!(l + w / 2., 120.);
            // Fits inside the 16px band above the column bar (STICKY_TOP - BAR).
            assert!(t >= -(STICKY_TOP - BAR));
            // Ends flush at BAR where the column resizer begins: zero dead zone, zero overlap.
            assert_eq!(t + h, BAR);
        }
        // The 16px "+" circle (cy = 9 inside zone) stays clear of the blue line at y >= BAR.
        let (_, t, _, _) = col_insert_zone(0., true);
        let plus_bottom = t + 9. + 8.;
        assert!(plus_bottom < BAR);
        // Even at Table::MIN_WIDTH, hovered insert zones leave room for the 20px centered grip.
        let (l0, _, w0, _) = col_insert_zone(0., true);
        let (l1, _, _, _) = col_insert_zone(Table::MIN_WIDTH, true);
        let grip_left = (Table::MIN_WIDTH - 20.) / 2.;
        let grip_right = (Table::MIN_WIDTH + 20.) / 2.;
        assert!(l0 + w0 < grip_left);
        assert!(grip_right < l1);
    }
}
