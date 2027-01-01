//! Outline: the heading outline at the top left of the page (or the top right:
//! the outline preference), and the page margins that make room for it.
pub(super) mod drag;
mod draw;
pub(super) mod entries;
mod labels;

use crate::editor::core::TITLE;
use crate::editor::outline::entries::{CatEntry, entries, headings, relabel};
use crate::editor::outline::labels::rich_widths;
use crate::editor::rows::Item;
use crate::editor::view::Editor;
use crate::model::BlockId;
use gpui::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// PAGE_MAIN_PADDING: the page's minimum side margin.
pub(crate) const PAGE_INSET: f32 = 66.;

/// Kept between an outline in the margin and the text: foldable headings' handles (-62) fit in it,
/// and `start = w + GAP - PAGE_INSET = w` centres the text column in the room beside the outline.
const GAP: f32 = PAGE_INSET;

/// CATALOGUE_MAX_UNFOLD_WIDTH: the widest outline; longer headings end in an ellipsis.
const UNFOLD: f32 = 236.5;

/// The narrowest outline (the Show outline button and a short heading).
const CAT_MIN: f32 = 88.;

/// The measured width is rounded up to this step, so typing in a heading seldom changes the layout.
const CAT_STEP: f32 = 20.;

/// EDITOR_MIN_EXTRUDING_WIDTH: the narrowest full-width text column beside a pinned catalogue.
const EDITOR_MIN: f32 = 520.;

/// RESPONSE_MAX.
const RESPONSE_MAX: f32 = 265.;

/// Catalogue padding-top; the pin row (PIN_HEIGHT 40) sits below it.
const CAT_TOP: f32 = 54.;

const PIN_H: f32 = 40.;

/// Item height: a 22px line plus 8px padding-bottom.
const ROW_H: f32 = 30.;

/// Indent per level.
const INDENT: f32 = 14.;

/// A heading this close below the viewport top already counts as current.
const ACTIVE_LINE: f32 = 90.;

/// The floating outline's inset from the pane's left edge.
const FLOAT_X: f32 = 8.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum CatMode {
    /// No headings: no catalogue at all.
    #[default]
    None,
    /// The list is shown in the left margin, this wide.
    Pinned(f32),
    /// Only the Show outline button.
    Unpinned,
    /// The margin can't hold the opened list: it floats over the text as an opaque panel (Feishu's narrow outline).
    Forced,
}

/// Side margins of the text column and the catalogue state for one pane width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PageLayout {
    pub(crate) ml: f32,
    pub(crate) mr: f32,
    /// Width of the text column.
    pub(crate) content: f32,
    pub(crate) cat: CatMode,
}

/// How far a wide page-level table may reach past the text column on each side (`Editor::bleed`).
pub(crate) fn bleed(l: &PageLayout) -> (f32, f32) {
    let outline = match l.cat {
        CatMode::Pinned(u) => u.min(RESPONSE_MAX),
        _ => 0.,
    };
    ((l.ml - PAGE_INSET - outline).max(0.), (l.mr - PAGE_INSET).max(0.))
}

/// `cat`: the outline's measured width, `None` when there's none to show.
/// An open outline takes its side of the pane and a centred column moves over,
/// centred in what is left (ChatGPT's way), narrowing to no less than
/// `EDITOR_MIN`. Where that leaves too little, the outline floats over the text instead.
pub(crate) fn page_layout(o: f32, max: f32, cat: Option<f32>, pinned: bool) -> PageLayout {
    let centered = |cat| {
        let m = ((o - max) / 2.).max(PAGE_INSET);
        PageLayout { ml: m, mr: m, content: o - 2. * m, cat }
    };
    let Some(w) = cat else { return centered(CatMode::None) };
    if !pinned {
        return centered(CatMode::Unpinned);
    }
    // what is left starts PAGE_INSET short of GAP past the outline: the column's own margin makes up the rest
    let start = w + GAP - PAGE_INSET;
    let room = o - start;
    if room - 2. * PAGE_INSET < max.min(EDITOR_MIN) {
        return centered(CatMode::Forced);
    }
    let content = max.min(room - 2. * PAGE_INSET);
    let ml = start + (room - content) / 2.;
    PageLayout { ml, mr: o - ml - content, content, cat: CatMode::Pinned(w) }
}

