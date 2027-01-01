//! Scrolling to what the page is asked to show, and keeping the caret's line in place.

use crate::editor::core::Pos;
use crate::editor::view::Editor;
use crate::model::{BlockId, BlockKind};
use gpui::*;

/// What to bring into view once the frame is laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reveal {
    /// The caret (or the block-selection head), kept 40px from the edges.
    Caret,
    /// A find hit, centred when it isn't comfortably visible.
    Find(Pos),
    /// A block, put 24px below the top.
    Block(BlockId),
    /// This share of a block's height back at this many px below the page's top.
    Keep(BlockId, f32, f32),
}

/// Typewriter mode holds the caret's line this far down the page (0.5: the middle).
pub(super) const TYPEWRITER_LINE: f32 = 0.5;

/// Paragraph focus: the other paragraphs' opacity, and how long a change of paragraph eases (s).
const FOCUS_DIM: f32 = 0.3;

impl Editor {
    /// Typewriter mode applies: the caret is a caret in an editable page, not a
    /// selection, a word the input method is composing, or a mouse drag.
    pub(super) fn typewriter_on(&self) -> bool {
        crate::prefs::typewriter()
            && !self.read_only
            && self.marked.is_none()
            && !self.dragging
            && self.core.block_sel.is_none()
            && self.core.sel.is_collapsed()
    }

    /// Paragraph focus: the rows that stay clear, first to last (the title is row 0):
    /// the caret's, or every one the selection spans. `None` dims nothing.
    fn lit_rows(&self) -> Option<(usize, usize)> {
        if !crate::prefs::paragraph_focus() || self.read_only {
            return None;
        }
        let (a, b) = match self.core.block_sel {
            Some(s) => (s.anchor, s.head),
            None => (self.core.sel.anchor.block, self.core.sel.head.block),
        };
        let (a, b) = (self.item_of(a)?, self.item_of(b)?);
        Some((a.min(b), a.max(b)))
    }

    /// Paragraph focus's opacity for row `ix`.
    pub(super) fn item_opacity(&self, ix: usize) -> f32 {
        match self.lit {
            Some((first, last)) if !(first..=last).contains(&ix) => FOCUS_DIM,
            _ => 1.,
        }
    }

    /// Follows the selection to the rows Paragraph focus keeps clear (before the list
    /// draws). Turning it on or off eases too: off is every row lit.
    pub(super) fn sync_lit(&mut self) {
        self.lit = self.lit_rows();
    }

    /// The block being scrolled to: drawn even where a long table leaves its row out.
    pub(super) fn reveal_block(&self) -> Option<BlockId> {
        match self.reveal?.0 {
            Reveal::Caret => Some(self.core.block_sel.map_or(self.core.sel.head.block, |b| b.head)),
            Reveal::Find(p) => Some(p.block),
            Reveal::Block(id) | Reveal::Keep(id, ..) => Some(id),
        }
    }

