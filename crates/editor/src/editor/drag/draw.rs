//! What a drag shows: the block under the pointer, and a flash where it came down.

use crate::editor::block::{Env, R};
use crate::editor::core::siblings_at;
use crate::editor::drag::BlockDrag;
use crate::editor::drag::place::{Flow, Walk, row_path, rows_after};
use crate::editor::render::TOP;
use crate::editor::rows::margins;
use crate::editor::view::Editor;
use crate::model::{Block, BlockId, Table};
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

const FLASH: Duration = Duration::from_millis(2000);

/// The slot and the card over it reach this far past the blocks either side.
pub(super) const PAD: f32 = 4.;

/// A taller card is cut here (the slot keeps the blocks' height).
pub(super) const CARD_MAX_H: f32 = 360.;

impl Editor {
    /// Moved blocks flash in the accent for 2s, as light as the
    /// selected-block tint.
    pub(crate) fn drop_flash_el(&self, id: BlockId) -> Option<Div> {
        let (ids, t0) = self.drop_flash.as_ref()?;
        if !ids.contains(&id) {
            return None;
        }
        let k = t0.elapsed().as_secs_f32() / FLASH.as_secs_f32();
        let a = if k < 0.2 {
            k / 0.2
        } else if k < 0.8 {
            1.
        } else {
            ((1. - k) / 0.2).max(0.)
        };
        Some(div().absolute().inset_0().rounded(px(3.)).bg(Theme::block_selected().opacity(a)))
    }

    /// Ends the flash once it has run (and keeps frames coming until then).
    pub(crate) fn tick_drop_flash(&mut self, window: &mut Window) {
        if let Some((_, t0)) = &self.drop_flash {
            if t0.elapsed() >= FLASH {
                self.drop_flash = None;
            }
            window.request_animation_frame();
        }
    }

    /// The layer over the page while blocks move: the grabbing cursor, the
    /// slot, and the card following the pointer.
    pub(crate) fn block_drag_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.block_drag.as_ref().filter(|d| d.started)?;
        let o = self.content_origin.get();
        let mut layer = div().id("block-drag-overlay").absolute().inset_0().occlude().cursor(CursorStyle::ClosedHand);
        let rect = |b: Bounds<Pixels>| {
            div().absolute().left(b.left() - o.x).top(b.top() - o.y).w(b.size.width).h(b.size.height)
        };
        if let Some((id, a)) = d.drop.as_ref().and_then(|drop| drop.area) {
            // As drawn: moved with the blocks around it, around the slot.
            let (t, b) = self.painted_span(id);
            let mut a = Bounds::from_corners(point(a.left(), a.top() + px(t)), point(a.right(), a.bottom() + px(b)));
            if let Some(r) = d.land.as_ref().and_then(|l| l.rect) {
                a = a.union(&r);
            }
            layer = layer.child(rect(a).rounded(px(3.)).bg(Theme::primary().opacity(25. / 255.)));
        }
        if let Some((s, a)) = &self.drag_fx.borrow().slot {
            let [x, y, w, h] = s.p;
            layer = layer.child(
                rect(Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) })
                    .rounded(px(crate::design::radius::ROW))
                    .bg(crate::theme::Theme::drop_slot().opacity(a.unit())),
            );
        }
        // The card keeps the pointer where it grabbed the handle.
        let card = d.at - d.grab - o;
        Some(
            deferred(layer.child(self.drag_ghost(d, cx)?.left(card.x).top(card.y)))
                .with_priority(crate::design::layer::LIFT)
                .into_any_element(),
        )
    }

    /// How far the top and the bottom of block `id` (with any rows under it)
    /// are drawn from where they were before the drag.
    fn painted_span(&self, id: BlockId) -> (f32, f32) {
        let Some((flow, ix)) = self.place_of(id) else { return (0., 0.) };
        let grown = self
            .block_drag
            .as_ref()
            .and_then(|d| d.land.as_ref())
            .and_then(|l| l.grown.iter().find(|g| g.0 == id))
            .map_or(0., |g| g.1);
        let last = match flow {
            Flow::Rows => self
                .core
                .path(id)
                .and_then(|p| row_path(&p))
                .map_or(ix, |p| rows_after(&self.items, &p).saturating_sub(1).max(ix)),
            Flow::In(_) => ix,
        };
        (self.room(flow, ix).0, self.room(flow, last).0 + grown)
    }

    /// The moved blocks, drawn again on a card the slot's size and shape,
    /// lifted (the page's colour and a soft shadow), with the handle beside
    /// them as on the page. A tall card is cut at `CARD_MAX_H`.
    fn drag_ghost(&self, d: &BlockDrag, cx: &mut Context<Self>) -> Option<Div> {
        let b = self.drag_box(d);
        let w = f32::from(b.width) - 2. * PAD;
        if d.size.width <= px(0.) {
            return None;
        }
        let r = R {
            ed: self,
            units: Rc::new(std::cell::OnceCell::from(vec![])),
            eqnos: self.frame.eqnos.clone(),
            focused: false,
            selected: Rc::new(HashSet::new()),
            targets: RefCell::new(vec![]),
            flat: None,
            cache: Rc::new(RefCell::new(HashMap::new())),
            bounds: Rc::new(RefCell::new(HashMap::new())),
            ghost: true,
        };
        let core = &self.core;
        let mut col = div().flex().flex_col().pl(px(PAD)).w(b.width);
        let mut prev_mb: Option<f32> = None;
        for id in &d.ids {
            let Some(path) = core.path(*id) else { continue };
            let Some((list, ix)) = siblings_at(&core.doc.blocks, &path) else { continue };
            let b = &list[ix];
            let depth = path.len() - 1;
            let env = Env { depth, root: depth == 0, width: w, ..TOP };
            let (mt, mb) = margins(b, env);
            col = col
                .child(div().w(px(w)).mt(px(prev_mb.map_or(0., |p| p.max(mt)))).child(r.block(b, list, ix, env, cx)));
            prev_mb = Some(mb);
        }
        let h = b.height.min(px(CARD_MAX_H));
        let card = div()
            .absolute()
            .size_full()
            .overflow_hidden()
            .rounded(px(crate::design::radius::ROW))
            .bg(crate::theme::raised(Theme::bg_body()))
            .shadow(crate::design::shadow::toast())
            .child(col);
        let (id, at) = d.handle;
        Some(
            div()
                .absolute()
                .w(b.width)
                .h(h)
                .child(card)
                .children(self.handle_face(id).map(|f| div().absolute().left(at.x).top(at.y).child(f))),
        )
    }
}

