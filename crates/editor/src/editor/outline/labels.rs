//! A heading's words in the outline, cut to its width.

use crate::editor::core::TITLE;
use crate::editor::outline::entries::CatEntry;
use crate::editor::outline::{RICH_CUT, RICH_W, ROW_H};
use crate::model::{Align, BlockId, Marks, RichText};
use crate::theme::Theme;
use gpui::*;

/// A rich label: the row's size and weight, inline formulas sized to the
/// text and kept in the 22px line (as captions), drawn only (`inert`).
pub(super) fn rich_label(
    id: BlockId,
    text: &RichText,
    color: Hsla,
    strong: bool,
) -> crate::rich_text::text::RichTextElement {
    let mut spec = crate::rich_text::runs::TextSpec::body();
    spec.size = if id == TITLE { 14. } else { 13. };
    spec.line_height = ROW_H - 8.;
    spec.wrap = false;
    spec.doc_font = false;
    spec.caption_math = true;
    spec.color = color;
    spec.weight = if strong { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
    crate::rich_text::text::RichTextElement { fit_content: true, ..still_text(id, text, spec, Align::Left) }
}

/// Text as the editor sets it, drawn only: no caret, nothing to hover or press.
pub(crate) fn still_text(
    id: BlockId,
    text: &RichText,
    spec: crate::rich_text::runs::TextSpec,
    align: Align,
) -> crate::rich_text::text::RichTextElement {
    crate::rich_text::text::RichTextElement {
        id,
        text: text.clone(),
        spec,
        align,
        placeholder: None,
        placeholder_color: None,
        placeholder_dx: 0.,
        selection: None,
        caret: None,
        caret_row_end: false,
        marked: None,
        cache: Default::default(),
        secondary: Vec::new(),
        secondary_ends: Vec::new(),
        show_caret: false,
        block_caret: false,
        line_select: false,
        highlight: None,
        found: vec![],
        spelling: vec![],
        eq_counter: 0,
        scroll: None,
        fit_content: false,
        inert: true,
        glide: None,
    }
}

/// Every rich label's drawn width, measured once per label
/// (`RICH_W`), so typing in a heading costs a lookup per formula row.
pub(super) fn rich_widths(entries: &[CatEntry], window: &mut Window, cx: &mut App) -> Vec<(f32, f32)> {
    RICH_W.with_borrow_mut(|known| {
        if known.len() > 512 {
            known.clear();
        }
        entries
            .iter()
            .filter_map(|e| {
                let rich = e.rich.as_ref()?;
                Some(*known.entry((e.text.clone(), e.id == TITLE)).or_insert_with(|| {
                    let mut w = |strong| {
                        let mut el = rich_label(e.id, rich, Theme::text(), strong).into_any_element();
                        f32::from(
                            el.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx)
                                .width,
                        )
                    };
                    (w(false), w(true))
                }))
            })
            .collect()
    })
}

/// A rich label too wide for `avail`: as much of it as fits whole, then "…", so the cut falls between
/// characters (a formula stays whole or goes) rather than through one, as a plain row's ellipsis does.
pub(super) fn rich_cut(
    e: &CatEntry,
    rich: &RichText,
    strong: bool,
    avail: f32,
    window: &mut Window,
    cx: &mut App,
) -> RichText {
    let key = (e.text.clone(), strong, avail.to_bits());
    let end = RICH_CUT.with_borrow(|known| known.get(&key).copied()).unwrap_or_else(|| {
        let with_dots = |end: usize| {
            let mut r = rich.slice(0..end);
            r.push("…", Marks::default());
            r
        };
        let mut w = |end: usize| {
            let mut el = rich_label(e.id, &with_dots(end), Theme::text(), strong).into_any_element();
            f32::from(el.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx).width)
        };
        // the longest prefix that fits with its "…": widths grow with the prefix, so halve the boundaries
        let ends: Vec<usize> = rich.text.char_indices().map(|(i, _)| i).skip(1).collect();
        let (mut lo, mut hi) = (0, ends.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if w(ends[mid - 1]) <= avail { lo = mid } else { hi = mid - 1 }
        }
        let end = if lo == 0 { 0 } else { ends[lo - 1] };
        RICH_CUT.with_borrow_mut(|known| {
            if known.len() > 512 {
                known.clear()
            }
            known.insert(key, end);
        });
        end
    });
    let mut r = rich.slice(0..end);
    r.push("…", Marks::default());
    r
}
