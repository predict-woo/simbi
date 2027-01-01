//! Cropping a picture.

use crate::editor::block::R;
use crate::editor::core::{EditKind, Pos, Selection};
use crate::editor::picture::size::{crop_display, valid_crop};
use crate::editor::picture::viewer::FULL;
use crate::editor::picture::{MIN, clampf};
use crate::editor::view::{Editor, EditorEvent};
use crate::model::{BlockId, BlockKind};
use gpui::*;

pub(super) struct CropDrag {
    /// The edge dragged on each axis (−1 left/top, 1 right/bottom, 0 none).
    hx: i8,
    hy: i8,
    moving: bool,
    from: Point<Pixels>,
    /// x, y, w, h in displayed px at the start.
    start: [f32; 4],
    /// Displayed size of the whole image.
    size: (f32, f32),
    pub(super) cursor: CursorStyle,
}

pub(super) struct CropEdit {
    pub(super) id: BlockId,
    /// Live box: left, top, right, bottom fractions of the whole image.
    pub(super) rect: [f32; 4],
    pub(super) drag: Option<CropDrag>,
}

impl R<'_> {
    /// `.image-cropper`: the dimmed outside, the dashed box, its brackets and
    /// the 8 grab zones.
    pub(super) fn crop_overlay(&self, c: &CropEdit, fw: f32, fh: f32, cx: &mut Context<Editor>) -> AnyElement {
        let id = c.id;
        let [l, t, r, b] = c.rect;
        let (x, y, w, h) = (l * fw, t * fh, (r - l) * fw, (b - t) * fh);
        let mask = |n: u64, x: f32, y: f32, w: f32, h: f32| {
            div()
                .id(("crop-mask", n))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w.max(0.)))
                .h(px(h.max(0.)))
                .bg(crate::theme::rgbaf(0, 0, 0, 0.3))
                .cursor(CursorStyle::Arrow)
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                })
        };
        // Brackets: 6px bars, dark #2b2f36 inside a 1px white edge, 1px
        // outside the box.
        let k = |d: f32| ((d - 4.) / 2.).min(24.);
        let v = |d: f32| (d - 52.).min(24.);
        let (kw, kh) = (k(w), k(h));
        let mut bars: Vec<(f32, f32, f32, f32)> = vec![
            (-1., -1., kw, 6.),
            (-1., -1., 6., kh),
            (w + 1. - kw, -1., kw, 6.),
            (w + 1. - 6., -1., 6., kh),
            (-1., h + 1. - 6., kw, 6.),
            (-1., h + 1. - kh, 6., kh),
            (w + 1. - kw, h + 1. - 6., kw, 6.),
            (w + 1. - 6., h + 1. - kh, 6., kh),
        ];
        if w > 52. {
            let vw = v(w);
            bars.push(((w - vw) / 2., -1., vw, 6.));
            bars.push(((w - vw) / 2., h + 1. - 6., vw, 6.));
        }
        if h > 52. {
            let vh = v(h);
            bars.push((-1., (h - vh) / 2., 6., vh));
            bars.push((w + 1. - 6., (h - vh) / 2., 6., vh));
        }
        let bar = |(x, y, w, h): (f32, f32, f32, f32), inset: f32, color: Hsla| {
            div()
                .absolute()
                .left(px(x + inset))
                .top(px(y + inset))
                .w(px((w - 2. * inset).max(0.)))
                .h(px((h - 2. * inset).max(0.)))
                .bg(color)
        };
        let grab = |n: u64, hx: i8, hy: i8, moving: bool, cursor: CursorStyle| {
            div().id(("crop-grab", id.0 * 16 + n)).absolute().cursor(cursor).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    if moving && ev.click_count == 2 {
                        return e.save_crop(true, window, cx);
                    }
                    e.start_crop_drag(hx, hy, moving, cursor, ev.position, cx);
                }),
            )
        };
        let corner = |hx: i8, hy: i8| {
            if hx == hy { CursorStyle::ResizeUpLeftDownRight } else { CursorStyle::ResizeUpRightDownLeft }
        };
        let mut area = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_dashed()
                    .border_color(crate::theme::rgbaf(255, 255, 255, 0.8)),
            )
            .child(grab(0, 0, 0, true, CursorStyle::OpenHand).inset_0());
        for bb in &bars {
            area = area.child(bar(*bb, 0., gpui::white()));
        }
        for bb in &bars {
            area = area.child(bar(*bb, 1., crate::theme::c(0x303335)));
        }
        let s = 24.;
        area = area
            .child(grab(1, -1, -1, false, corner(-1, -1)).left_0().top_0().size(px(s)))
            .child(grab(2, 1, -1, false, corner(1, -1)).right_0().top_0().size(px(s)))
            .child(grab(3, -1, 1, false, corner(-1, 1)).left_0().bottom_0().size(px(s)))
            .child(grab(4, 1, 1, false, corner(1, 1)).right_0().bottom_0().size(px(s)))
            .child(grab(5, -1, 0, false, CursorStyle::ResizeLeftRight).left_0().top(px(h / 2. - 12.)).size(px(s)))
            .child(grab(6, 1, 0, false, CursorStyle::ResizeLeftRight).right_0().top(px(h / 2. - 12.)).size(px(s)))
            .child(grab(7, 0, -1, false, CursorStyle::ResizeUpDown).top_0().left(px(w / 2. - 12.)).size(px(s)))
            .child(grab(8, 0, 1, false, CursorStyle::ResizeUpDown).bottom_0().left(px(w / 2. - 12.)).size(px(s)))
            .child(
                grab(9, 0, 0, true, CursorStyle::OpenHand)
                    .left(px(12.))
                    .top(px(12.))
                    .w(px((w - 24.).max(0.)))
                    .h(px((h - 24.).max(0.))),
            );
        div()
            .absolute()
            .inset_0()
            .child(mask(id.0 * 4, 0., 0., fw, y))
            .child(mask(id.0 * 4 + 1, 0., y + h, fw, fh - y - h))
            .child(mask(id.0 * 4 + 2, 0., y, x, h))
            .child(mask(id.0 * 4 + 3, x + w, y, fw - x - w, h))
            .child(area)
            .into_any_element()
    }
}

