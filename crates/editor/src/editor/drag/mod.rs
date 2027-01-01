//! Moving blocks by their handle: press the handle,
//! move past 2px and a card of the blocks follows the pointer. Where they
//! land a grey slot their size opens, the blocks between
//! slide aside on springs, drawn moved rather than laid out
//! again, and once let go the blocks glide from the card into it.
mod draw;
pub(super) mod motion;
pub(super) mod place;

use crate::design::motion::Spring;
use crate::editor::core::{BlockSel, DropPlace};
use crate::editor::drag::draw::{CARD_MAX_H, PAD, ids_union};
use crate::editor::drag::place::{Flow, Land, Run, Walk};
use crate::editor::render::TOP;
use crate::editor::rows::{Item, visible_with_gaps};
use crate::editor::view::Editor;
use crate::model::BlockId;
use gpui::*;
use std::collections::HashSet;
use std::time::Instant;

pub(crate) struct BlockDrag {
    /// The moved blocks, topmost only, in document order.
    pub(crate) ids: Vec<BlockId>,
    /// A multi-block selection the press started on (the handle menu narrows
    /// the selection to its block; dragging moves them all).
    sel: Option<BlockSel>,
    from: Point<Pixels>,
    at: Point<Pixels>,
    pub(crate) started: bool,
    drop: Option<BlockDrop>,
    scrolled: Option<Instant>,
    /// Size of the moved blocks on the page when the drag started.
    size: Size<Pixels>,
    /// The pointer from the card's top-left, as pressed: the card keeps it.
    grab: Point<Pixels>,
    /// The handle pressed, and where it sits on the card.
    handle: (BlockId, Point<Pixels>),
    /// The window was active at the press (losing focus cancels).
    active: Option<bool>,
    /// Where the blocks are taken from (None: from several containers), and
    /// how far the blocks after them close up: their height and the margin
    /// above them.
    from_run: Option<Run>,
    pitch: f32,
    land: Option<Land>,
}

#[derive(Clone, Debug)]
struct BlockDrop {
    target: BlockId,
    place: DropPlace,
    /// The 2px line (window coordinates): where dropped files land, and
    /// where an image goes beside another.
    line: Bounds<Pixels>,
    /// The container the blocks land in, tinted (as laid out before the drag).
    area: Option<(BlockId, Bounds<Pixels>)>,
}

impl Editor {
    pub(crate) fn is_dragged(&self, id: BlockId) -> bool {
        self.block_drag.as_ref().is_some_and(|d| d.started && d.ids.contains(&id))
    }

    /// A press on a block handle: the drag starts once the pointer moves.
    pub(crate) fn press_handle(&mut self, id: BlockId, at: Point<Pixels>) {
        self.core.extra.clear();
        if self.core.kind_of(id).is_none() {
            return;
        }
        let multi = self.core.block_sel_ids();
        let (ids, sel) = if multi.len() > 1 && multi.contains(&id) {
            (multi, self.core.block_sel)
        } else {
            // A folded heading carries its hidden section.
            let keep = self.core.block_sel;
            self.core.select_block(id);
            let ids = self.core.block_sel_ids();
            self.core.block_sel = keep;
            (ids, None)
        };
        let bb = self.block_bounds.borrow();
        let empty = HashSet::new();
        let w = Walk { bb: &bb, ids: &empty, p: at };
        let index = crate::editor::core::block_index(&self.core.doc);
        let union = ids_union(&w, &index, &ids);
        drop(bb);
        let size = union.map_or(size(px(0.), px(0.)), |b| b.size);
        // The card starts as the blocks' slot: where they are, PAD wider.
        let card = union.map_or(at, |b| point(b.left() - px(PAD), b.top()));
        // The card carries the full handle: a narrow one's grip (columns) is its right end.
        let handle = self
            .handle_rect(id, false)
            .map_or(point(px(-48. - PAD), px(0.)), |h| point(h.right() - px(42.), h.top()) - card);
        let run = self.run_of(&ids);
        // The margin that goes with them: below them (above the block
        // after), or above them when they end their list.
        let gap = match run {
            Some(Run { flow: Flow::Rows, at, end }) => [end, at]
                .iter()
                .find_map(|i| match self.items.get(*i) {
                    Some(Item::Block { gap, .. }) => Some(*gap),
                    _ => None,
                })
                .unwrap_or(0.),
            Some(Run { flow: Flow::In(p), at, end }) => self.core.block(p).map_or(0., |p| {
                let gaps = visible_with_gaps(&p.children, TOP);
                gaps.iter().find(|(i, _)| *i >= end).or(gaps.iter().find(|(i, _)| *i == at)).map_or(0., |(_, g)| *g)
            }),
            None => 0.,
        };
        let pitch = f32::from(size.height) + gap;
        self.block_drag = Some(BlockDrag {
            ids,
            sel,
            from: at,
            at,
            started: false,
            drop: None,
            scrolled: None,
            size,
            grab: at - card,
            handle: (id, handle),
            active: None,
            from_run: run,
            pitch,
            land: None,
        });
    }

