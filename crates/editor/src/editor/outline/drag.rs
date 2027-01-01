//! Moving a section by its heading in the outline.

use crate::editor::core::{SectionPlace, TITLE};
use crate::editor::outline::{INDENT, ROW_H};
use crate::editor::view::Editor;
use crate::model::BlockId;
use crate::theme::Theme;
use gpui::*;

/// A heading held in the outline: moved past a few points it is dragged, and
/// drops before a row (its top or the bottom of the one above), or inside one (its
/// middle) as its last subsection.
#[derive(Clone)]
pub(crate) struct CatDrag {
    pub(super) id: BlockId,
    pub(super) from: Point<Pixels>,
    pub(super) started: bool,
    pub(super) drop: Option<(BlockId, SectionPlace)>,
}

impl Editor {
    /// The drop under the pointer at `at`, against the rows as drawn.
    fn cat_drop_at(&self, id: BlockId, at: Point<Pixels>) -> Option<(BlockId, SectionPlace)> {
        let off = self.cat_scroll.0.borrow().base_handle.offset().y;
        let y = f32::from(at.y - self.cat_list_top.get() - off);
        if y < 0. {
            return None;
        }
        let ix = (y / ROW_H) as usize;
        let f = y / ROW_H - ix as f32;
        let rows = &self.cat_rows;
        let &(row, _) = rows.get(ix)?;
        let (target, place) = if f < 0.3 {
            (row, SectionPlace::Before)
        } else if f > 0.7 {
            match rows.get(ix + 1) {
                Some(&(next, _)) => (next, SectionPlace::Before),
                None => (row, SectionPlace::After),
            }
        } else {
            (row, SectionPlace::Inside)
        };
        let section = self.core.section_ids(id);
        (target != TITLE && !section.contains(&target)).then_some((target, place))
    }

    pub(super) fn cat_drag_move(&mut self, at: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        let Some(d) = &self.cat_drag else { return };
        if !pressed {
            self.cat_drag = None;
            cx.notify();
            return;
        }
        let started = d.started || f32::from(at.x - d.from.x).hypot(f32::from(at.y - d.from.y)) > 4.;
        if !started {
            return;
        }
        let drop = self.cat_drop_at(d.id, at);
        if let Some(d) = &mut self.cat_drag
            && (!d.started || d.drop != drop)
        {
            d.started = true;
            d.drop = drop;
            cx.notify();
        }
    }

    pub(super) fn cat_drag_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.cat_drag.take() else { return };
        if let (true, Some((target, place))) = (d.started, d.drop)
            && self.core.move_section(d.id, target, place)
        {
            self.changed_preserving_viewport(window, cx);
        }
        cx.notify();
    }

    /// Where the dragged heading would go: a 2pt line between rows at the target's indent,
    /// or the row it would go inside tinted.
    pub(super) fn cat_drop_mark(&self, width: f32) -> Option<Div> {
        let (target, place) = self.cat_drag.as_ref().filter(|d| d.started)?.drop?;
        let ix = self.cat_rows.iter().position(|r| r.0 == target)?;
        let level = self.cat_rows[ix].1;
        let off = f32::from(self.cat_scroll.0.borrow().base_handle.offset().y);
        let left = INDENT * (level - 1) as f32 + 16.;
        let row_top = ix as f32 * ROW_H + off;
        Some(match place {
            SectionPlace::Inside => div()
                .absolute()
                .left(px(left - 4.))
                .w(px(width - left - 8.))
                .top(px(row_top - 4.))
                .h(px(30.))
                .rounded(px(4.))
                .bg(Theme::primary().opacity(0.12)),
            _ => {
                let y = if place == SectionPlace::Before { row_top } else { row_top + ROW_H } - 5.;
                div()
                    .absolute()
                    .left(px(left))
                    .w(px(width - left - 8.))
                    .top(px(y))
                    .h(px(2.))
                    .rounded(px(1.))
                    .bg(Theme::primary())
            }
        })
    }
}