impl Editor {
    pub(crate) fn cropping(&self) -> bool {
        self.img.crop.is_some()
    }

    pub(super) fn start_crop(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        if self.img.crop.as_ref().is_some_and(|c| c.id != id) {
            self.save_crop(false, window, cx);
        }
        let Some((g, _)) = self.image_geo(id) else { return };
        if g.w < MIN || g.h < MIN {
            return;
        }
        self.img.crop = Some(CropEdit { id, rect: g.crop, drag: None });
        cx.notify();
    }

    /// Writes the live box (4 decimals) as one undo step; the shown size
    /// keeps the zoom the whole image had while cropping.
    pub(crate) fn save_crop(&mut self, reselect: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.img.crop.take() else { return };
        let round = |v: f32| (v * 10000.).round() / 10000.;
        let rect = c.rect.map(|v| clampf(round(v), 0., 1.));
        let new = valid_crop(Some(rect));
        if let Some((g, container)) = self.image_geo(c.id)
            && new.unwrap_or(FULL) != g.crop
        {
            let (fw, fh) = crop_display(&g, container);
            let r = new.unwrap_or(FULL);
            self.core.checkpoint(EditKind::Other);
            if let Some(BlockKind::Image { width, height, crop, .. }) = self.core.block_mut(c.id).map(|b| &mut b.kind) {
                *crop = new;
                *width = Some(fw * (r[2] - r[0]));
                *height = Some(fh * (r[3] - r[1]));
            }
            self.core.dirty = false;
            cx.emit(EditorEvent::Changed);
        }
        if reselect {
            window.focus(&self.focus, cx);
            self.core.clear_block_sel();
            self.core.cell_sel = None;
            self.core.sel = Selection::caret(Pos::new(c.id, 0));
        }
        cx.notify();
    }

    pub(crate) fn cancel_crop(&mut self, cx: &mut Context<Self>) {
        if self.img.crop.take().is_some() {
            cx.notify();
        }
    }

