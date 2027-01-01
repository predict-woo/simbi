//! A picture or a diagram by itself, over the whole window.

use crate::design::{Pointer, TipExt, icon};
use crate::editor::picture::draw::{error_el, loading_el, spinning};
use crate::editor::picture::size::{fit_scale, valid_crop};
use crate::editor::picture::{Src, clampf};
use crate::editor::view::Editor;
use crate::model::{Block, BlockId, BlockKind};
use crate::pictures::decode::{camera_thumb, decode_shown, finish};
use crate::pictures::queue::{boost_decoders, rank_pictures};
use crate::pictures::{picture, picture_eager, picture_ready, tiny};
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) const FULL: [f32; 4] = [0., 0., 1., 1.];

pub(super) const FADE: f32 = 0.2;

/// Media in the page stays crisp: image corners round at 5 (an image
/// shown cropped keeps square corners — GPUI can only round a whole image).
pub(super) const RADIUS: f32 = 5.;

// The caption starts 6px below the image. Leave room for its 20px line and bottom padding.
pub(super) fn caption_scroll(bottom: f32, top: f32, limit: f32) -> f32 {
    (bottom + 30. - limit).max(0.).min((bottom - top).max(0.))
}

/// `cubic-bezier(.34,.69,.1,1)`, roughly.
fn ease_out(k: f32) -> f32 {
    1. - (1. - k).powi(3)
}

actions!(image_viewer, [LbClose, LbPrev, LbNext, LbZoomIn, LbZoomOut, LbToggle, LbFit, LbRotate]);

/// The lightbox keys (viewer ~1195, ~4505).
pub(crate) fn bind_keys(cx: &mut App) {
    let c = Some("Lightbox");
    cx.bind_keys([
        KeyBinding::new("escape", LbClose, c),
        KeyBinding::new("left", LbPrev, c),
        KeyBinding::new("right", LbNext, c),
        KeyBinding::new("up", LbZoomIn, c),
        KeyBinding::new("cmd-=", LbZoomIn, c),
        KeyBinding::new("cmd-+", LbZoomIn, c),
        KeyBinding::new("down", LbZoomOut, c),
        KeyBinding::new("cmd--", LbZoomOut, c),
        KeyBinding::new("cmd-0", LbToggle, c),
        KeyBinding::new("cmd-1", LbToggle, c),
        KeyBinding::new("space", LbFit, c),
        KeyBinding::new("r", LbRotate, c),
    ]);
}

pub(super) struct Lightbox {
    pub(super) ids: Vec<BlockId>,
    pub(super) ix: usize,
    pub(super) scale: f32,
    tx: f32,
    ty: f32,
    pub(super) vp: (f32, f32),
    pub(super) need_fit: bool,
    /// Quarter turns counter-clockwise.
    rot: u8,
    /// The last toggle went to Actual size.
    orig: bool,
    pub(super) opened: Instant,
    pub(super) closing: Option<Instant>,
    chrome: bool,
    pub(super) chrome_t: Instant,
    last_move: Instant,
    press: Option<(Point<Pixels>, f32, f32)>,
    moved: bool,
    /// The decoded, rotated (and cropped) pixels for (rot, image).
    pub(super) rotated: Option<(u8, BlockId, Option<Arc<RenderImage>>)>,
    /// The photos' own small copies (`camera_thumb`), looked for once each, when one is shown
    /// before it has decoded.
    pub(super) thumbs: RefCell<HashMap<PathBuf, Option<Arc<RenderImage>>>>,
    /// A Mermaid block's diagram shown instead of the images (`ids` is that block
    /// alone): no turning, no other pictures, Download saves the SVG.
    pub(super) diagram: Option<crate::mermaid::Diagram>,
    pub(super) diagram_full: Option<(Arc<RenderImage>, Subscription)>,
}