/// An outline `w` wide (rows whole), clamped and rounded up to a step.
fn cat_width(w: f32) -> f32 {
    ((w / CAT_STEP).ceil() * CAT_STEP).clamp(CAT_MIN, UNFOLD)
}

thread_local! {
    /// Last pane size any editor was laid out at, so a newly opened document
    /// gets its margins right on the first frame.
    static PANE: Cell<Size<Pixels>> = const { Cell::new(size(px(1012.), px(736.))) };
    /// Rich labels' drawn widths by label and whether it is the page's name, so typing measures
    /// only a formula row that changed.
    static RICH_W: RefCell<HashMap<(SharedString, bool), (f32, f32)>> = RefCell::default();
    /// Where a cut rich label ends, by label, weight and room (`rich_cut`).
    static RICH_CUT: RefCell<HashMap<(SharedString, bool, u32), usize>> = RefCell::default();
}

impl Editor {
    /// Pane size for this frame's layout (last frame's list viewport).
    pub(crate) fn pane_size(&self) -> Size<Pixels> {
        let v = self.list.viewport_bounds().size;
        if v.width > px(0.) {
            PANE.with(|p| p.set(v));
            v
        } else {
            PANE.with(|p| p.get())
        }
    }

    /// Width of the text column.
    pub(crate) fn content_width(&self) -> f32 {
        self.layout.content
    }

    /// How far a wide page-level table may reach past the text column on
    /// each side: to the page's minimum margin, as in Feishu, but not over
    /// a pinned catalogue (nor nearer to it than that margin), nor under Comment's column.
    pub(crate) fn bleed(&self) -> (f32, f32) {
        bleed(&self.layout)
    }

    /// After a change of the page's shape (`update_catalogue`), the rows the headings are on, as the
    /// rows were listed this frame (`spliced`: `render::splice_rows`): those after the rows listed
    /// again moved along, without a walk over the page (~2.5 ms in a million characters).
    pub(crate) fn settle_cat_items(&mut self, spliced: Option<(usize, usize, usize)>) {
        if !std::mem::take(&mut self.cat_stale) || self.cat_entries.is_empty() {
            return;
        }
        let es = Rc::make_mut(&mut self.cat_entries);
        if let Some((a, b, made)) = spliced {
            // those on the rows listed again found among the new ones (in the same order: the
            // headings' order is the same), the rows after moved along
            let blocks = &self.core.doc.blocks;
            let id_of = |i: usize| match self.items.get(i) {
                Some(Item::Block { path, .. }) => {
                    path[1..].iter().try_fold(blocks.get(path[0])?, |b, k| b.children.get(*k)).map(|b| b.id)
                }
                _ => None,
            };
            let mut j = a;
            let found = es[1..].iter_mut().all(|e| {
                if e.item >= b {
                    e.item = e.item + made - b;
                    return true;
                }
                if e.item < a {
                    return true;
                }
                while j < a + made && id_of(j) != Some(e.id) {
                    j += 1
                }
                if j == a + made {
                    return false;
                }
                e.item = j;
                true
            });
            if found {
                return;
            }
        }
        let hs = headings(&self.core.doc);
        if hs.len() + 1 == es.len() {
            es[1..].iter_mut().zip(hs).for_each(|(e, h)| e.item = h.3)
        } else {
            *es = entries(&self.core.doc, &self.options.label);
            self.cat_width.0 = None
        }
    }

