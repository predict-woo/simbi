//! Where a dragged block lands.

use crate::editor::core::{DropPlace, Seg, block_at};
use crate::editor::drag::draw::PAD;
use crate::editor::drag::{BlockDrag, BlockDrop};
use crate::editor::render::TOP;
use crate::editor::rows::{Item, flattens, visible_with_gaps};
use crate::editor::view::Editor;
use crate::model::{Block, BlockId, BlockKind};
use gpui::*;
use std::collections::{HashMap, HashSet};

/// Nesting deeper than this is refused (`pE=16`).
const MAX_DEPTH: usize = 16;

/// Children sit this far right of their parent.
const INDENT: f32 = 25.;

/// What moved blocks are drawn in: the page's rows, or the blocks of one
/// block drawn inside it (a quote, callout or column, a list nested there).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Flow {
    Rows,
    In(BlockId),
}

/// `at..end` of a flow: indices of `Editor::items`, or of the block's children.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Run {
    pub(super) flow: Flow,
    pub(super) at: usize,
    pub(super) end: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Land {
    pub(super) key: (BlockId, DropPlace),
    pub(super) run: Run,
    /// The slot as drawn over the page (window coordinates). None when it
    /// opens in a container the blocks don't come from: it is laid out
    /// there, growing the container.
    pub(super) rect: Option<Bounds<Pixels>>,
    /// Then the blocks after `index` of a flow are laid out that much lower:
    /// the container's, and those after it and after each one it is in.
    pub(super) grow: Vec<(Flow, usize, f32)>,
    /// The blocks that grow, by how much.
    pub(super) grown: Vec<(BlockId, f32)>,
}

/// A block's place among the page's rows (its child indices).
pub(super) fn row_path(p: &[Seg]) -> Option<Vec<usize>> {
    p.iter().map(|s| if let Seg::Child(i) = s { Some(*i) } else { None }).collect()
}

/// Rows come in document order, so their paths are sorted: the first row
/// not before `p`.
fn rows_before(items: &[Item], p: &[usize]) -> usize {
    items.partition_point(|it| match it {
        Item::Header => true,
        Item::Block { path, .. } => path.as_slice() < p,
        Item::Below => false,
    })
}

/// The first row after `p` and the rows under it.
pub(super) fn rows_after(items: &[Item], p: &[usize]) -> usize {
    items.partition_point(|it| match it {
        Item::Header => true,
        Item::Block { path, .. } => path.as_slice() < p || path.starts_with(p),
        Item::Below => false,
    })
}

/// A drop found by walking the page under the pointer.
struct Hit {
    target: BlockId,
    place: DropPlace,
    /// Right edge of the container (None: the target's own).
    right: Option<Pixels>,
}

pub(super) struct Walk<'a> {
    pub(super) bb: &'a HashMap<BlockId, Bounds<Pixels>>,
    pub(super) ids: &'a HashSet<BlockId>,
    pub(super) p: Point<Pixels>,
}

