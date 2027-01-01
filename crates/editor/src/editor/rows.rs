//! The page as a list of rows: which blocks have one of their own, and which change with an edit.

use crate::editor::block::Env;
use crate::editor::core;
use crate::editor::core::TITLE;
use crate::editor::render::TOP;
use crate::editor::reveal::TYPEWRITER_LINE;
use crate::editor::view::Editor;
use crate::model::{Block, BlockId, BlockKind};
use crate::theme;
use gpui::*;
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};

fn row_key(seed: u64, gap: f32, depth: usize, b: &Block, orders: &rustc_hash::FxHashMap<BlockId, String>) -> u64 {
    let mut h = FxHasher::default();
    seed.hash(&mut h);
    gap.to_bits().hash(&mut h);
    depth.hash(&mut h);
    hash_block(b, orders, &mut h);
    h.finish()
}

/// The rows of `list` (at `path`) and of the children with rows of their own, with their keys.
#[allow(clippy::too_many_arguments)]
pub(super) fn rows(
    list: &[Block],
    orders: &rustc_hash::FxHashMap<BlockId, String>,
    path: &mut Vec<usize>,
    lead: f32,
    seed: u64,
    items: &mut Vec<Item>,
    keys: &mut Vec<u64>,
) {
    for (n, (ix, gap)) in visible_with_gaps(list, TOP).into_iter().enumerate() {
        // A nested column starts 8px below its parent (`children_of`).
        let gap = gap + if n == 0 { lead } else { 0. };
        path.push(ix);
        items.push(Item::Block { path: path.clone(), gap });
        keys.push(row_key(seed, gap, path.len(), &list[ix], orders));
        if flattens(&list[ix]) {
            rows(&list[ix].children, orders, path, 8., seed, items, keys);
        }
        path.pop();
    }
}

/// The rows after `c` (a change of the page's shape, the headings as they were) from the last ones
/// (`items`, their keys `base`, listed for the top-level blocks `tops`): those of the top-level
/// blocks it touched and of the first shown after them listed again, the others kept, their paths
/// moved along (a million characters' ~27,000 rows took ~3 ms to list again at each Enter): the rows
/// from `.0` to `.1` replaced by as many as from `.0` to `.2`. None, and nothing changed, when that
/// can't be told.
#[allow(clippy::too_many_arguments)]
pub(super) fn splice_rows(
    core: &core::Core,
    items: &mut Vec<Item>,
    base: &mut Vec<u64>,
    tops: &mut Vec<BlockId>,
    c: &core::Changes,
    orders: &rustc_hash::FxHashMap<BlockId, String>,
    seed: u64,
    head: u64,
    below: u64,
) -> Option<(usize, usize, usize)> {
    let blocks = &core.doc.blocks;
    let (n, w) = (blocks.len(), tops.len());
    if items.len() != base.len() || items.len() < 2 {
        return None;
    }
    let told: rustc_hash::FxHashSet<BlockId> =
        c.ids.iter().chain(&c.moved).copied().filter(|id| *id != TITLE).collect();
    let gone: rustc_hash::FxHashSet<BlockId> = c.gone.iter().copied().collect();
    // the top-level blocks touched, where they were and where they are (looked up, not walked to: a
    // walk over the page's blocks took a millisecond or more, its memory cold)
    let (mut p, mut was_end, mut end) = (usize::MAX, 0, 0);
    for (i, id) in tops.iter().enumerate() {
        if told.contains(id) || gone.contains(id) {
            p = p.min(i);
            was_end = i + 1
        }
    }
    for id in &told {
        let Some(core::Seg::Child(i)) = core.path(*id).and_then(|p| p.first().copied()) else { continue };
        p = p.min(i);
        end = end.max(i + 1);
    }
    if p == usize::MAX {
        return None;
    }
    // before `p` and the last `same` as they were
    let same = (n - end.max(p)).min(w - was_end.max(p));
    let q = n - same;
    let delta = n as isize - w as isize;
    // whether the blocks from `p` on are under a folded heading: the headings before, back to one
    // of the first level
    let mut hide: Option<u8> = None;
    let mut stop = u8::MAX;
    for b in blocks[..p].iter().rev() {
        if let BlockKind::Heading { level, .. } = b.kind
            && level < stop
        {
            if b.folded {
                hide = Some(level)
            }
            stop = level;
            if stop <= 1 {
                break;
            }
        }
    }
    let rows_from = |ix: usize| {
        1 + items[1..items.len() - 1].partition_point(|i| matches!(i, Item::Block { path, .. } if path[0] < ix))
    };
    let ia = rows_from(p);
    let mut prev = items[1..ia].iter().rev().find_map(|i| match i {
        Item::Block { path, .. } if path.len() == 1 => Some(margins(&blocks[path[0]], TOP).1),
        _ => None,
    });
    let (mut new, mut keys) = (vec![], vec![]);
    let mut ix = p;
    while ix < n {
        let b = &blocks[ix];
        ix += 1;
        if let Some(level) = hide {
            match b.kind {
                BlockKind::Heading { level: l, .. } if l <= level => hide = None,
                _ => continue,
            }
        }
        if let BlockKind::Heading { level, .. } = b.kind
            && b.folded
        {
            hide = Some(level)
        }
        let (mt, mb) = margins(b, TOP);
        let gap = prev.map(|p| p.max(mt)).unwrap_or(0.);
        prev = Some(mb);
        new.push(Item::Block { path: vec![ix - 1], gap });
        keys.push(row_key(seed, gap, 1, b, orders));
        if flattens(b) {
            rows(&b.children, orders, &mut vec![ix - 1], 8., seed, &mut new, &mut keys)
        }
        // through the first shown after the blocks touched, whose margin above may have changed
        if ix > q {
            break;
        }
    }
    let was = (ix as isize - delta) as usize;
    let ib = rows_from(was);
    let after = items.split_off(ib);
    items.truncate(ia);
    let made = new.len();
    items.extend(new);
    let from = items.len();
    items.extend(after);
    if delta != 0 {
        items[from..].iter_mut().for_each(|i| {
            if let Item::Block { path, .. } = i {
                path[0] = (path[0] as isize + delta) as usize
            }
        })
    }
    base[0] = head;
    *base.last_mut().unwrap() = below;
    base.splice(ia..ib, keys);
    tops.splice(p..was, blocks[p..ix].iter().map(|b| b.id));
    Some((ia, ib, ia + made))
}