impl Editor {
    pub(super) fn open_lightbox(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let mut ids = vec![];
        self.core.doc.for_each_block(&mut |b: &Block| {
            if matches!(b.kind, BlockKind::Image { .. }) {
                ids.push(b.id);
            }
        });
        let ix = ids.iter().position(|i| *i == id).unwrap_or(0);
        self.open_viewer(ids, ix, None, window, cx);
    }

    /// A Mermaid block's diagram in the viewer, to zoom and pan.
    pub(crate) fn open_diagram(
        &mut self,
        id: BlockId,
        d: crate::mermaid::Diagram,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = d.viewer(window, cx);
        self.open_viewer(vec![id], 0, Some(d), window, cx);
        let Some(task) = task else { return };
        let opened = self.img.lightbox.as_ref().unwrap().opened;
        cx.spawn(async move |this, cx| {
            let Some(image) = task.await else { return };
            let _ = this.update(cx, |e, cx| {
                let Some(lb) = &mut e.img.lightbox else { return };
                if lb.opened != opened || lb.closing.is_some() || lb.diagram.is_none() {
                    return;
                }
                // The tab can close while the viewer is still up.
                let release = cx.on_release(|e, cx| {
                    if let Some((im, _)) = e.img.lightbox.as_mut().and_then(|lb| lb.diagram_full.take()) {
                        cx.defer(move |cx| cx.drop_image(im, None));
                    }
                });
                lb.diagram_full = Some((image, release));
                cx.notify();
            });
        })
        .detach();
    }

    fn open_viewer(
        &mut self,
        ids: Vec<BlockId>,
        ix: usize,
        diagram: Option<crate::mermaid::Diagram>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let vp = window.viewport_size();
        if let Some((old, _)) = self.img.lightbox.as_mut().and_then(|lb| lb.diagram_full.take()) {
            let _ = window.drop_image(old);
        }
        self.img.lightbox = Some(Lightbox {
            ids,
            ix,
            scale: 1.,
            tx: 0.,
            ty: 0.,
            vp: (f32::from(vp.width), f32::from(vp.height)),
            need_fit: true,
            rot: 0,
            orig: false,
            opened: now,
            closing: None,
            chrome: false,
            chrome_t: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
            last_move: now,
            press: None,
            moved: false,
            rotated: None,
            thumbs: RefCell::default(),
            diagram,
            diagram_full: None,
        });
        // (a picture has nothing to type into: the keyboard goes while it shows, back after if it was up)
        window.focus(&self.img.lb_focus, cx);
        cx.notify();
    }

    /// The note's keys were let go on purpose (the viewer closed over a note that had no keyboard
    /// up): the window's own keys take them, not the note, which would bring the keyboard up as it
    /// took them back (the window gives keys let go to what held them before). Once.
    pub(crate) fn quiet_blur(&self) -> bool {
        self.img.quiet.replace(false)
    }

