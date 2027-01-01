//! Pictures in the page.

mod crop;
mod draw;
mod fetch;
pub(super) mod insert;
pub(crate) mod remote;
mod size;
mod toolbar;
pub(crate) mod viewer;

use crate::design::ToastTone;
use crate::editor::core::DropPlace;
use crate::editor::picture::crop::CropEdit;
use crate::editor::picture::remote::{Remote, remote_path, remote_source};
use crate::editor::picture::size::{Geo, Resize, geometry};
use crate::editor::picture::viewer::{FADE, Lightbox};
use crate::editor::view::Editor;
use crate::model::{BlockId, BlockKind};
use crate::pictures::decode::shown_dims;
use crate::pictures::svg::svg_size;
use gpui::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

/// Smallest image width and crop box side (`ZM`).
pub(crate) const MIN: f32 = 32.;

/// Size of an image whose pixels can't be measured.
const FALLBACK: (f32, f32) = (480., 270.);

/// The extensions Insert picture's picker offers: `FORMATS` and SVG.
pub(crate) const PICKABLE: [&str; 7] = ["jpeg", "jpg", "png", "gif", "webp", "bmp", "svg"];

/// Text that is one SVG document and nothing else (ChatGPT's Copy on an SVG code block).
pub(crate) fn is_svg_text(t: &str) -> bool {
    let t = t.trim();
    let body = t.strip_prefix("<?xml").and_then(|r| r.split_once("?>")).map_or(t, |(_, r)| r.trim_start());
    body.starts_with("<svg") && t.ends_with("</svg>") && svg_size(t.as_bytes()).is_some()
}

/// `f32::clamp` without the panic when `lo > hi`.
fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi)
}

/// Where an image's pixels come from this frame.
enum Src {
    Local(PathBuf),
    /// A local path that doesn't exist (`The file is missing`).
    Missing,
    /// A remote image still downloading.
    Pending,
    /// A remote image that couldn't be fetched.
    Failed,
    /// A remote image not fetched: the preferences turned downloads off.
    Blocked,
}

/// Tries again to get a picture.
type Retry = Rc<dyn Fn(&mut App)>;

/// The folder beside a page that has its pictures.
const PICTURES: &str = "images";

pub(crate) struct ImageUi {
    dims: RefCell<HashMap<PathBuf, Option<(f32, f32)>>>,
    /// Box of every image drawn this frame (window coordinates).
    pub(crate) boxes: Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    /// Width of the column each image was last laid out in.
    containers: RefCell<HashMap<BlockId, f32>>,
    /// The viewer closed without giving the note its keys back (`quiet_blur`).
    quiet: Cell<bool>,
    pub(crate) hover: Option<BlockId>,
    /// The image whose description is being typed.
    pub(crate) caption_focus: Option<BlockId>,
    resize: Option<Resize>,
    crop: Option<CropEdit>,
    lightbox: Option<Lightbox>,
    /// The selected picture pressed: its viewer opens on release unless the press drags it.
    press_open: Option<BlockId>,
    lb_focus: FocusHandle,
    chrome_task: Option<Task<()>>,
    /// The window its toasts go to (`design::toast`).
    window: AnyWindowHandle,
    remote: RefCell<HashMap<String, Remote>>,
    /// Bumped when remote images arrive or are retried (every row re-measures).
    pub(crate) generation: u64,
    retried: HashMap<String, Instant>,
    /// Where dragged-in files would land, and the drop line.
    /// Where dragged files would land, its line, and the side of a picture they'd go beside.
    pub(crate) html_drop: Option<BlockId>,
    pub(crate) file_drop: Option<(BlockId, DropPlace, Bounds<Pixels>)>,
}

impl ImageUi {
    pub(crate) fn new(window: AnyWindowHandle, cx: &mut App) -> Self {
        ImageUi {
            dims: RefCell::default(),
            boxes: Rc::default(),
            containers: RefCell::default(),
            quiet: Cell::new(false),
            hover: None,
            caption_focus: None,
            resize: None,
            crop: None,
            lightbox: None,
            press_open: None,
            lb_focus: cx.focus_handle(),
            chrome_task: None,
            window,
            remote: RefCell::default(),
            generation: 0,
            retried: HashMap::new(),
            html_drop: None,
            file_drop: None,
        }
    }

    fn resolve(&self, src: &str) -> Src {
        if src.starts_with("http://") || src.starts_with("https://") {
            let state = self.remote.borrow().get(src).copied();
            let result = remote_source(
                state,
                remote_path(src),
                |p| self.dims.borrow().contains_key(p) || p.is_file(),
                || crate::prefs::remote_pictures() || self.retried.contains_key(src),
            );
            if state.is_none() && matches!(result, Src::Pending) {
                self.remote.borrow_mut().insert(src.to_string(), Remote::Queued);
            }
            return result;
        }
        match local_file(src) {
            Some(p) if self.dims.borrow().contains_key(&p) || p.exists() => Src::Local(p),
            Some(_) => Src::Missing,
            None => Src::Failed,
        }
    }