/// One row of the virtualized page.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    /// Title and meta row.
    Header,
    /// A block (child indices from the top level) and the collapsed margin
    /// above it. The children of text, heading and list blocks get rows of
    /// their own, so a long nested list doesn't make one huge row.
    Block { path: Vec<usize>, gap: f32 },
    /// The click area below the last block.
    Below,
}

/// Text, heading and list blocks whose children are drawn as separate rows.
pub(super) fn flattens(b: &Block) -> bool {
    !b.children.is_empty() && !b.folded && b.kind.nests()
}

/// Changes whenever a block's subtree may lay out differently (its own row
/// only when its children are rows of their own).
///
/// Text is keyed by length only: the list re-measures every visible row each
/// frame anyway, so a same-length edit (⌘B on a whole paragraph) can at worst
/// leave an off-screen row's cached height stale until it scrolls into view.
/// Hashing the text itself costs ~3ms per keystroke on a 1M-character page
/// (73k blocks), measured with harness/perf/b1m.txt.
pub(super) fn hash_block(b: &Block, orders: &rustc_hash::FxHashMap<BlockId, String>, h: &mut impl Hasher) {
    b.id.hash(h);
    std::mem::discriminant(&b.kind).hash(h);
    b.text.text.len().hash(h);
    b.text.runs.len().hash(h);
    b.folded.hash(h);
    match &b.kind {
        BlockKind::Heading { level, .. } => (level, orders.get(&b.id)).hash(h),
        BlockKind::Code { wrap, show_code, lines, .. } => (wrap, show_code, lines).hash(h),
        BlockKind::Image { src, width, height, caption, crop, .. } => (
            src,
            width.map(f32::to_bits),
            height.map(f32::to_bits),
            caption.as_ref().map(String::len),
            crop.map(|c| c.map(f32::to_bits)),
        )
            .hash(h),
        BlockKind::Table(t) => {
            t.col_widths.iter().for_each(|w| w.to_bits().hash(h));
            (t.header_rows, t.header_col, t.caption.as_ref().map(String::len), &t.nowrap).hash(h);
            for row in &t.rows {
                for cell in row {
                    (cell.colspan, cell.rowspan, &cell.bg, &cell.valign).hash(h);
                    cell.blocks.iter().for_each(|b| hash_block(b, orders, h));
                }
            }
        }
        _ => {}
    }
    b.children.len().hash(h);
    if !flattens(b) {
        b.children.iter().for_each(|c| hash_block(c, orders, h));
    }
}