    pub(crate) fn block_drag_move(
        &mut self,
        at: Point<Pixels>,
        pressed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !pressed {
            return self.end_block_drag(None, window, cx);
        }
        let Some(d) = &mut self.block_drag else { return };
        d.at = at;
        if !d.started {
            let m = d.at - d.from;
            if f32::from(m.x).hypot(f32::from(m.y)) <= 2. {
                return;
            }
            d.started = true;
            // Pressed on a picture, the press also began a text drag: the move is the block's.
            self.dragging = false;
            if let Some(sel) = d.sel {
                self.core.block_sel = Some(sel);
            }
            self.menu = None;
            self.slash = None;
            self.toolbar_hidden = true;
        }
        self.update_block_drop();
        cx.notify();
    }

    pub(crate) fn end_block_drag(&mut self, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.block_drag.take() else { return };
        if !d.started {
            return;
        }
        self.toolbar_hidden = false;
        let m = at.unwrap_or(d.at) - d.from;
        // A press that hardly moved is a click.
        if f32::from(m.x).hypot(f32::from(m.y)) > 10.
            && let Some(drop) = d.drop
            && self.core.move_blocks(&d.ids, drop.target, drop.place)
        {
            self.core.clear_block_sel();
            // The page is laid out anew as it was drawn; the blocks glide
            // from the card into their slot.
            let fx = self.drag_fx.get_mut();
            let slot = fx
                .slot
                .as_ref()
                .filter(|(_, a)| a.to > 0.)
                .map(|(s, _)| point(px(s.p[0]), px(s.p[1])))
                .or_else(|| fx.spacer.as_ref().and_then(|(_, r)| r.get()).map(|r| r.origin));
            fx.moves.clear();
            fx.slot = None;
            if let Some(slot) = slot {
                let card = d.at - d.grab;
                let by = [f32::from(card.x - slot.x), f32::from(card.y - slot.y)];
                for id in &d.ids {
                    fx.moves.insert(*id, (Spring::from_to(by, [0.; 2]), fx.frame, true));
                }
            }
            self.drop_flash = Some((d.ids, Instant::now()));
            self.changed_preserving_viewport(window, cx);
        }
        cx.notify();
    }

    /// Recomputes the drop under the pointer from last frame's layout, and
    /// the slot it opens.
    fn update_block_drop(&mut self) {
        let Some(d) = &self.block_drag else { return };
        if !d.started {
            return;
        }
        // The card finds the drop: the left of the blocks on it (for the
        // column and nesting) at its middle.
        let card = d.at - d.grab;
        let p = point(card.x + px(PAD), card.y + d.size.height.min(px(CARD_MAX_H)) / 2.);
        // Over the slot, it stays: the blocks around it moved for it.
        let slot = d
            .land
            .as_ref()
            .and_then(|l| l.rect.or_else(|| self.drag_fx.borrow().spacer.as_ref().and_then(|(_, r)| r.get())));
        if d.drop.is_some() && slot.is_some_and(|r| r.contains(&p)) {
            return;
        }
        let drop = self.find_drop(p, &d.ids);
        let key = drop.as_ref().map(|d| (d.target, d.place));
        let land = match (key, &d.land) {
            (Some(k), Some(l)) if l.key == k => Some(l.clone()),
            (Some((target, place)), _) => self.landing(target, place).map(|run| Land {
                key: (target, place),
                run,
                rect: None,
                grow: vec![],
                grown: vec![],
            }),
            _ => None,
        };
        let land = land.map(|mut l| {
            let spacer = matches!(l.run.flow, Flow::In(_)) && d.from_run.is_none_or(|f| f.flow != l.run.flow);
            l.rect = None;
            (l.grow, l.grown) = (vec![], vec![]);
            match (spacer, l.run.flow, &drop) {
                (true, Flow::In(p), _) => (l.grow, l.grown) = self.growth(p, d.pitch),
                (false, _, Some(drop)) => l.rect = Some(self.slot_rect(d, drop, l.run)),
                _ => {}
            }
            l
        });
        if let Some(d) = &mut self.block_drag {
            d.drop = drop;
            d.land = land;
        }
    }

    /// Where dropped files land: the block-drag drop under `p` (target,
    /// place and the 2px line).
    pub(crate) fn file_drop_at(&self, p: Point<Pixels>) -> Option<(BlockId, DropPlace, Bounds<Pixels>)> {
        self.find_drop(p, &[]).map(|d| (d.target, d.place, d.line))
    }

    /// Within 20px of the page's top or bottom edge the page scrolls 6px
    /// every 10ms; the drop follows the page.
    pub(crate) fn block_autoscroll(&mut self, window: &mut Window) {
        let active = window.is_window_active();
        if let Some(d) = &mut self.block_drag
            && *d.active.get_or_insert(active)
            && !active
        {
            // Leaving the window drops nothing.
            self.block_drag = None;
            self.toolbar_hidden = false;
            return;
        }
        self.update_block_drop();
        let v = self.list.viewport_bounds();
        let Some(d) = &mut self.block_drag else { return };
        let dir = if !d.started {
            0.
        } else if d.at.y < v.top() + px(20.) {
            -1.
        } else if d.at.y > v.bottom() - px(20.) {
            1.
        } else {
            0.
        };
        if dir == 0. {
            d.scrolled = None;
            return;
        }
        let now = Instant::now();
        let dt = d.scrolled.map_or(0., |t| (now - t).as_secs_f32().min(0.05));
        d.scrolled = Some(now);
        self.list.scroll_by(px(dir * 600. * dt));
        window.request_animation_frame();
    }
}