/// The list a block sits in, and its index there.
pub(super) fn ids_union(
    w: &Walk,
    index: &rustc_hash::FxHashMap<BlockId, &Block>,
    ids: &[BlockId],
) -> Option<Bounds<Pixels>> {
    ids.iter().filter_map(|id| w.span(index.get(id)?)).reduce(|a, b| a.union(&b))
}

impl R<'_> {
    /// A table on the drag card: cells and borders only (the page's table
    /// keeps its own bar and scroll state).
    pub(crate) fn ghost_table(&self, b: &Block, t: &Table, avail: f32, cx: &mut Context<Editor>) -> AnyElement {
        let env = Env { cell: true, root: false, ..TOP };
        let widths = self.ed.table_widths(b.id, t, avail);
        let n = widths.len();
        let mut grid = div().grid().grid_col_widths(widths.clone()).w(px(widths.iter().sum()));
        for (r, c, cell) in t.cells() {
            let (rs, cs) = (cell.rowspan.max(1) as usize, cell.colspan.max(1) as usize);
            let header = r < t.header_rows || (t.header_col && c == 0);
            let bg = cell.bg.as_ref().and_then(|x| crate::theme::block_bg(&x.0)).or(header.then(Theme::table_header));
            grid = grid.child(
                div()
                    .row_start(r as i16 + 1)
                    .row_end((r + rs) as i16 + 1)
                    .col_start(c as i16 + 1)
                    .col_end((c + cs) as i16 + 1)
                    .w(px(widths[c..(c + cs).min(n)].iter().sum()))
                    .p(px(8.))
                    .pb(px(9.))
                    .when(r == 0, |d| d.border_t_1())
                    .when(c == 0, |d| d.border_l_1())
                    .border_r_1()
                    .border_b_1()
                    .border_color(Theme::line_border())
                    .when_some(bg, |d, c| d.bg(c))
                    .child(self.blocks(&cell.blocks, env, cx)),
            );
        }
        div().child(grid).into_any_element()
    }
}