pub(super) fn margins(b: &Block, env: Env) -> (f32, f32) {
    if env.cell {
        return (0., 0.);
    }
    let (mt, mb) = match &b.kind {
        BlockKind::Heading { level, .. } => {
            let m = theme::heading_metrics(*level);
            (m.mt, m.mb)
        }
        // Decorated blocks and code keep a little more air than text.
        BlockKind::Code { .. } | BlockKind::Callout { .. } => (16., 16.),
        // Room above for the bar that selects columns.
        BlockKind::Table(_) => (29.5, 22.),
        _ => (theme::BLOCK_GAP, theme::BLOCK_GAP),
    };
    (mt, mb)
}

pub(super) fn visible_with_gaps(list: &[Block], env: Env) -> Vec<(usize, f32)> {
    let mut out = vec![];
    let mut prev_mb: Option<f32> = None;
    let mut hide_below: Option<u8> = None;
    for (i, b) in list.iter().enumerate() {
        if let Some(level) = hide_below {
            match b.kind {
                BlockKind::Heading { level: l, .. } if l <= level => hide_below = None,
                _ => continue,
            }
        }
        if let BlockKind::Heading { level, .. } = b.kind
            && b.folded
        {
            hide_below = Some(level);
        }
        let (mt, mb) = margins(b, env);
        out.push((i, prev_mb.map(|p| p.max(mt)).unwrap_or(0.)));
        prev_mb = Some(mb);
    }
    out
}