    /// Pixel size from the file header (cached).
    pub(crate) fn dims(&self, p: &Path) -> Option<(f32, f32)> {
        if let Some(d) = self.dims.borrow().get(p) {
            return *d;
        }
        let d = shown_dims(p).map(|(w, h)| (w as f32, h as f32));
        self.dims.borrow_mut().insert(p.to_path_buf(), d);
        d
    }

    fn local(&self, src: &str) -> Option<PathBuf> {
        match self.resolve(src) {
            Src::Local(p) => Some(p),
            _ => None,
        }
    }

    /// The file a local image is (or, missing, where it was looked for) and
    /// whether it is there, read from the source each time; not for a
    /// web image, whose copy in the cache isn't the user's file.
    fn on_disk(&self, src: &str) -> Option<(PathBuf, bool)> {
        if src.starts_with("http://") || src.starts_with("https://") {
            return None;
        }
        match self.resolve(src) {
            Src::Local(p) => Some((p, true)),
            Src::Missing => local_file(src).map(|p| (p, false)),
            _ => None,
        }
    }
}

impl Editor {
    /// The image showing as selected (toolbar, handles, accent ring).
    pub(crate) fn active_image(&self, focused: bool) -> Option<BlockId> {
        if let Some(id) = self.img.caption_focus {
            return Some(id);
        }
        let h = self.core.sel.head.block;
        (focused
            && !self.core.in_block_mode()
            && self.core.cell_sel.is_none()
            && self.core.sel.is_collapsed()
            && matches!(self.core.kind_of(h), Some(BlockKind::Image { .. })))
        .then_some(h)
    }

    pub(crate) fn image_active(&self, id: BlockId, focused: bool) -> bool {
        self.active_image(focused) == Some(id)
    }

    /// Geometry and column width of an image as last laid out.
    fn image_geo(&self, id: BlockId) -> Option<(Geo, f32)> {
        let BlockKind::Image { src, width, height, crop, share, .. } = self.core.kind_of(id)? else { return None };
        let container = self.img.containers.borrow().get(&id).copied().unwrap_or(self.content_width());
        let natural = self.img.local(src).and_then(|p| self.img.dims(&p));
        Some((geometry(*width, *height, *crop, *share, self.core.in_picture_row(id), natural, container), container))
    }

    /// Row keys that change with the image UI: the empty description shown
    /// while its image is active, and the uncropped image while cropping.
    pub(crate) fn image_nonces(&self, focused: bool) -> Vec<(BlockId, u64)> {
        let mut out = vec![];
        if let Some(id) = self.active_image(focused)
            && matches!(self.core.kind_of(id), Some(BlockKind::Image { caption: Some(c), .. }) if c.is_empty())
        {
            out.push((id, 0x5bd1_e995_u64.wrapping_mul(id.0 | 1)));
        }
        if let Some(c) = &self.img.crop {
            out.push((c.id, 0x9e37_79b9_u64.wrapping_mul(c.id.0 | 1) ^ 0x00c0_ffee));
        }
        out
    }

    pub(crate) fn image_hover(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let prev = self.img.hover;
        // The handles reach 9px outside the image.
        let hit = self
            .img
            .boxes
            .borrow()
            .iter()
            .find(|(id, b)| b.contains(&p) || (prev == Some(**id) && b.dilate(px(9.)).contains(&p)))
            .map(|(id, _)| *id);
        if hit != prev {
            self.img.hover = hit;
            cx.notify();
        }
    }