impl Walk<'_> {
    /// The block's rows: its own and, when its children are rows of their
    /// own, theirs.
    pub(super) fn span(&self, b: &Block) -> Option<Bounds<Pixels>> {
        let own = self.bb.get(&b.id).copied();
        if !flattens(b) {
            return own;
        }
        visible_with_gaps(&b.children, TOP)
            .into_iter()
            .filter_map(|(i, _)| self.span(&b.children[i]))
            .fold(own, |a, s| Some(a.map_or(s, |a| a.union(&s))))
    }

    fn nestable(b: &Block) -> bool {
        match b.kind {
            BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => !b.folded,
            BlockKind::Text | BlockKind::Heading { .. } => !b.children.is_empty() && !b.folded,
            _ => false,
        }
    }

    fn level(&self, list: &[Block], right: Option<Pixels>) -> Option<Hit> {
        let (x, y) = (self.p.x, self.p.y);
        let vis: Vec<(&Block, Bounds<Pixels>)> = visible_with_gaps(list, TOP)
            .into_iter()
            .filter_map(|(i, _)| Some((&list[i], self.span(&list[i])?)))
            .collect();
        let i = vis.iter().position(|(_, s)| s.bottom() >= y).unwrap_or(vis.len().checked_sub(1)?);
        let (b, span) = vis[i];
        let dragged = self.ids.contains(&b.id);
        if dragged && y >= span.top() {
            return None;
        }
        let own = *self.bb.get(&b.id)?;
        let hit = |target: BlockId, place| Some(Hit { target, place, right });
        let inside = y >= own.top() && y <= own.bottom();
        match &b.kind {
            BlockKind::Callout { .. } | BlockKind::Quote if inside => {
                let kids = visible_with_gaps(&b.children, TOP);
                let first = kids.first().and_then(|(i, _)| self.span(&b.children[*i]));
                let last = kids.last().and_then(|(i, _)| self.span(&b.children[*i]));
                if let (Some(f), Some(l)) = (first, last)
                    && y >= f.top()
                    && y <= l.bottom()
                {
                    let inset = if matches!(b.kind, BlockKind::Quote) { 0. } else { 16. };
                    return self.level(&b.children, Some(own.right() - px(inset)));
                }
                // The padding above and below the children: beside the box.
                return if y < own.center().y { self.before(&vis, i, right) } else { hit(b.id, DropPlace::After) };
            }
            _ => {}
        }
        if flattens(b) && y > own.bottom() {
            let r = self.level(&b.children, right)?;
            // Left of a last child: out to after its parent.
            let last = visible_with_gaps(&b.children, TOP).last().map(|(i, _)| b.children[*i].id);
            if r.place == DropPlace::After
                && Some(r.target) == last
                && self.bb.get(&r.target).is_some_and(|t| x < t.left() - px(5.))
            {
                return hit(b.id, DropPlace::After);
            }
            return Some(r);
        }
        if y < own.center().y {
            return self.before(&vis, i, right);
        }
        if dragged {
            return None;
        }
        if flattens(b) || (Self::nestable(b) && x - own.left() > px(36.)) {
            return hit(b.id, DropPlace::FirstChild);
        }
        hit(b.id, DropPlace::After)
    }

    /// Above block `i`: after the one before it when that has no rows below
    /// it (nesting under it when far enough right), else before `i`.
    fn before(&self, vis: &[(&Block, Bounds<Pixels>)], i: usize, right: Option<Pixels>) -> Option<Hit> {
        let b = vis[i].0;
        let hit = |target: BlockId, place| Some(Hit { target, place, right });
        match i.checked_sub(1).map(|j| vis[j].0) {
            Some(prev) if !flattens(prev) => {
                if self.ids.contains(&prev.id) {
                    return if self.ids.contains(&b.id) { None } else { hit(b.id, DropPlace::Before) };
                }
                let left = self.bb.get(&prev.id)?.left();
                if Self::nestable(prev) && self.p.x - left > px(36.) {
                    hit(prev.id, DropPlace::FirstChild)
                } else {
                    hit(prev.id, DropPlace::After)
                }
            }
            _ if self.ids.contains(&b.id) => None,
            _ => hit(b.id, DropPlace::Before),
        }
    }
}

impl Editor {
    /// The slot drawn over the page: at the drop's line, as wide as the
    /// place the blocks land in and as tall as they are. Moving down, the
    /// blocks above it moved up by the blocks' height.
    pub(super) fn slot_rect(&self, d: &BlockDrag, drop: &BlockDrop, run: Run) -> Bounds<Pixels> {
        let h = d.size.height;
        let gap = px(d.pitch) - h;
        let l = drop.line;
        let left = l.left() + if drop.place == DropPlace::FirstChild { px(INDENT) } else { px(0.) };
        // The bottom of what is above the slot.
        let above = if drop.place == DropPlace::Before { l.top() - gap } else { l.top() };
        let down = d.from_run.is_some_and(|f| f.flow == run.flow && run.at >= f.end);
        let top = if down { above - h } else { above + gap };
        Bounds {
            origin: point(left - px(PAD), top),
            size: size((l.right() - left).max(px(INDENT * 2.)) + px(2. * PAD), h),
        }
    }

    /// The slot's size, which the card over it shares: as wide as where the
    /// blocks land (or came from) and PAD either side, as tall as they are.
    pub(super) fn drag_box(&self, d: &BlockDrag) -> Size<Pixels> {
        let w = match &d.land {
            Some(Land { rect: Some(r), .. }) => Some(r.size.width),
            Some(_) => self.drag_fx.borrow().spacer.as_ref().and_then(|(_, r)| r.get()).map(|r| r.size.width),
            None => None,
        };
        size(w.unwrap_or(d.size.width + px(2. * PAD)), d.size.height)
    }

    /// The flow block `id` is drawn in, and its index there.
    pub(super) fn place_of(&self, id: BlockId) -> Option<(Flow, usize)> {
        let path = self.core.path(id)?;
        if let Some(rows) = row_path(&path) {
            let ix = rows_before(&self.items, &rows);
            if matches!(self.items.get(ix), Some(Item::Block { path, .. }) if *path == rows) {
                return Some((Flow::Rows, ix));
            }
        }
        let Seg::Child(i) = *path.last()? else { return None };
        Some((Flow::In(self.core.parent_of(id)?.id), i))
    }

    /// Where the moved blocks are drawn: a run of rows (with the rows under
    /// them), or of one container's blocks.
    pub(super) fn run_of(&self, ids: &[BlockId]) -> Option<Run> {
        let places: Vec<(Flow, usize)> = ids.iter().map(|id| self.place_of(*id)).collect::<Option<_>>()?;
        let (flow, at) = *places.first()?;
        if places.iter().any(|(f, _)| *f != flow) {
            return None;
        }
        let end = match flow {
            Flow::Rows => rows_after(&self.items, &row_path(&self.core.path(*ids.last()?)?)?),
            Flow::In(_) => places.last()?.1 + 1,
        };
        Some(Run { flow, at, end })
    }