    /// Reset: back to the whole image at the same zoom.
    pub(super) fn reset_crop(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.img.crop = None;
        let Some(BlockKind::Image { crop, .. }) = self.core.kind_of(id) else { return };
        let Some(c) = valid_crop(*crop) else { return cx.notify() };
        self.core.checkpoint(EditKind::Other);
        if let Some(BlockKind::Image { width, height, crop, .. }) = self.core.block_mut(id).map(|b| &mut b.kind) {
            *crop = None;
            *width = width.map(|w| w / (c[2] - c[0]));
            *height = height.map(|h| h / (c[3] - c[1]));
        }
        self.core.dirty = false;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// Saves the crop once its image stops being the selection; drops it
    /// when the image is gone.
    pub(crate) fn sync_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = &self.img.crop else { return };
        let id = c.id;
        if !matches!(self.core.kind_of(id), Some(BlockKind::Image { .. })) {
            self.img.crop = None;
            return;
        }
        if c.drag.is_some() {
            return;
        }
        let caret = !self.core.in_block_mode() && self.core.sel.is_collapsed() && self.core.sel.head.block == id;
        let owner = caret || self.core.block_sel_ids() == [id] || self.img.caption_focus == Some(id);
        if !owner {
            self.save_crop(false, window, cx);
        }
    }

    fn start_crop_drag(
        &mut self,
        hx: i8,
        hy: i8,
        moving: bool,
        cursor: CursorStyle,
        from: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.img.crop.as_ref().map(|c| c.id) else { return };
        let Some((g, container)) = self.image_geo(id) else { return };
        let (fw, fh) = crop_display(&g, container);
        let Some(c) = &mut self.img.crop else { return };
        let [l, t, r, b] = c.rect;
        c.drag = Some(CropDrag {
            hx,
            hy,
            moving,
            from,
            start: [l * fw, t * fh, (r - l) * fw, (b - t) * fh],
            size: (fw, fh),
            cursor: if moving { CursorStyle::ClosedHand } else { cursor },
        });
        cx.notify();
    }

    pub(crate) fn crop_dragging(&self) -> bool {
        self.img.crop.as_ref().is_some_and(|c| c.drag.is_some())
    }

    /// Moves or resizes the box from where the drag started (min 32, inside
    /// the image); Shift keeps its aspect.
    pub(crate) fn crop_drag_to(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        let Some(c) = &mut self.img.crop else { return };
        let Some(d) = &c.drag else { return };
        let (dx, dy) = (f32::from(p.x - d.from.x), f32::from(p.y - d.from.y));
        let (fw, fh) = d.size;
        let [x, y, w, h] = d.start;
        let next = if d.moving {
            Some([clampf(x + dx, 0., fw - w), clampf(y + dy, 0., fh - h), w, h])
        } else {
            let axis = |e: i8, x: f32, w: f32, dx: f32, max: f32| match e {
                -1 => {
                    let nx = clampf(x + dx, 0., x + w - MIN);
                    (nx, x + w - nx)
                }
                1 => (x, clampf(w + dx, MIN, max - x)),
                _ => (x, w),
            };
            let (nx, nw) = axis(d.hx, x, w, dx, fw);
            let (ny, nh) = axis(d.hy, y, h, dy, fh);
            if !shift {
                Some([nx, ny, nw, nh])
            } else {
                let a = w / h;
                let r = match (d.hx, d.hy) {
                    (_, 0) => [nx, y + (h - nw / a) / 2., nw, nw / a],
                    (0, _) => [x + (w - nh * a) / 2., ny, nh * a, nh],
                    (_, hy) if w <= h => {
                        let nh = nw / a;
                        [nx, if hy < 0 { y + h - nh } else { y }, nw, nh]
                    }
                    (hx, _) => {
                        let nw = nh * a;
                        [if hx < 0 { x + w - nw } else { x }, ny, nw, nh]
                    }
                };
                let ok = r[2] >= MIN - 0.01
                    && r[3] >= MIN - 0.01
                    && r[0] >= -0.01
                    && r[1] >= -0.01
                    && r[0] + r[2] <= fw + 0.01
                    && r[1] + r[3] <= fh + 0.01;
                ok.then_some(r)
            }
        };
        let Some([nx, ny, nw, nh]) = next else { return };
        let rect = [nx / fw, ny / fh, (nx + nw) / fw, (ny + nh) / fh].map(|v| clampf(v, 0., 1.));
        if rect != c.rect {
            c.rect = rect;
            cx.notify();
        }
    }

    pub(crate) fn end_crop_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.img.crop
            && c.drag.take().is_some()
        {
            cx.notify();
        }
    }
}