    /// Animations, the fit and the end of the closing fade.
    pub(crate) fn tick_image_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            self.img.file_drop = None;
            self.img.html_drop = None;
        }
        // The image stays selected (toolbar, outline) while its description
        // is typed in. gpui's focus listeners don't see fields inside list
        // rows, so this follows the focus here instead.
        let typing = self
            .captions
            .iter()
            .find(|(id, (f, _))| {
                f.read(cx).focus_handle(cx).is_focused(window)
                    && matches!(self.core.kind_of(**id), Some(BlockKind::Image { .. }))
            })
            .map(|(id, _)| *id);
        if let Some(id) = self.img.caption_focus
            && typing != Some(id)
        {
            self.caption_blurred(id, cx);
        }
        self.img.caption_focus = typing;
        let Some(lb) = &mut self.img.lightbox else { return };
        if lb.closing.is_some_and(|t| t.elapsed().as_secs_f32() >= FADE) {
            if let Some((_, _, Some(im))) = lb.rotated.take() {
                let _ = window.drop_image(im);
            }
            for im in lb.thumbs.take().into_values().flatten() {
                let _ = window.drop_image(im);
            }
            if let Some((im, _)) = lb.diagram_full.take() {
                let _ = window.drop_image(im);
            }
            self.img.lightbox = None;
            self.img.chrome_task = None;
            return;
        }
        let vp = window.viewport_size();
        let vp = (f32::from(vp.width), f32::from(vp.height));
        if lb.vp != vp {
            lb.vp = vp;
            lb.need_fit = true;
        }
        let animating = lb.opened.elapsed().as_secs_f32() < FADE
            || lb.closing.is_some()
            || lb.chrome_t.elapsed().as_secs_f32() < FADE;
        let cur = lb.ids.get(lb.ix).copied();
        let diagram = lb.diagram.is_some();
        let gone = |id: BlockId| {
            if diagram {
                !matches!(self.core.kind_of(id), Some(BlockKind::Code { lang, .. }) if lang == crate::mermaid::LANG)
            } else {
                self.lb_source(id).is_none()
            }
        };
        if cur.is_none_or(gone) {
            // A tap can land on a newly visible picture before its download finishes
            //. Keep the viewer and its initial fit until the download notifies us.
            if !diagram && cur.is_some_and(|id| self.lb_pending(id)) {
                if animating {
                    window.request_animation_frame();
                }
                return;
            }
            // The image went away (undo, another edit).
            if let Some(lb) = &mut self.img.lightbox
                && lb.closing.is_none()
            {
                lb.closing = Some(Instant::now());
                window.focus(&self.focus, cx);
            }
            window.request_animation_frame();
            return;
        }
        if self.img.lightbox.as_ref().is_some_and(|l| l.need_fit) {
            self.lb_fit();
        }
        self.lb_ensure_rotated(window, cx);
        if animating {
            window.request_animation_frame();
        }
    }

    /// Says that something failed.
    pub(crate) fn toast(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.toast_kind(ToastTone::Error, msg, cx);
    }

    pub(crate) fn toast_kind(&mut self, kind: ToastTone, msg: &str, cx: &mut Context<Self>) {
        self.toast_with(crate::design::Toast::new(kind, msg.to_string()), cx);
    }

    /// A toast with a description or an action, in front of the window's stack.
    pub(crate) fn toast_with(&mut self, t: crate::design::Toast, cx: &mut Context<Self>) {
        crate::design::toast::show(self.img.window, t, cx);
    }
}

/// The file a picture's source names on this computer, if it is an absolute
/// path: `/…`, Windows' `C:\…`, `C:/…` or `\\server\…`, or a `file://` URL
/// (`file:///C:/…` on Windows). None for a URL, `data:` or a relative path.
pub(crate) fn local_file(src: &str) -> Option<PathBuf> {
    // `file://…?lastModify=…` (Obsidian, Typora): the file without the query.
    if let Some(p) = fdl_core::paths::file_url(src) {
        return p.is_absolute().then_some(p);
    }
    let p = Path::new(src);
    (p.is_absolute() && !src.contains("://")).then(|| p.to_path_buf())
}

#[cfg(test)]
mod tests {

    use super::local_file;

    /// An absolute path is a local file on every platform's own terms (Windows'
    /// `C:\…` and `C:/…` too), so an import copies it in; URLs and relative paths are not.
    #[test]
    fn local_file_takes_every_absolute_path() {
        let here = std::env::temp_dir().join("pic.png");
        assert_eq!(local_file(&here.to_string_lossy()), Some(here.clone()));
        for no in ["https://e.com/a.png", "data:image/png;base64,AAAA", "pics/a.png", "./a.png", "..\\a.png"] {
            assert_eq!(local_file(no), None, "{no}");
        }
        assert_eq!(local_file("file:///tmp/a%20b.png"), Some(std::path::PathBuf::from("/tmp/a b.png")));
        // Obsidian's `?lastModify=…`: off when only the name without it is a file.
        let dir = fdl_core::vfs::TestDir::new("quiet-query");
        std::fs::create_dir_all(&dir).unwrap();
        let pic = dir.join("fig 1.png");
        std::fs::write(&pic, b"png").unwrap();
        let url = format!("file://{}{}", "", pic.to_string_lossy().replace('\\', "/").replace(' ', "%20"));
        assert_eq!(
            local_file(&format!("{url}?lastModify=1795682442")).map(|p| p.to_string_lossy().replace('\\', "/")),
            Some(pic.to_string_lossy().replace('\\', "/"))
        );
        assert_eq!(
            local_file(&format!("{url}#x")).map(|p| p.to_string_lossy().replace('\\', "/")),
            Some(pic.to_string_lossy().replace('\\', "/"))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