    /// Where blocks dropped `place` of `target` are drawn.
    pub(super) fn landing(&self, target: BlockId, place: DropPlace) -> Option<Run> {
        let (flow, i) = self.place_of(target)?;
        let at = match (flow, place) {
            // Under a row that has (or will have) rows under it.
            (Flow::Rows, DropPlace::FirstChild) if self.core.kind_of(target)?.nests() => i + 1,
            (_, DropPlace::FirstChild) => return Some(Run { flow: Flow::In(target), at: 0, end: 0 }),
            (Flow::Rows, DropPlace::After) => rows_after(&self.items, &row_path(&self.core.path(target)?)?),
            (_, DropPlace::After) => i + 1,
            (_, DropPlace::Before) => i,
        };
        Some(Run { flow, at, end: at })
    }

    pub(super) fn find_drop(&self, p: Point<Pixels>, ids: &[BlockId]) -> Option<BlockDrop> {
        if !self.list.viewport_bounds().contains(&p) {
            return None;
        }
        let laid = self.block_bounds.borrow();
        // A slot laid out in a container grows it and those it is in: find
        // the drop against them as they were.
        let grown = self.block_drag.as_ref().and_then(|d| d.land.as_ref()).map_or(&[][..], |l| &l.grown);
        let mut was;
        let bb = if grown.is_empty() {
            &*laid
        } else {
            was = laid.clone();
            for (id, g) in grown {
                if let Some(b) = was.get_mut(id) {
                    b.size.height -= px(*g);
                }
            }
            &was
        };
        let set: HashSet<BlockId> = ids.iter().copied().collect();
        let w = Walk { bb, ids: &set, p };
        // Only the top-level blocks on screen (and one either side) can be
        // under the pointer: a long page has tens of thousands.
        let blocks = &self.core.doc.blocks;
        let top = self.rendered_top.get().map_or(0..blocks.len(), |(a, z)| {
            let z = (z + 2).min(blocks.len());
            a.saturating_sub(1).min(z)..z
        });
        let hit = w.level(&blocks[top], None)?;
        let core = &self.core;
        // Where the blocks land: the parent they join.
        let parent = match hit.place {
            DropPlace::FirstChild => Some(hit.target),
            _ => core.parent_of(hit.target).map(|b| b.id),
        };
        let chain: Vec<&Block> = match parent {
            Some(par) => {
                let path = core.path(par)?;
                (1..=path.len()).filter_map(|n| block_at(&core.doc.blocks, &path[..n])).collect()
            }
            None => vec![],
        };
        if chain.len() + 1 > MAX_DEPTH {
            return None;
        }
        let in_quote = chain.iter().any(|b| matches!(b.kind, BlockKind::Quote));
        let in_callout = chain.iter().any(|b| matches!(b.kind, BlockKind::Callout { .. }));
        for id in ids {
            let ok = match core.kind_of(*id)? {
                BlockKind::Quote => !in_quote,
                BlockKind::Callout { .. } | BlockKind::Table(_) => !in_quote && !in_callout,
                _ => true,
            };
            if !ok {
                return None;
            }
        }

        let t = core.block(hit.target)?;
        let own = *bb.get(&hit.target)?;
        let span = w.span(t)?;
        let right = hit.right.unwrap_or(own.right());
        let top = match hit.place {
            DropPlace::Before => own.top(),
            DropPlace::After => span.bottom(),
            DropPlace::FirstChild => own.bottom(),
        };
        let line =
            Bounds::from_corners(point(own.left(), top), point(right.max(own.left() + px(INDENT * 2.)), top + px(2.)));
        let area = chain
            .last()
            .filter(|b| !matches!(b.kind, BlockKind::Callout { .. }))
            .and_then(|b| Some((b.id, w.span(b)?)));
        Some(BlockDrop { target: hit.target, place: hit.place, line, area })
    }
}

#[cfg(test)]
mod tests {
    use super::{row_path, rows_after, rows_before};
    use crate::editor::core::Seg;
    use crate::editor::rows::Item;

    #[test]
    fn rows_are_found_by_their_paths_in_document_order() {
        let row = |p: &[usize]| Item::Block { path: p.to_vec(), gap: 0. };
        let items = vec![
            Item::Header,
            row(&[0]),
            row(&[1]),
            row(&[1, 0]),
            row(&[1, 0, 0]),
            row(&[1, 1]),
            row(&[2]),
            Item::Below,
        ];
        assert_eq!(rows_before(&items, &[1]), 2);
        assert_eq!(rows_before(&items, &[1, 1]), 5);
        // A row with rows under it ends after the last of them.
        assert_eq!(rows_after(&items, &[1]), 6);
        assert_eq!(rows_after(&items, &[1, 0]), 5);
        assert_eq!(rows_after(&items, &[2]), 7);
        assert_eq!(rows_before(&items, &[3]), 7);
        assert_eq!(row_path(&[Seg::Child(1), Seg::Child(0)]), Some(vec![1, 0]));
        assert_eq!(row_path(&[Seg::Child(1), Seg::Cell(0, 0, 0)]), None);
    }
}