impl Editor {
    /// Rebuilds the list items from the document and tells the list which of
    /// them changed (only those are re-measured; off-screen ones keep their
    /// heights).
    pub(super) fn sync_items(&mut self, focused: bool) {
        let mut items = vec![Item::Header];
        let mut h = FxHasher::default();
        // Every row re-measures when the text column changes width.
        let seed = (
            self.layout.ml.to_bits(),
            self.layout.mr.to_bits(),
            crate::theme::PAGE_WIDTH.to_bits(),
            self.img.generation,
            crate::theme::generation(),
            crate::mermaid::generation(),
            crate::rich_text::math::generation(),
        );
        seed.hash(&mut h);
        let seed = h.finish();
        let mut keys = vec![h.finish()];
        // The space below the last block changes with Typewriter mode and the page's height.
        let below = u64::from(self.below_h.to_bits());
        // Rows whose look depends on editor state, not the document.
        let mut nonces: Vec<(BlockId, u64)> = vec![];
        nonces.extend(
            self.image_nonces(focused).into_iter().chain(self.diagram_nonce(focused)).chain(self.toc_nonces(focused)),
        );
        // Walking a long document costs ~1.5ms (1M chars): skip it when
        // nothing the rows depend on changed, as on every scrolling frame.
        let mut fh = FxHasher::default();
        (self.core.generation, seed, keys[0], below, &nonces).hash(&mut fh);
        let frame_key = fh.finish();
        if self.items_key == Some(frame_key) {
            self.settle_cat_items(None);
            return;
        }
        let forced = self.items_key.is_none();
        self.items_key = Some(frame_key);
        // Only text typed since the rows were last listed (`Core::text_edits_since`): the same
        // rows, and only those holding the blocks typed in hash again.
        let mut spliced = None;
        let typed = self
            .items_base
            .0
            .filter(|(_, s)| *s == seed && !forced)
            .and_then(|(g, _)| self.core.text_edits_since(g))
            .map(<[BlockId]>::to_vec);
        if let Some(ids) = typed {
            items = std::mem::take(&mut self.items);
            let mut base = std::mem::take(&mut self.items_base.1);
            base[0] = keys[0];
            *base.last_mut().unwrap() = below;
            for id in ids.into_iter().filter(|id| *id != TITLE) {
                let Some(ix) = item_containing(&items, &self.core.doc.blocks, id) else { continue };
                let Item::Block { path, gap } = &items[ix] else { continue };
                if let Some(b) = row_block(&self.core.doc.blocks, path) {
                    base[ix] = row_key(seed, *gap, path.len(), b, &self.heading_orders)
                }
            }
            keys = base;
        } else if let Some(c) = self
            .items_base
            .0
            .filter(|(_, s)| *s == seed && !forced)
            .and_then(|(g, _)| self.core.changes_since(g))
            .filter(|c| !c.headings)
            && let Some(at) = splice_rows(
                &self.core,
                &mut self.items,
                &mut self.items_base.1,
                &mut self.items_tops,
                &c,
                &self.heading_orders,
                seed,
                keys[0],
                below,
            )
        {
            spliced = Some(at);
            // a block split, pasted, deleted or moved, the headings as they were: the rows around it
            items = std::mem::take(&mut self.items);
            keys = std::mem::take(&mut self.items_base.1);
        } else {
            // the headings' numbers stay while no heading changed, came or went
            let headings =
                forced || self.items_base.0.and_then(|(g, _)| self.core.changes_since(g)).is_none_or(|c| c.headings);
            if headings {
                self.heading_orders = core::heading_orders(&self.core.doc.blocks)
            }
            rows(&self.core.doc.blocks, &self.heading_orders, &mut vec![], 0., seed, &mut items, &mut keys);
            items.push(Item::Below);
            keys.push(below);
            self.items_tops = self.core.doc.blocks.iter().map(|b| b.id).collect();
        }
        self.items_base = (Some((self.core.generation, seed)), keys.clone());
        for (id, nonce) in nonces {
            if let Some(ix) = item_containing(&items, &self.core.doc.blocks, id) {
                keys[ix] ^= nonce;
            }
        }

        let old = &self.item_keys;
        let pre = old.iter().zip(&keys).take_while(|(a, b)| a == b).count();
        if pre < old.len() || old.len() != keys.len() {
            let room = old.len().min(keys.len()) - pre;
            let suf = old.iter().rev().zip(keys.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
            let range = pre..old.len() - suf;
            let count = keys.len() - suf - pre;
            // Keep the page still while the item under the top edge changes
            // (the list would otherwise snap to its first line).
            let top = self.list.logical_scroll_top();
            self.list.splice(range.clone(), count);
            if range.contains(&top.item_ix) {
                self.list.scroll_to(match count {
                    0 => ListOffset { item_ix: pre, offset_in_item: px(0.) },
                    _ => ListOffset { item_ix: top.item_ix.min(pre + count - 1), offset_in_item: top.offset_in_item },
                });
            }
        }
        // the reading place: the document reopens where it was left. Applied here, after
        // the rows are known, because the item count is what `scroll_to` clamps
        // against.
        if let Some((ix, y)) = self.restore_top.take()
            && ix < keys.len()
        {
            self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(y) });
        }
        self.items = items;
        self.item_keys = keys;
        self.settle_cat_items(spliced);
    }

    /// The list item showing `id` (the deepest row on its path).
    pub(super) fn item_of(&self, id: BlockId) -> Option<usize> {
        if id == TITLE {
            return Some(0);
        }
        item_containing(&self.items, &self.core.doc.blocks, id)
    }

    /// The space below the last block: 200px, or with Typewriter mode half the page,
    /// so the last line can come up to the middle too. Read before the list
    /// draws (its state is borrowed while it does) and kept in `below_h`.
    pub(super) fn below_height(&self) -> f32 {
        let half = f32::from(self.list.viewport_bounds().size.height) * TYPEWRITER_LINE;
        if crate::prefs::typewriter() && !self.read_only { 200f32.max((half / 8.).ceil() * 8.) } else { 200. }
    }

    /// What a block's height depends on besides itself and its width (`sync_items`).
    pub(super) fn height_seed(&self) -> impl Hash {
        (
            self.img.generation,
            crate::theme::generation(),
            crate::mermaid::generation(),
            crate::rich_text::math::generation(),
        )
    }
}

