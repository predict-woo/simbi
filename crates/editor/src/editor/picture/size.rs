//! How large a picture is drawn, and resizing it by its corners.

use crate::editor::core::{EditKind, Pos, Selection};
use crate::editor::picture::viewer::FULL;
use crate::editor::picture::{FALLBACK, MIN, clampf};
use crate::editor::view::{Editor, EditorEvent};
use crate::model::{Align, BlockId, BlockKind};
use gpui::*;
use std::path::{Path, PathBuf};

pub(super) struct Resize {
    id: BlockId,
    from_x: Pixels,
    start_w: f32,
    /// −1 for the left handles.
    dir: f32,
    /// A centred image grows on both sides.
    mul: f32,
    max: f32,
    aspect: f32,
    changed: bool,
    pub(super) cursor: CursorStyle,
}

/// The nearest folder of `p` that is there: what Show in Finder opens for an
/// image that is missing.
pub(super) fn nearest_dir(p: &Path) -> Option<PathBuf> {
    p.ancestors().skip(1).find(|d| !d.as_os_str().is_empty() && d.is_dir()).map(Path::to_path_buf)
}

/// Laid-out size of an image.
#[derive(Clone, Copy)]
pub(crate) struct Geo {
    /// The visible (cropped) part as shown.
    pub(crate) w: f32,
    pub(crate) h: f32,
    /// The whole image at the same zoom.
    pub(crate) fw: f32,
    pub(crate) fh: f32,
    pub(crate) crop: [f32; 4],
}

/// A crop that is in range, ordered and not the whole image.
pub(super) fn valid_crop(c: Option<[f32; 4]>) -> Option<[f32; 4]> {
    c.filter(|c| c.iter().all(|v| (0. ..=1.).contains(v)) && c[0] < c[2] && c[1] < c[3] && *c != FULL)
}

/// `width`/`height` are the shown size of the visible part; without them the image shows at its
/// pixel size. How wide it shows is `fdl_core::picture`'s rule (a row's column, a share of the
/// column, the width set or its own), capped to the column (min 32 wide).
pub(super) fn geometry(
    width: Option<f32>,
    height: Option<f32>,
    crop: Option<[f32; 4]>,
    share: Option<f32>,
    in_row: bool,
    natural: Option<(f32, f32)>,
    container: f32,
) -> Geo {
    let c = valid_crop(crop).unwrap_or(FULL);
    let (frw, frh) = (c[2] - c[0], c[3] - c[1]);
    let (w, h) = match (width, height, natural) {
        (Some(w), Some(h), _) if w > 0. && h > 0. => (w, h),
        (Some(w), _, Some((nw, nh))) if w > 0. && nw > 0. => (w, w * (nh * frh) / (nw * frw)),
        (_, _, Some((nw, nh))) if nw > 0. && nh > 0. => (nw * frw, nh * frh),
        _ => FALLBACK,
    };
    // A share short of the whole column ends where columns's columns do, not a gap's width past them.
    let share = share.map(|s| {
        if !in_row && s > 0. && s < 1. && container > 0. {
            (column_span(s, container) / container).max(s * 0.5)
        } else {
            s
        }
    });
    let dw = fdl_core::picture::shown_width(Some(w), share, None, container, in_row).unwrap_or(w);
    let dh = h * dw / w;
    Geo { w: dw, h: dh, fw: dw / frw, fh: dh / frh, crop: c }
}

/// The viewer's first zoom of a `w`×`h` picture in a `vw`×`vh` window (viewer `_` ~3809): a tall
/// strip at a column's width from its top, anything else whole, small ones enlarged up to a cap.
pub(super) fn fit_scale(w: f32, h: f32, vw: f32, vh: f32) -> f32 {
    if h / w > 2.4 && h >= vh && w > 400. {
        return (520f32).min(0.95 * vw) / w;
    }
    let cap: f32 = if w < 400. || h < 400. {
        2.55
    } else if w < 800. || h < 800. {
        2.
    } else {
        1.
    };
    cap.min(0.95 * vw / w).min(0.9 * vh / h)
}