    /// Recomputes the outline and the page margins for this frame.
    pub(crate) fn update_catalogue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cat_generation != Some(self.core.generation) {
            match self.cat_generation.and_then(|g| self.core.changes_since(g)) {
                // Typed in: the same headings, those typed in relabelled (`relabel`). Enter, a paste, blocks
                // deleted, no heading among them: the same, at the rows they are on now.
                Some(c) if !c.shape || !c.headings => {
                    if !self.cat_entries.is_empty() {
                        let core = &self.core;
                        let es = Rc::make_mut(&mut self.cat_entries);
                        // no heading among them when blocks came or went
                        let ids = if !c.shape { &c.ids[..] } else { &[] };
                        // labels typed in: measured again (`measure_catalogue`)
                        if !ids.is_empty() {
                            self.cat_width.0 = None
                        }
                        relabel(es.as_mut_slice(), &core.doc.blocks, ids, |id| core.block(id).map(|b| b.text.clone()));
                        // the rows they are on: once the rows are listed (`settle_cat_items`)
                        if c.shape {
                            self.cat_stale = true
                        }
                    }
                }
                _ => {
                    self.cat_entries = Rc::new(entries(&self.core.doc, &self.options.label));
                    self.cat_width.0 = None
                }
            }
            self.cat_generation = Some(self.core.generation);
        }
        // Formula rows: their drawn width, for the outline's width and the ellipsis.
        if self.cat_entries.iter().any(|e| e.rich.is_some()) {
            let ws = rich_widths(&self.cat_entries, window, cx);
            if self.cat_entries.iter().filter(|e| e.rich.is_some()).zip(&ws).any(|(e, w)| e.w != *w) {
                let entries = Rc::make_mut(&mut self.cat_entries);
                entries.iter_mut().filter(|e| e.rich.is_some()).zip(ws).for_each(|(e, w)| e.w = w);
                self.cat_width.0 = None;
            }
        }
        // measured again when the labels or the font change (every label's width looked up took a
        // frame ~2.5 ms with a million characters' 2,000 headings)
        let key = crate::theme::UI_FONT;
        if self.cat_width.0 != Some(key) {
            self.cat_width = (Some(key), self.measure_catalogue(window));
        }
        let o = f32::from(self.pane_size().width);
        let shown = !self.cat_entries.is_empty();
        let pinned = self.cat_pinned;
        self.layout = page_layout(o, crate::theme::PAGE_WIDTH, shown.then_some(self.cat_width.1), pinned);
    }

    /// The outline's width with every row whole (semibold, as the current row
    /// is drawn), between `CAT_MIN` and `UNFOLD`, rounded up to `CAT_STEP`.
    fn measure_catalogue(&mut self, window: &mut Window) -> f32 {
        let mut style = window.text_style();
        let family = crate::theme::UI_FONT;
        style.font_family = family.into();
        style.font_weight = FontWeight::SEMIBOLD;
        // Labels measured before (the same text, size and font) keep their width; the map is
        // rebuilt from this outline's labels, so it holds no more than they are.
        let mut was = std::mem::take(&mut self.cat_text_w.1);
        if self.cat_text_w.0 != family {
            was.clear()
        }
        let mut now = rustc_hash::FxHashMap::default();
        // Rows longest first, by what they could be at most (no glyph is wider than 3 em, ﷽ included):
        // once the widest row measured fills the outline, or none left could be wider, the rest
        // can't change its width (a 50 MB page's 22,000 headings took ~300 ms to measure).
        let size_of = |e: &CatEntry| if e.id == TITLE { 14. } else { 13. };
        let most = |e: &CatEntry| {
            INDENT * (e.level - 1) as f32
                + if e.rich.is_some() { e.w.1 } else { 3. * size_of(e) * e.text.chars().count() as f32 }
        };
        let mut order: Vec<(f32, &CatEntry)> = self.cat_entries.iter().map(|e| (most(e), e)).collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut widest = 0f32;
        for (most, e) in order {
            if most <= widest || cat_width(widest + 33.) >= UNFOLD {
                break;
            }
            let size = size_of(e);
            let w = if e.rich.is_some() {
                e.w.1
            } else {
                let key = (e.text.clone(), f32::to_bits(size));
                let w = was.get(&key).or_else(|| now.get(&key)).copied().unwrap_or_else(|| {
                    let runs = crate::design::ui_runs(
                        &e.text,
                        &TextStyle { font_size: px(size).into(), ..style.clone() },
                        &[],
                        style.color,
                    );
                    f32::from(window.text_system().shape_line(e.text.clone(), px(size), &runs, None).width)
                });
                now.insert(key, w);
                w
            };
            widest = widest.max(INDENT * (e.level - 1) as f32 + w);
        }
        self.cat_text_w = (family, now);
        // the 4 inset, the 16 fold arrow, the list's 11 trailing, and 2 to spare the ellipsis
        cat_width(widest + 33.)
    }

    /// Scroll-spy: the last heading at most 90px below the viewport top. A
    /// caret move without scrolling selects the heading above the caret.
    /// Runs at paint time, once this frame's block bounds are known; returns
    /// whether the active row changed.
    pub(crate) fn update_active(&mut self) -> bool {
        let before = self.cat_active;
        self.spy();
        self.cat_active != before
    }

    fn spy(&mut self) {
        let top = self.list.logical_scroll_top();
        let scroll = (top.item_ix, f32::from(top.offset_in_item).to_bits());
        let head = self.core.sel.head.block;
        let entries = self.cat_entries.clone();
        if entries.is_empty() {
            self.cat_active = None;
            return;
        }
        let scrolled = self.cat_seen.0 != scroll;
        let moved = self.cat_seen.1 != head;
        self.cat_seen = (scroll, head);
        // A clicked entry stays active through its jump (even when the page
        // can't scroll it up to the top).
        if let Some(id) = self.cat_jump
            && entries.iter().any(|e| e.id == id)
            && !moved
        {
            if self.reveal.is_none() {
                self.cat_jump = None;
            }
            return;
        }
        self.cat_jump = None;
        if moved && !scrolled {
            let at = self.item_of_block(head);
            self.cat_active = entries.iter().rev().find(|e| e.item <= at).map(|e| e.id);
        } else if scrolled || self.cat_active.is_none_or(|id| !entries.iter().any(|e| e.id == id)) {
            let view = self.list.viewport_bounds();
            let bounds = self.block_bounds.borrow();
            self.cat_active = entries
                .iter()
                .rev()
                .find(|e| {
                    e.id == TITLE
                        || e.item < top.item_ix
                        || bounds.get(&e.id).is_some_and(|b| b.top() - view.top() <= px(ACTIVE_LINE))
                })
                .map(|e| e.id);
        }
    }

    fn item_of_block(&self, id: BlockId) -> usize {
        self.item_of(id).unwrap_or(0)
    }

    pub(crate) fn set_cat_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {
        self.cat_pinned = pinned;
        // The pointer is on the button: the block it last hovered loses its handle, which would
        // otherwise sit on the panel that now opens over it.
        self.hover = None;
        cx.notify();
    }

    fn jump_to_heading(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.cat_active = Some(id);
        self.cat_jump = Some(id);
        if id == TITLE {
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        } else {
            self.core.unfold_to(id);
            if self.core.dirty {
                self.core.dirty = false;
                cx.emit(crate::editor::view::EditorEvent::Changed);
            }
            self.reveal = Some((crate::editor::reveal::Reveal::Block(id), 0));
        }
        cx.notify();
    }

    /// A `#heading` link: the outline's jump, with the caret at the heading.
    pub(crate) fn go_to_heading(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.jump_to_heading(id, cx);
        self.core.sel = crate::editor::core::Selection::caret(crate::editor::core::Pos::new(id, 0));
    }
}