/// The block an item's path leads to (each step a child of the last).
fn row_block<'a>(blocks: &'a [Block], path: &[usize]) -> Option<&'a Block> {
    let (first, rest) = path.split_first()?;
    rest.iter().try_fold(blocks.get(*first)?, |b, i| b.children.get(*i))
}

/// The row holding block `id`: itself, or the nearest block it is in that has a row of its own.
fn item_containing(items: &[Item], blocks: &[Block], id: BlockId) -> Option<usize> {
    let p = super::core::find_path(blocks, id)?;
    let chain: Vec<usize> =
        p.iter().map_while(|s| if let super::core::Seg::Child(i) = s { Some(*i) } else { None }).collect();
    items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| match it {
            Item::Block { path, .. } if chain.starts_with(path) => Some((path.len(), i)),
            _ => None,
        })
        .max()
        .map(|(_, i)| i)
}

/// What stands for a block this editor only carries along: its content goes back into the file untouched.
pub(super) fn kept_as_is(kind: &BlockKind) -> String {
    match kind {
        BlockKind::Raw { tag, .. } => format!("<{tag}> can't be edited here. It stays in the file as it is."),
        _ => "This block can't be edited here. It stays in the file as it is.".to_string(),
    }
}

#[cfg(test)]
mod splice_tests {
    use super::{Item, rows, splice_rows};
    use crate::model::BlockId;
    use fdl_core::editor::core::{Core, Pos, Selection};

    fn same(a: &[Item], b: &[Item]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| match (a, b) {
                (Item::Block { path: p, gap: g }, Item::Block { path: q, gap: h }) => p == q && g == h,
                (Item::Header, Item::Header) | (Item::Below, Item::Below) => true,
                _ => false,
            })
    }

    fn listed(c: &Core, orders: &rustc_hash::FxHashMap<BlockId, String>) -> (Vec<Item>, Vec<u64>) {
        let (mut items, mut keys) = (vec![Item::Header], vec![1]);
        rows(&c.doc.blocks, orders, &mut vec![], 0., 7, &mut items, &mut keys);
        items.push(Item::Below);
        keys.push(2);
        (items, keys)
    }

    #[test]
    fn rows_spliced_after_an_edit_are_the_rows_listed_again() {
        let body = include_str!("../../tests/fixtures/all-blocks.md");
        let page = format!("{body}\n\n## Folded\n\nhidden\n\n- one\n  - two\n\n## Again\n\n{body}");
        let mut spliced = 0;
        for seed in 0..40u64 {
            let mut c = Core::new(fdl_core::markdown::parse_file(&page, "", None));
            let mut rng = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |n: usize| {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                (rng % n.max(1) as u64) as usize
            };
            let orders = fdl_core::editor::core::heading_orders(&c.doc.blocks)
                .into_iter()
                .collect::<rustc_hash::FxHashMap<_, _>>();
            let (mut items, mut base) = listed(&c, &orders);
            let mut tops: Vec<BlockId> = c.doc.blocks.iter().map(|b| b.id).collect();
            for step in 0..60 {
                let g = c.generation;
                let us: Vec<BlockId> = c
                    .units()
                    .iter()
                    .filter(|u| u.text && u.id != fdl_core::editor::core::TITLE)
                    .map(|u| u.id)
                    .collect();
                let at = |i: usize, c: &Core| {
                    let t = c.text_of(us[i]).map(|t| t.text.clone()).unwrap_or_default();
                    let mut o = t.len() / 2;
                    while !t.is_char_boundary(o) {
                        o -= 1
                    }
                    Pos::new(us[i], o)
                };
                let (a, b) = (next(us.len()), next(us.len()));
                c.sel = Selection { anchor: at(a, &c), head: at(a, &c) };
                match next(11) {
                    9 => c.toggle_fold(us[a]),
                    10 => {
                        c.sel = Selection { anchor: at(a, &c), head: at(b, &c) };
                        c.delete_selection()
                    }
                    0 => c.enter(),
                    1 => c.paste_markdown("一\n\n- 二\n- 三\n\n四"),
                    2 => {
                        c.sel = Selection { anchor: at(a, &c), head: at(b, &c) };
                        c.backspace()
                    }
                    3 => c.move_block(us[a], us[b], next(2) == 0),
                    4 => c.indent(),
                    5 => c.outdent(),
                    6 => {
                        c.undo();
                    }
                    7 => {
                        c.redo();
                    }
                    _ => c.insert_text("x"),
                }
                c.fix_selection();
                let orders = fdl_core::editor::core::heading_orders(&c.doc.blocks)
                    .into_iter()
                    .collect::<rustc_hash::FxHashMap<_, _>>();
                let want = listed(&c, &orders);
                if let Some(ch) = c.changes_since(g).filter(|ch| ch.shape && !ch.headings)
                    && splice_rows(&c, &mut items, &mut base, &mut tops, &ch, &orders, 7, 1, 2).is_some()
                {
                    spliced += 1;
                    assert!(
                        same(&items, &want.0) && base == want.1,
                        "seed {seed}, step {step}: the rows spliced after {ch:?} aren't the rows"
                    );
                    assert_eq!(
                        tops,
                        c.doc.blocks.iter().map(|b| b.id).collect::<Vec<_>>(),
                        "seed {seed}, step {step}: tops"
                    );
                }
                (items, base) = want;
                tops = c.doc.blocks.iter().map(|b| b.id).collect();
            }
        }
        assert!(spliced > 200, "only {spliced} edits spliced");
    }
}