    fn close_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.closing.is_none() {
            lb.closing = Some(Instant::now());
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn lb_pending(&self, id: BlockId) -> bool {
        matches!(self.core.kind_of(id), Some(BlockKind::Image { src, .. }) if matches!(self.img.resolve(src), Src::Pending))
    }

    /// Path, crop and pixel size of the visible part of image `id`.
    pub(super) fn lb_source(&self, id: BlockId) -> Option<(PathBuf, [f32; 4], f32, f32)> {
        let BlockKind::Image { src, crop, .. } = self.core.kind_of(id)? else { return None };
        let p = self.img.local(src)?;
        let c = valid_crop(*crop).unwrap_or(FULL);
        let (w, h) = match self.img.dims(&p) {
            Some((w, h)) => (w * (c[2] - c[0]), h * (c[3] - c[1])),
            None => self.image_geo(id).map(|(g, _)| (g.w, g.h))?,
        };
        Some((p, c, w, h))
    }

    /// Rotated pixel size of the current image.
    fn lb_size(&self) -> Option<(f32, f32)> {
        let lb = self.img.lightbox.as_ref()?;
        if let Some(d) = &lb.diagram {
            return Some(d.size);
        }
        let (_, _, w, h) = self.lb_source(*lb.ids.get(lb.ix)?)?;
        Some(if lb.rot % 2 == 1 { (h, w) } else { (w, h) })
    }

    /// The initial fit (viewer `_` ~3809).
    pub(super) fn lb_fit(&mut self) {
        let Some((w, h)) = self.lb_size() else { return };
        let Some(lb) = &mut self.img.lightbox else { return };
        let (vw, vh) = lb.vp;
        if lb.diagram.is_some() {
            // Drawn at twice its size: sharp up to 200%.
            lb.scale = 2f32.min(0.95 * vw / w).min(0.9 * vh / h);
            (lb.tx, lb.ty) = (0., 0.);
        } else {
            lb.scale = fit_scale(w, h, vw, vh);
            lb.tx = 0.;
            lb.ty = if h / w > 2.4 && h >= vh && w > 400. { (h * lb.scale - vh) / 2. } else { 0. };
        }
        lb.need_fit = false;
    }

    /// Keeps the image edges outside the viewport; an axis that fits is centred.
    fn lb_clamp(&mut self) {
        let Some((w, h)) = self.lb_size() else { return };
        let Some(lb) = &mut self.img.lightbox else { return };
        let fix =
            |t: f32, size: f32, vp: f32| if size <= vp { 0. } else { clampf(t, -(size - vp) / 2., (size - vp) / 2.) };
        lb.tx = fix(lb.tx, w * lb.scale, lb.vp.0);
        lb.ty = fix(lb.ty, h * lb.scale, lb.vp.1);
    }

    fn lb_zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        let s = clampf(lb.scale * factor, 0.1, 5.);
        let k = s / lb.scale;
        lb.scale = s;
        lb.tx *= k;
        lb.ty *= k;
        lb.orig = false;
        self.lb_clamp();
        cx.notify();
    }

    /// `lb_zoom` keeping the picture's point under `at` (window coordinates; the viewer fills the
    /// window) where it is.
    fn lb_zoom_at(&mut self, factor: f32, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(lb) = &self.img.lightbox else { return };
        let (old, (tx, ty)) = (lb.scale, (lb.tx, lb.ty));
        let vp = window.viewport_size();
        let (px_, py_) = (f32::from(at.x) - f32::from(vp.width) / 2., f32::from(at.y) - f32::from(vp.height) / 2.);
        self.lb_zoom(factor, cx);
        let Some(lb) = &mut self.img.lightbox else { return };
        let k = lb.scale / old;
        (lb.tx, lb.ty) = (px_ - (px_ - tx) * k, py_ - (py_ - ty) * k);
        self.lb_clamp();
    }

    fn lb_go(&mut self, d: isize, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        let ix = lb.ix as isize + d;
        if ix < 0 || ix as usize >= lb.ids.len() {
            return;
        }
        lb.ix = ix as usize;
        lb.rot = 0;
        lb.need_fit = true;
        lb.orig = false;
        cx.notify();
    }

    fn lb_toggle(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.orig && (lb.scale - 1.).abs() < 0.01 {
            self.lb_fit();
        } else {
            lb.scale = 1.;
            lb.tx = 0.;
            lb.ty = 0.;
            lb.orig = true;
            self.lb_clamp();
        }
        cx.notify();
    }

    fn lb_rotate(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.diagram.is_some() {
            return;
        }
        lb.rot = (lb.rot + 1) % 4;
        lb.tx = 0.;
        lb.ty = 0.;
        self.lb_clamp();
        cx.notify();
    }