#[cfg(test)]
mod tests {
    use super::draw::unpinned_button_bounds;

    use super::{CAT_MIN, CAT_TOP, CatMode, EDITOR_MIN, GAP, PAGE_INSET, UNFOLD, bleed, cat_width, page_layout};

    use gpui::{Bounds, point, px, size};

    #[test]
    fn a_wide_table_reaches_to_the_pages_least_margins() {
        let l = page_layout(1400., 720., None, false);
        assert_eq!(bleed(&l), (l.ml - PAGE_INSET, l.mr - PAGE_INSET));
    }

    /// an open outline takes its side, and the column is centred in what is left.
    #[test]
    fn the_column_is_centred_beside_the_outline() {
        let l = page_layout(1380., 820., Some(140.), true);
        let start = 140. + GAP - PAGE_INSET;
        assert_eq!(
            (l.ml - start, l.mr, l.content, l.cat),
            (l.mr, (1380. - start - 820.) / 2., 820., CatMode::Pinned(140.))
        );
        assert!(l.ml >= 140. + GAP);
        // folded, the column is centred in the whole pane
        let f = page_layout(1380., 820., Some(140.), false);
        assert_eq!((f.ml, f.mr), (280., 280.));
        // too little room beside it: the column narrows, never below EDITOR_MIN, then the outline floats
        let n = page_layout(900., 820., Some(140.), true);
        assert_eq!((n.cat, n.mr), (CatMode::Pinned(140.), PAGE_INSET));
        assert!(n.content < 820. && n.content >= EDITOR_MIN && n.ml >= 140. + GAP);
        for o in [500., 700., 770.] {
            assert_eq!(page_layout(o, 820., Some(140.), true).cat, CatMode::Forced, "{o}");
        }
    }