/// The whole image while cropping: same zoom, capped to the column.
pub(super) fn crop_display(g: &Geo, container: f32) -> (f32, f32) {
    let s = (container.max(MIN) / g.fw).min(1.);
    (g.fw * s, g.fh * s)
}

impl Editor {
    pub(super) fn start_resize(
        &mut self,
        id: BlockId,
        left: bool,
        cursor: CursorStyle,
        x: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((g, container)) = self.image_geo(id) else { return };
        let center = self.core.block(id).is_some_and(|b| b.align == Align::Center);
        window.focus(&self.focus, cx);
        self.menu = None;
        self.slash = None;
        self.core.clear_block_sel();
        self.core.cell_sel = None;
        self.core.sel = Selection::caret(Pos::new(id, 0));
        self.img.resize = Some(Resize {
            id,
            from_x: x,
            start_w: g.w,
            dir: if left { -1. } else { 1. },
            mul: if center { 2. } else { 1. },
            max: container.max(MIN),
            aspect: g.h / g.w,
            changed: false,
            cursor,
        });
        cx.notify();
    }

    pub(crate) fn resizing_image(&self) -> bool {
        self.img.resize.is_some()
    }

    /// `width = start + round(dx)·dir·(2 if centred)`, 32 … column.
    pub(crate) fn resize_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(r) = &self.img.resize else { return };
        let dx = f32::from(x - r.from_x).round();
        let w = clampf(r.start_w + dx * r.dir * r.mul, MIN, r.max);
        let (id, h) = (r.id, w * r.aspect);
        let same =
            matches!(self.core.kind_of(id), Some(BlockKind::Image { width: Some(cw), .. }) if (*cw - w).abs() < 0.01);
        if same || (!r.changed && (w - r.start_w).abs() < 0.01) {
            return;
        }
        if !r.changed {
            self.core.checkpoint(EditKind::Other);
        }
        if let Some(r) = &mut self.img.resize {
            r.changed = true;
        }
        // Dragged to a width: that width, no longer a share of the page.
        if let Some(BlockKind::Image { width, height, share, .. }) = self.core.block_mut(id).map(|b| &mut b.kind) {
            *width = Some(w);
            *height = Some(h);
            *share = None;
        }
        cx.notify();
    }

    /// the picture `frac` of the room it has (the page, or its column), keeping its shape; one undo step.
    pub(crate) fn set_image_fraction(&mut self, id: BlockId, frac: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some((g, container)) = self.image_geo(id) else { return };
        let w = clampf(column_span(frac, container).round(), MIN, container.max(MIN));
        let kept =
            matches!(self.core.kind_of(id), Some(BlockKind::Image { share: Some(s), .. }) if (s - frac).abs() < 1e-4);
        if kept || g.w <= 0. {
            return;
        }
        let h = w * g.h / g.w;
        self.core.checkpoint(EditKind::Other);
        // Kept as the share (it follows the window), with the size it
        // has here for what reads only pixels.
        if let Some(BlockKind::Image { width, height, share, .. }) = self.core.block_mut(id).map(|b| &mut b.kind) {
            *width = Some(w);
            *height = Some(h);
            *share = Some(frac);
        }
        self.changed_preserving_viewport(window, cx);
    }

    pub(crate) fn end_resize(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.img.resize.take() {
            if r.changed {
                self.core.dirty = false;
                cx.emit(EditorEvent::Changed);
            }
            cx.notify();
        }
    }
}

/// How wide a picture is that takes `share` of a page `page` wide: a share short of the whole page
/// leaves the gap a row of pictures would have.
fn column_span(share: f32, page: f32) -> f32 {
    let gutter = 24.;
    share * (page + gutter) - gutter
}