    fn lb_show_chrome(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        lb.last_move = Instant::now();
        if !lb.chrome {
            lb.chrome = true;
            lb.chrome_t = Instant::now();
            cx.notify();
        }
        self.img.chrome_task = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |e, cx| {
                if let Some(lb) = &mut e.img.lightbox
                    && lb.chrome
                    && lb.last_move.elapsed() >= Duration::from_millis(4990)
                {
                    lb.chrome = false;
                    lb.chrome_t = Instant::now();
                    cx.notify();
                }
            });
        }));
    }

    /// Download: saves the shown (cropped) image.
    fn lb_download(&mut self, cx: &mut Context<Self>) {
        let Some(lb) = &self.img.lightbox else { return };
        if let Some(d) = &lb.diagram {
            let bytes = d.image.bytes.clone();
            let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
            let rx = cx.prompt_for_new_path(&dir, Some("diagram.svg"));
            cx.spawn(async move |_, _| {
                if let Ok(Ok(Some(dest))) = rx.await {
                    let _ = std::fs::write(&dest, &bytes);
                }
            })
            .detach();
            return;
        }
        let Some((path, crop, _, _)) = lb.ids.get(lb.ix).and_then(|id| self.lb_source(*id)) else { return };
        let fmt =
            image::ImageReader::open(&path).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.format());
        let ext = fmt.and_then(|f| f.extensions_str().first().copied()).unwrap_or("png");
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("image.{ext}")));
        let bg = cx.background_executor().clone();
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(dest))) = rx.await else { return };
            bg.spawn(async move {
                if crop == FULL {
                    let _ = std::fs::copy(&path, &dest);
                } else if let Some(im) = decode_shown(&path) {
                    let (w, h) = (im.width() as f32, im.height() as f32);
                    let (x, y) = ((crop[0] * w).round() as u32, (crop[1] * h).round() as u32);
                    let (cw, ch) = (
                        ((crop[2] - crop[0]) * w).round().max(1.) as u32,
                        ((crop[3] - crop[1]) * h).round().max(1.) as u32,
                    );
                    let _ = im.crop_imm(x, y, cw, ch).save(&dest);
                }
            })
            .await;
        })
        .detach();
    }

    /// Decodes the rotated pixels of the current image off the main thread.
    pub(super) fn lb_ensure_rotated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lb) = &mut self.img.lightbox else { return };
        let Some(&id) = lb.ids.get(lb.ix) else { return };
        let rot = lb.rot;
        if rot == 0 || lb.rotated.as_ref().is_some_and(|(r, i, _)| *r == rot && *i == id) {
            return;
        }
        if let Some((_, _, Some(old))) = lb.rotated.take() {
            let _ = window.drop_image(old);
        }
        lb.rotated = Some((rot, id, None));
        let Some((path, crop, _, _)) = self.lb_source(id) else { return };
        let task = cx.background_executor().spawn(async move { decode_rotated(&path, crop, rot) });
        cx.spawn_in(window, async move |this, cx| {
            let im = task.await;
            let _ = this.update_in(cx, |e, window, cx| match &mut e.img.lightbox {
                Some(lb) if matches!(lb.rotated, Some((r, i, None)) if r == rot && i == id) => {
                    if let Some(im) = im {
                        lb.rotated = Some((rot, id, Some(im)));
                    } else {
                        // Failed rotation: show the original (or its retry UI), never an endless spinner.
                        lb.rotated = None;
                        if lb.rot == rot && lb.ids.get(lb.ix) == Some(&id) {
                            lb.rot = 0;
                            lb.need_fit = true;
                        }
                    }
                    cx.notify();
                }
                _ => {
                    if let Some(im) = im {
                        let _ = window.drop_image(im);
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn lightbox_el(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lb = self.img.lightbox.as_ref()?;
        let id = *lb.ids.get(lb.ix)?;
        let source = if lb.diagram.is_some() { None } else { self.lb_source(id) };
        let pending = lb.diagram.is_none() && source.is_none();
        if pending && !self.lb_pending(id) {
            return None;
        }
        let (w, h) = if pending { (0., 0.) } else { self.lb_size()? };
        let (vw, vh) = lb.vp;
        let fade = match lb.closing {
            Some(t) => 1. - (t.elapsed().as_secs_f32() / FADE).min(1.),
            None => ease_out((lb.opened.elapsed().as_secs_f32() / FADE).min(1.)),
        };
        let k = ease_out((lb.chrome_t.elapsed().as_secs_f32() / FADE).min(1.));
        let chrome = if lb.chrome { k } else { 1. - k };
        // Idle with the controls faded out: no pointer until the mouse moves.
        if !lb.chrome && k >= 1. {
            cx.hide_cursor_until_mouse_moves();
        }
        let (sw, sh) = (w * lb.scale, h * lb.scale);
        let (left, top) = (vw / 2. + lb.tx - sw / 2., vh / 2. + lb.ty - sh / 2.);
        let backdrop = 0.8;
        let can_drag = sw > vw + 0.5 || sh > vh + 0.5;
        let pic = if pending {
            div().absolute().inset_0().child(loading_el())
        } else if let Some(d) = &lb.diagram {
            // Keep showing the cached preview until the full drawing arrives.
            let picture =
                lb.diagram_full.as_ref().map(|(im, _)| ImageSource::Render(im.clone())).unwrap_or_else(|| d.source());
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(sw))
                .h(px(sh))
                .rounded(px(8.))
                .bg(crate::theme::Theme::code_bg())
                .child(img(picture).size_full().object_fit(ObjectFit::Fill))
        } else if let Some((path, crop, _, _)) = source.as_ref().filter(|_| lb.rot == 0) {
            let (path, crop) = (path, *crop);
            let weak = cx.weak_entity();
            let retry: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
                let _ = weak.update(cx, |e, cx| {
                    if let Some(BlockKind::Image { src, .. }) = e.core.kind_of(id) {
                        let src = src.clone();
                        e.retry_image(&src, cx);
                    }
                });
            });
            let (frw, frh) = (crop[2] - crop[0], crop[3] - crop[1]);
            let (fw, fh) = (sw / frw, sh / frh);
            // Until it has decoded, what there is of it: the photo's own small copy, else the few pixels
            // kept of an earlier decode, on the dark (a white sheet with a white spinner looked like nothing).
            let ready = picture_ready(path, fw.max(fh), cx).is_some();
            let early = if ready {
                None
            } else {
                lb.thumbs
                    .borrow_mut()
                    .entry(path.clone())
                    .or_insert_with(|| {
                        camera_thumb(path).and_then(|im| {
                            let w = im.width();
                            finish(im, w).ok()
                        })
                    })
                    .clone()
                    .or_else(|| tiny(path).map(|t| t.0))
            };
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(sw))
                .h(px(sh))
                .overflow_hidden()
                .bg(if ready { gpui::white() } else { crate::theme::rgbaf(255, 255, 255, 0.06) })
                .children(early.map(|im| {
                    img(im)
                        .absolute()
                        .left(px(-crop[0] * fw))
                        .top(px(-crop[1] * fh))
                        .w(px(fw))
                        .h(px(fh))
                        .object_fit(ObjectFit::Fill)
                }))
                .child(
                    picture(path, fw.max(fh))
                        .absolute()
                        .left(px(-crop[0] * fw))
                        .top(px(-crop[1] * fh))
                        .w(px(fw))
                        .h(px(fh))
                        .object_fit(ObjectFit::Fill)
                        .with_loading(|| {
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(spinning("lb-loading", 40., crate::theme::rgbaf(255, 255, 255, 0.6), 1.4))
                                .into_any_element()
                        })
                        .with_fallback(move || error_el(fw, fh, None, false, Theme::line_border(), Some(retry.clone())))
                        .id(("lb-img", id.0)),
                )
        } else {
            let base = div().absolute().left(px(left)).top(px(top)).w(px(sw)).h(px(sh));
            match &lb.rotated {
                Some((_, _, Some(im))) => {
                    base.bg(gpui::white()).child(img(im.clone()).size_full().object_fit(ObjectFit::Fill))
                }
                _ => base.flex().items_center().justify_center().child(spinning(
                    "lb-loading",
                    40.,
                    crate::theme::rgbaf(255, 255, 255, 0.6),
                    1.4,
                )),
            }
        };
        // Two pictures either side, decoded at the size they will open at while this one shows (out
        // of sight): a swipe to them shows them at once, not a spinner first. This one first, then
        // the next, the one before, and those past them; asked for in the order they are drawn, this
        // one waited for both its neighbours.
        let near: Vec<AnyElement> = if lb.diagram.is_some() {
            vec![]
        } else {
            let mut ranks: HashMap<Arc<Path>, u32> = HashMap::new();
            if let Some((path, ..)) = &source {
                ranks.insert(Arc::from(path.as_path()), 0);
            }
            let near: Vec<_> = [Some(lb.ix + 1), lb.ix.checked_sub(1), Some(lb.ix + 2), lb.ix.checked_sub(2)]
                .into_iter()
                .flatten()
                .filter_map(|i| lb.ids.get(i))
                .filter_map(|&n| {
                    let (path, crop, w, h) = self.lb_source(n)?;
                    let s = fit_scale(w, h, vw, vh);
                    let long = (w * s / (crop[2] - crop[0])).max(h * s / (crop[3] - crop[1]));
                    let rank = ranks.len() as u32;
                    ranks.entry(Arc::from(path.as_path())).or_insert(rank);
                    Some(
                        picture_eager(&path, long)
                            .absolute()
                            .left(px(-64.))
                            .top(px(-64.))
                            .size(px(8.))
                            .id(("lb-near", n.0))
                            .into_any_element(),
                    )
                })
                .collect();
            rank_pictures(ranks);
            boost_decoders();
            near
        };
        let pic =
            div().id("lb-pic").absolute().inset_0().children(near).child(pic.id("lb-pic-box").when(can_drag, |d| {
                d.cursor(if lb.press.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            }));

        let white = gpui::white();
        // Chrome over the dark backdrop: near-black glass, white glyphs, in either look (literal
        // colours: `ca` would turn the glass near-white in the dark under the same white glyphs).
        let close = div()
            .id("lb-close")
            .absolute()
            .top(px(20.))
            .right(px(20.))
            .size(px(40.))
            .rounded_full()
            .bg(crate::theme::rgbaf(0x14, 0x15, 0x17, 0.6))
            .hover(|s| s.bg(crate::theme::rgbaf(0x30, 0x33, 0x35, 0.75)))
            .border_1()
            .border_color(crate::theme::rgbaf(255, 255, 255, 0.1))
            .flex()
            .items_center()
            .justify_center()
            .cursor_control()
            .opacity(chrome)
            .child(icon("x", 20., white))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, _, window, cx| {
                    cx.stop_propagation();
                    e.close_lightbox(window, cx);
                }),
            );
        let tool = |key: &'static str,
                    ic: &'static str,
                    tip: &'static str,
                    enabled: bool,
                    f: fn(&mut Editor, &mut Window, &mut Context<Editor>)| {
            div()
                .id(key)
                .size(px(28.))
                .mx(px(4.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .tip_above(tip, None)
                .child(icon(ic, 18., white))
                .map(|d| {
                    if enabled {
                        d.cursor_control().hover(|s| s.bg(crate::theme::rgbaf(255, 255, 255, 0.16))).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |e, _, window, cx| {
                                cx.stop_propagation();
                                f(e, window, cx);
                            }),
                        )
                    } else {
                        d.opacity(0.4)
                    }
                })
        };
        let sep = || div().w(px(1.)).h(px(18.)).mx(px(8.)).my(px(2.)).bg(crate::theme::rgbaf(255, 255, 255, 0.2));
        let label = |s: String, min: f32| {
            div()
                .min_w(px(min))
                .flex()
                .justify_center()
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(white)
                .child(s)
        };
        let n = lb.ids.len();
        let fitted = lb.orig && (lb.scale - 1.).abs() < 0.01;
        // The controls: a dark glass pill, rounded like the header pills.
        let pill = div()
            .id("lb-pill")
            .h(px(44.))
            .px(px(10.))
            .rounded(px(12.))
            .bg(crate::theme::rgbaf(0x14, 0x15, 0x17, 0.78))
            .border_1()
            .border_color(crate::theme::rgbaf(255, 255, 255, 0.1))
            .shadow(crate::design::shadow::popover())
            .flex()
            .items_center()
            .font_family(crate::theme::UI_FONT)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // A diagram is one picture, not turned.
            .when(lb.diagram.is_none(), |d| {
                d.child(tool("lb-prev", "chevron-left", "Previous image", lb.ix > 0, |e, _, cx| e.lb_go(-1, cx)))
                    .child(label(format!("{}/{}", lb.ix + 1, n), 0.))
                    .child(tool("lb-next", "chevron-right", "Next image", lb.ix + 1 < n, |e, _, cx| e.lb_go(1, cx)))
                    .child(sep())
            })
            .child(tool("lb-out", "zoom-out", "Zoom out", lb.scale > 0.1 + 1e-4, |e, _, cx| e.lb_zoom(1. / 1.15, cx)))
            .child(label(format!("{}%", (lb.scale * 100.).round() as i32), 40.))
            .child(tool("lb-in", "zoom-in", "Zoom in", lb.scale < 5. - 1e-4, |e, _, cx| e.lb_zoom(1.15, cx)))
            .child(if fitted {
                tool("lb-size", "fit-page", "Fit to page", true, |e, _, cx| e.lb_toggle(cx))
            } else {
                tool("lb-size", "one-to-one", "Actual size", true, |e, _, cx| e.lb_toggle(cx))
            })
            .child(sep())
            .when(lb.diagram.is_none(), |d| {
                d.child(tool("lb-rotate", "rotate-ccw-square", "Rotate", true, |e, _, cx| e.lb_rotate(cx)))
            })
            .child(tool("lb-download", "download", "Download", true, |e, _, cx| e.lb_download(cx)));
        let pill =
            div().absolute().bottom(px(20.)).left_0().w(px(vw)).flex().justify_center().opacity(chrome).child(pill);

        let layer = div()
            .id("lightbox")
            .key_context("Lightbox")
            .track_focus(&self.img.lb_focus)
            .occlude()
            .relative()
            .w(px(vw))
            .h(px(vh))
            .bg(crate::theme::rgbaf(0, 0, 0, backdrop))
            .opacity(fade)
            .on_pinch(cx.listener(|e, ev: &PinchEvent, window, cx| {
                cx.stop_propagation();
                if ev.delta != 0. {
                    e.lb_zoom_at(1. + ev.delta, ev.position, window, cx)
                }
            }))
            .on_action(cx.listener(|e, _: &LbClose, window, cx| e.close_lightbox(window, cx)))
            .on_action(cx.listener(|e, _: &LbPrev, _, cx| e.lb_go(-1, cx)))
            .on_action(cx.listener(|e, _: &LbNext, _, cx| e.lb_go(1, cx)))
            .on_action(cx.listener(|e, _: &LbZoomIn, _, cx| e.lb_zoom(1.15, cx)))
            .on_action(cx.listener(|e, _: &LbZoomOut, _, cx| e.lb_zoom(1. / 1.15, cx)))
            .on_action(cx.listener(|e, _: &LbToggle, _, cx| e.lb_toggle(cx)))
            .on_action(cx.listener(|e, _: &LbFit, _, cx| {
                e.lb_fit();
                if let Some(lb) = &mut e.img.lightbox {
                    lb.orig = false;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|e, _: &LbRotate, _, cx| e.lb_rotate(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|e, ev: &MouseDownEvent, _, cx| {
                    // The second click of the double click that opened the viewer leaves it open
                    // (a click closes it on release).
                    if ev.click_count >= 2 {
                        return;
                    }
                    if let Some(lb) = &mut e.img.lightbox {
                        lb.press = Some((ev.position, lb.tx, lb.ty));
                        lb.moved = false;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|e, ev: &MouseMoveEvent, _, cx| {
                e.lb_show_chrome(cx);
                let can_drag = e
                    .lb_size()
                    .zip(e.img.lightbox.as_ref())
                    .is_some_and(|((w, h), lb)| w * lb.scale > lb.vp.0 + 0.5 || h * lb.scale > lb.vp.1 + 0.5);
                let Some(lb) = &mut e.img.lightbox else { return };
                let Some((from, tx, ty)) = lb.press else { return };
                if ev.pressed_button != Some(MouseButton::Left) {
                    lb.press = None;
                    return cx.notify();
                }
                let d = ev.position - from;
                if f32::from(d.x).hypot(f32::from(d.y)) > 5. {
                    lb.moved = true;
                }
                if can_drag {
                    lb.tx = tx + f32::from(d.x);
                    lb.ty = ty + f32::from(d.y);
                    e.lb_clamp();
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|e, _: &MouseUpEvent, window, cx| {
                    let Some(lb) = &mut e.img.lightbox else { return };
                    // A click without a drag, on the image or around it, closes.
                    if lb.press.take().is_some() && !lb.moved {
                        e.close_lightbox(window, cx);
                    }
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|e, ev: &ScrollEvent, window, cx| {
                let (dx, dy, lines) = match ev.delta {
                    ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y), false),
                    ScrollDelta::Lines(l) => (l.x, l.y, true),
                };
                // A mouse wheel (it turns in lines) zooms, about the pointer, as Feishu's and the
                // system's photo viewers do; a trackpad's two fingers still move a zoomed picture.
                if lines && !ev.modifiers.shift && dy != 0. {
                    return e.lb_zoom_at(1.15f32.powf(dy.clamp(-4., 4.)), ev.position, window, cx);
                }
                let (dx, dy) = if lines { (dx * 150., dy * 150.) } else { (dx, dy) };
                if ev.modifiers.control || ev.modifiers.platform {
                    let f = 1. + dy.abs() / if ev.modifiers.control { 100. } else { 400. };
                    e.lb_zoom(if dy > 0. { f } else { 1. / f }, cx);
                } else if let Some(lb) = &mut e.img.lightbox {
                    lb.tx += 3. * dx;
                    lb.ty += 3. * dy;
                    e.lb_clamp();
                    cx.notify();
                }
            }))
            .child(pic)
            .child(close)
            .child(pill);
        let _ = window;
        Some(
            deferred(
                anchored().position_mode(AnchoredPositionMode::Window).position(point(px(0.), px(0.))).child(layer),
            )
            .with_priority(crate::design::layer::VIEWER)
            .into_any_element(),
        )
    }
}

/// Crops and turns the image `rot` quarter turns counter-clockwise (BGRA).
fn decode_rotated(path: &Path, crop: [f32; 4], rot: u8) -> Option<Arc<RenderImage>> {
    let im = decode_shown(path)?;
    let (w, h) = (im.width() as f32, im.height() as f32);
    let im = if crop == FULL {
        im
    } else {
        let (x, y) = ((crop[0] * w).round() as u32, (crop[1] * h).round() as u32);
        im.crop_imm(
            x,
            y,
            (((crop[2] - crop[0]) * w).round() as u32).max(1),
            (((crop[3] - crop[1]) * h).round() as u32).max(1),
        )
    };
    let im = match rot {
        1 => im.rotate270(),
        2 => im.rotate180(),
        3 => im.rotate90(),
        _ => im,
    };
    let mut buf = im.into_rgba8();
    for px in buf.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

#[cfg(test)]
mod tests {
    use super::caption_scroll;

    #[test]
    fn tall_image_scrolls_only_enough_to_reveal_its_caption() {
        assert_eq!(caption_scroll(800., 60., 600.), 230.);
        assert_eq!(caption_scroll(580., 60., 600.), 10.);
        assert_eq!(caption_scroll(250., 60., 600.), 0.);
    }
}