#[cfg(test)]
mod resize_tests {

    use crate::editor::view::Editor;
    use crate::model::{Block, BlockKind, Document, RichText};
    use gpui::{AppContext, TestAppContext, px, size};

    /// While the window is resized a point at a time, a paragraph in a page narrower than the pane
    /// keeps the page's width in every frame drawn, the first one after each step included: its rows
    /// break where they did, so none of them flickers. (Margins taken from the
    /// pane as last drawn would be a frame late, the column a step too narrow or wide.)
    #[gpui::test]
    fn a_page_keeps_its_width_in_every_frame_while_the_window_is_resized(cx: &mut TestAppContext) {
        let p = Block::new(
            BlockKind::Text,
            RichText::plain(
                "你也可以把值设置为 space-between，把元素排列好之后的剩余空间拿出来，平均分配到元素之间，所以元素之间间隔相等。",
            ),
        );
        let id = p.id;
        let doc = Document { title: RichText::plain("flex"), blocks: vec![p], ..Default::default() };
        let (editor, mut vcx) = crate::design::kit::test_window(cx, move |window, cx| {
            cx.new(|cx| Editor::new(doc, std::env::temp_dir(), window, cx))
        });
        vcx.simulate_resize(size(px(1300.), px(900.)));
        vcx.run_until_parked();
        let drawn = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|_, cx| {
                let e = editor.read(cx);
                (
                    e.cache.borrow().get(&id).map(|l| (f32::from(l.bounds.size.width), f32::from(l.bounds.left()))),
                    e.content_width(),
                )
            })
        };
        let (p, page) = drawn(&mut vcx);
        assert_eq!(p.map(|p| p.0), Some(page), "the paragraph is the page's width");
        assert!(page < 1000., "a page narrower than the pane: {page}");
        for step in (1..=40).map(|i| if i <= 20 { 1300. - i as f32 } else { 1280. + (i - 20) as f32 * 1.5 }) {
            vcx.simulate_resize(size(px(step), px(900.)));
            vcx.update(|window, cx| {
                window.refresh();
                let a = window.draw(cx);
                a.clear(cx);
            });
            assert_eq!(drawn(&mut vcx).0.map(|p| p.0), Some(page), "the first frame at a window {step} wide");
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.refresh();
                let a = window.draw(cx);
                a.clear(cx);
            });
            let left = drawn(&mut vcx).0.map_or(0., |p| p.1);
            assert!((left - (step - page) / 2.).abs() <= 0.5, "centred in a window {step} wide: {left}");
        }
    }
}