    /// Applies the pending scroll request against this frame's layout. A
    /// target outside the rendered items is first brought on screen by its
    /// item and refined on the next frame.
    pub(super) fn apply_reveal(&mut self, window: &mut Window) {
        let Some((req, tries)) = self.reveal.take() else { return };
        let view = self.list.viewport_bounds();
        let caret_rect = |p: Pos| {
            self.cache.borrow().get(&p.block).map(|l| {
                let at = if self.caret_row_end == Some((p.block, p.offset)) {
                    l.position_at_row_end(p.offset)
                } else {
                    l.position_for(p.offset)
                };
                Bounds::new(at, size(px(2.), l.line_height))
            })
        };
        // A divider has a highlight but no text layout. Treating it as offscreen
        // makes the list jump to it, then jump back on the next arrow key.
        let divider = |id| self.core.block(id).is_some_and(|b| matches!(b.kind, BlockKind::Divider));
        let (block, target) = match req {
            Reveal::Caret => match self.core.block_sel {
                Some(b) => (b.head, self.block_bounds.borrow().get(&b.head).copied()),
                // A selected image has no text layout: keep its box in view.
                None => {
                    let h = self.core.sel.head;
                    (
                        h.block,
                        caret_rect(h)
                            .or_else(|| self.img.boxes.borrow().get(&h.block).copied())
                            .or_else(|| self.block_bounds.borrow().get(&h.block).copied().filter(|_| divider(h.block))),
                    )
                }
            },
            Reveal::Find(p) => (p.block, caret_rect(p)),
            Reveal::Block(id) | Reveal::Keep(id, ..) => (id, self.block_bounds.borrow().get(&id).copied()),
        };
        let Some(t) = target else {
            if tries < 3
                && let Some(ix) = self.item_of(block)
            {
                // Coming from above (a big paste, ⌘↓): place `ix` near the bottom with the rows
                // before it in sight; `scroll_to(ix, 0)` puts it at the very top with only what
                // follows it below, and `scroll_by` can't walk back into unmeasured rows.
                let margin = f32::from(view.size.height) - 40.;
                if ix > self.list.logical_scroll_top().item_ix
                    && matches!(req, Reveal::Caret)
                    && !self.typewriter_on()
                    && margin > 40.
                {
                    self.list.keep_at(ix, 1., px(margin));
                } else {
                    self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.) });
                }
                self.reveal = Some((req, tries + 1));
                // `refresh` is a no-op while drawing.
                window.request_animation_frame();
            }
            return;
        };
        let margin = px(40.);
        // Typewriter mode: a caret (not a selection, nor a word being composed) keeps
        // its line in the middle; a line taller than the page reveals as usual.
        let tw = matches!(req, Reveal::Caret)
            && self.typewriter_on()
            && !divider(block)
            && t.size.height <= view.size.height - margin * 2.;
        let d = match req {
            Reveal::Caret if tw => {
                let d = t.center().y - (view.top() + view.size.height * TYPEWRITER_LINE);
                if d.abs() < px(1.) { px(0.) } else { d }
            }
            Reveal::Caret if t.top() < view.top() + margin => t.top() - (view.top() + margin),
            Reveal::Caret if t.bottom() > view.bottom() - margin => {
                (t.bottom() - (view.bottom() - margin)).min(t.top() - view.top() - margin)
            }
            Reveal::Caret => px(0.),
            Reveal::Keep(_, share, y) => t.top() + t.size.height * share - (view.top() + px(y)),
            // The find box covers the top right of the page.
            // Typewriter mode brings a find hit to the middle too, where the caret will write.
            Reveal::Find(_) if crate::prefs::typewriter() && !self.read_only => {
                t.center().y - (view.top() + view.size.height * TYPEWRITER_LINE)
            }
            Reveal::Find(_) if t.top() >= view.top() + px(250.) && t.bottom() <= view.bottom() - margin => px(0.),
            Reveal::Find(_) => t.top() - (view.top() + view.size.height / 2.),
            Reveal::Block(_) => t.top() - view.top() - px(24.),
        };
        // The caret's line is (or is on its way to) the middle: a resize keeps it there.
        if matches!(req, Reveal::Caret) {
            self.tw_centred = tw;
        }
        if d != px(0.) {
            self.list.scroll_by(d);
            window.request_animation_frame();
        }
        // Unwrapped code scrolls sideways to keep the caret (or find hit) in view.
        if !matches!(req, Reveal::Block(_))
            && let Some((scroll, _)) = self.code_hscroll.borrow().get(&block)
        {
            let (b, off, max) = (scroll.bounds(), scroll.offset(), scroll.max_offset().x);
            let pad = px(16.);
            let dx = if t.left() < b.left() + pad {
                b.left() + pad - t.left()
            } else if t.right() > b.right() - pad {
                b.right() - pad - t.right()
            } else {
                px(0.)
            };
            let x = (off.x + dx).clamp(-max, px(0.));
            if dx != px(0.) && x != off.x {
                scroll.set_offset(point(x, off.y));
                window.request_animation_frame();
            }
        }
    }
}