    #[test]
    fn the_column_never_jumps_while_resizing() {
        // The margins follow the pane smoothly, the outline open or not; only floating the outline
        // (too narrow beside it) lets the column back to the whole pane.
        for w in [CAT_MIN, 180., UNFOLD] {
            for pinned in [false, true] {
                let mut o = 400.;
                let mut last = page_layout(o, 820., Some(w), pinned);
                while o < 2400. {
                    o += 0.5;
                    let l = page_layout(o, 820., Some(w), pinned);
                    if l.cat == last.cat {
                        assert!(
                            (l.ml - last.ml).abs() <= 0.5 && (l.mr - last.mr).abs() <= 0.5,
                            "{w} {o}: {last:?} → {l:?}"
                        );
                    }
                    last = l;
                }
            }
        }
    }

    #[test]
    fn scaled_displays_centre_the_column_with_a_fixed_outline() {
        // Panes of fractional width, as a scaled display has them. The column stays
        // centred (beside the outline) and the outline keeps its own width, whatever share of the window that is.
        for scale in [1.25f32, 1.5, 1.75] {
            for phys in [1366., 1600., 1920., 2560., 3840.] {
                let o = phys / scale - 280.;
                for (max, w) in [(820., 140.), (1020., 236.5)] {
                    let l = page_layout(o, max, Some(w), true);
                    let start = if matches!(l.cat, CatMode::Pinned(_)) { w + GAP - PAGE_INSET } else { 0. };
                    assert!((l.ml - start - l.mr).abs() < 1e-3, "{scale} {phys}: {l:?}");
                    assert!(
                        matches!(l.cat, CatMode::Pinned(x) if x == w) || l.cat == CatMode::Forced,
                        "{scale} {phys}: {l:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn pinned_outline_clears_foldable_heading_handles_and_centres_column() {
        // Foldable heading handles reach 62pt left of the text column (`handle_dx`: -48 - 14).
        for (o, max) in [(1380., 820.), (900., 820.)] {
            let l = page_layout(o, max, Some(160.), true);
            assert_eq!(l.cat, CatMode::Pinned(160.));
            assert!(l.ml - 62. >= 160., "o={o} max={max}: handle at {} overlaps outline [0, 160]", l.ml - 62.);
            assert!((l.ml - 160. - l.mr).abs() < 1e-3, "o={o} max={max}: column not centred in [160, {o}]: {l:?}");
        }
    }

    #[test]
    fn widths_round_up_within_bounds() {
        assert_eq!(cat_width(30.), CAT_MIN);
        assert_eq!(cat_width(90.), 100.);
        assert_eq!(cat_width(141.), 160.);
        assert_eq!(cat_width(400.), UNFOLD);
    }

    /// in a narrow margin (`ml == PAGE_INSET == 66`), a block handle (`-48..0` from `ml`, i.e. `[18, 60]`)
    /// overlaps the unpinned left outline button (`[18, 46]`), leaving the grip on `[46, 60]` clear;
    /// in a wide centred column (`ml == 280`) the two are far apart.
    #[test]
    fn unpinned_outline_button_detects_narrow_margin_handle_overlap() {
        let btn = unpinned_button_bounds(point(px(280.), px(48.)), CAT_TOP);
        assert_eq!(btn, Bounds::new(point(px(298.), px(112.)), size(px(28.), px(24.))));
        let narrow = page_layout(620., 820., Some(140.), false);
        let narrow_handle = Bounds::new(point(px(280. + narrow.ml - 48.), px(110.)), size(px(42.), px(26.)));
        assert!(narrow_handle.intersects(&btn));
        assert!(narrow_handle.right() >= btn.right() + px(12.), "grip side stays reachable");
        let wide = page_layout(1380., 820., Some(140.), false);
        let wide_handle = Bounds::new(point(px(280. + wide.ml - 48.), px(110.)), size(px(42.), px(26.)));
        assert!(!wide_handle.intersects(&btn));
    }
}
