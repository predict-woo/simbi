//! Pictures decoded for showing at the size they are shown, a few at a time off the main thread in the order they are wanted, and let go when
//! unused (`DocImages`), as gpui's own cache never does.
pub(super) mod decode;
pub(super) mod queue;
pub(super) mod store;
pub(super) mod svg;

use crate::pictures::decode::cap;
use crate::pictures::queue::{DECODED, Job, QUEUE, SEQ, Work, run_next};
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub(crate) type Decoded = Result<Arc<RenderImage>, ImageCacheError>;

/// One decode of `path` (a file may be decoded at several sizes). `ready`:
/// when the pixels arrived; `whole`: shown in a window that doesn't report
/// its frames, so its pixels are kept.
pub(crate) struct Slot {
    path: Option<Arc<Path>>,
    image: Option<Decoded>,
    used: Instant,
    windows: HashMap<WindowId, Instant>,
    generation: Arc<()>,
    waiters: Vec<EntityId>,
    ready: Option<Instant>,
    whole: bool,
    wanted: Arc<AtomicU64>,
}

/// Decoded pictures. gpui's global asset
/// cache keeps every image it has decoded until the app quits; this one lets go
/// of pictures unused for 30 seconds, or sooner when the offscreen cache
/// exceeds 64 MiB, freeing their pixels and atlas textures. Pictures are
/// decoded at the size they are shown (`picture`), not at the file's, and
/// once on screen keep only their atlas texture (`RenderImage::hollow`).
/// The decodes, sweeps left to release freed memory, and whether the sweep runs: every 2 s while
/// anything is decoded, not at all while nothing is.
pub(crate) struct DocImages(Rc<RefCell<HashMap<Resource, Slot>>>, u8, bool);

impl DocImages {
    /// Starts the sweep (from inside an update of the cache: `self.2` is set here).
    fn keep_sweeping(&mut self, cx: &mut App) {
        if std::mem::replace(&mut self.2, true) {
            return;
        }
        let Some(e) = PICTURES.with(|p| p.get().cloned()) else { return };
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let go_on = e.update(cx, |c, cx| {
                    c.sweep(cx);
                    c.2 = !c.0.borrow().is_empty() || c.1 > 0 || DECODED.load(std::sync::atomic::Ordering::Relaxed);
                    c.2
                });
                if !go_on {
                    break;
                }
            }
        })
        .detach();
    }
}

thread_local! {
    static PICTURES: std::cell::OnceCell<Entity<DocImages>> = const { std::cell::OnceCell::new() };
    /// When each window last drew a frame.
    static FRAMES: RefCell<HashMap<WindowId, Instant>> = RefCell::default();
    /// The scale factor of the window being drawn.
    static SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(2.) };
    /// File and size behind each `picture` key.
    static KEYS: RefCell<HashMap<SharedUri, (Arc<Path>, u32)>> = RefCell::default();
}

/// A picture's last decode shrunk to a few pixels a side, its mean colour, when it was last drawn and
/// whether it was since its atlas tile last went (`DocImages::sweep`).
type Tiny = (Arc<RenderImage>, Hsla, Instant, bool);

/// Each file's tiny picture, drawn blurred in its place while it decodes again. Kept past the
/// decodes (a few KiB each), up to `TINY_MAX`.
pub(crate) static TINY: std::sync::Mutex<Option<HashMap<Arc<Path>, Tiny>>> = std::sync::Mutex::new(None);

pub(crate) const TINY_MAX: usize = 4000;

pub(crate) const TINY_SIDE: u32 = 24;

/// A tiny picture not drawn for this long leaves the atlases (its pixels stay here). Tiles a few
/// pixels a side, one per picture a masonry showed, sat beside the big ones in every texture and
/// kept each from being freed when its big picture went: 2 GB of textures after scrolling
/// through 3,000 pictures, against under 300 MB without them.
pub(crate) const TINY_IN_ATLAS: Duration = Duration::from_secs(2);

/// When each window last drew a frame (`ms`), for the decoders.
pub(crate) static FRAME_MS: std::sync::Mutex<Vec<(WindowId, u64)>> = std::sync::Mutex::new(Vec::new());

pub(crate) static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

pub(crate) fn ms() -> u64 {
    START.elapsed().as_millis() as u64
}

pub(crate) const UNUSED: Duration = Duration::from_secs(30);

pub(crate) fn init_pictures(cx: &mut App) {
    let e = cx.new(|_| DocImages(Rc::default(), 0, false));
    PICTURES.with(|p| {
        let _ = p.set(e);
    });
}

/// A document picture, decoded for a long edge of `long` logical pixels in the
/// window being drawn (0: the file's full size, for the viewer). Layout still
/// sees the file's own pixel size.
pub(crate) fn picture(path: &Path, long: f32) -> Img {
    let cap = cap(long * SCALE.with(|s| s.get()));
    let uri = SharedUri::from(format!("docpic:{cap}:{}", path.display()));
    KEYS.with(|k| {
        k.borrow_mut().entry(uri.clone()).or_insert_with(|| (Arc::from(path), cap));
    });
    let im = img(uri);
    match PICTURES.with(|p| p.get().cloned()) {
        Some(e) => im.image_cache(&e).load_visible_only(),
        None => im,
    }
}

/// `picture`, loaded whenever it is laid out, on screen or not: a masonry's cards just past the
/// view decode before they come into it.
pub(crate) fn picture_eager(path: &Path, long: f32) -> Img {
    let cap = cap(long * SCALE.with(|s| s.get()));
    let uri = SharedUri::from(format!("docpic:{cap}:{}", path.display()));
    KEYS.with(|k| {
        k.borrow_mut().entry(uri.clone()).or_insert_with(|| (Arc::from(path), cap));
    });
    let im = img(uri);
    match PICTURES.with(|p| p.get().cloned()) {
        Some(e) => im.image_cache(&e),
        None => im,
    }
}

/// `path`'s last decode a few pixels a side, to draw stretched (soft as a blur) while it
/// decodes, and its mean colour.
pub(crate) fn tiny(path: &Path) -> Option<(Arc<RenderImage>, Hsla)> {
    let mut t = TINY.lock().unwrap();
    let e = t.as_mut()?.get_mut(path)?;
    e.2 = Instant::now();
    e.3 = true;
    Some((e.0.clone(), e.1))
}

/// When the picture `picture(path, long)` draws arrived: None while nothing of it is decoded,
/// long ago when another size of it stands in.
pub(crate) fn picture_ready(path: &Path, long: f32, cx: &App) -> Option<Instant> {
    let cap = cap(long * SCALE.with(|s| s.get()));
    let uri = SharedUri::from(format!("docpic:{cap}:{}", path.display()));
    let e = PICTURES.with(|p| p.get().cloned())?;
    let map = e.read(cx).0.clone();
    let map = map.borrow();
    if let Some(s) = map.get(&Resource::Uri(uri))
        && s.image.is_some()
    {
        return Some(s.ready.unwrap_or(*START));
    }
    map.values().any(|s| s.path.as_deref() == Some(path) && matches!(s.image, Some(Ok(_)))).then_some(*START)
}

impl DocImages {
    /// Protects pictures used by any live window; ages out the rest in LRU
    /// order. A decode at another size of a picture on screen goes at once.
    fn sweep(&mut self, cx: &mut App) {
        let now = Instant::now();
        let live = cx.windows();
        let mut hollowed = 0;
        let gone: Vec<Arc<RenderImage>> = FRAMES.with(|f| {
            let mut f = f.borrow_mut();
            f.retain(|id, _| live.iter().any(|w| w.window_id() == *id));
            let mut map = self.0.borrow_mut();
            let mut cold = Vec::new();
            let mut on_screen = std::collections::HashSet::new();
            let mut bytes = 0usize;
            for (r, s) in map.iter_mut() {
                s.windows.retain(|id, _| f.contains_key(id));
                let shown = s.windows.iter().any(|(id, used)| f.get(id).is_some_and(|t| used >= t));
                if shown {
                    if let (Some(p), Some(Ok(_))) = (&s.path, &s.image) {
                        on_screen.insert(p.clone());
                    }
                    // Drawn by every window since the pixels arrived: they are
                    // in the atlases, which never read them again.
                    if let (Some(Ok(im)), Some(ready)) = (&s.image, s.ready)
                        && !s.whole
                        && !s.windows.is_empty()
                        && s.windows.values().all(|used| *used > ready)
                        && let Some(h) = im.hollow()
                    {
                        hollowed += 1;
                        s.image = Some(Ok(Arc::new(h)));
                    }
                    continue;
                }
                // What it holds in the atlas, by its size: a hollowed picture has no pixels left
                // here, and counted as nothing it never pushed the cache past its cap (a masonry
                // scrolled through 3,000 pictures kept 2 GB of textures).
                let size = match &s.image {
                    Some(Ok(im)) => (0..im.frame_count().max(1))
                        .map(|i| {
                            let z = im.size(i);
                            z.width.0.max(0) as usize * z.height.0.max(0) as usize * 4
                        })
                        .sum(),
                    _ => 0,
                };
                bytes += size;
                cold.push((r.clone(), s.used, size, s.path.clone()));
            }
            cold.sort_by_key(|(_, used, _, _)| *used);
            let mut out = Vec::new();
            for (r, used, size, path) in cold {
                let superseded = path.is_some_and(|p| on_screen.contains(&p));
                if !superseded && now - used < UNUSED && bytes <= 64 * 1024 * 1024 {
                    continue;
                }
                bytes = bytes.saturating_sub(size);
                if let Some(Slot { image: Some(Ok(im)), .. }) = map.remove(&r) {
                    out.push(im);
                }
            }
            out
        });
        if !gone.is_empty() || hollowed > 0 || DECODED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.1 = 3;
        }
        for im in gone {
            cx.drop_image(im, None);
        }
        // The fewest-used tiny pictures past their cap go, a tenth at a time.
        let old: Vec<Arc<RenderImage>> = {
            let mut t = TINY.lock().unwrap();
            let mut old = match t.as_mut().filter(|t| t.len() > TINY_MAX) {
                Some(t) => {
                    let mut by: Vec<(Arc<Path>, Instant)> = t.iter().map(|(p, e)| (p.clone(), e.2)).collect();
                    by.sort_by_key(|(_, u)| *u);
                    by.into_iter().take(TINY_MAX / 10).filter_map(|(p, _)| t.remove(&p).map(|e| e.0)).collect()
                }
                None => vec![],
            };
            // And those no longer drawn leave the atlases, kept here for the next time.
            for e in t.iter_mut().flat_map(|t| t.values_mut()).filter(|e| e.3 && now - e.2 > TINY_IN_ATLAS) {
                e.3 = false;
                old.push(e.0.clone());
            }
            old
        };
        for im in old {
            cx.drop_image(im, None);
        }
        // Command buffers can release their last references after this sweep.
        if self.1 > 0 {
            self.1 -= 1;
            release_freed();
        }
    }

    /// Forgets every decode of one file, so the next frame decodes it again.
    pub(crate) fn remove(path: &Path, cx: &mut App) {
        let Some(e) = PICTURES.with(|p| p.get().cloned()) else { return };
        let map = e.read(cx).0.clone();
        let mut map = map.borrow_mut();
        let keys: Vec<Resource> =
            map.iter().filter(|(_, s)| s.path.as_deref() == Some(path)).map(|(r, _)| r.clone()).collect();
        for r in keys {
            if let Some(Slot { image: Some(Ok(im)), .. }) = map.remove(&r) {
                cx.defer(move |cx| cx.drop_image(im, None));
            }
        }
    }

    /// While a picture decodes at a new size, another size of it stands in.
    fn stand_in(
        map: &mut HashMap<Resource, Slot>,
        path: &Option<Arc<Path>>,
        window: Option<(WindowId, Instant)>,
    ) -> Option<Decoded> {
        let path = path.as_ref()?;
        let s = map
            .values_mut()
            .filter(|s| s.path.as_ref() == Some(path) && matches!(s.image, Some(Ok(_))))
            .max_by_key(|s| s.image.as_ref().and_then(|i| i.as_ref().ok()).map_or(0, |i| i.size(0).width.0))?;
        if let Some((id, t)) = window {
            s.used = t;
            s.windows.insert(id, t);
        }
        s.image.clone()
    }
}

/// macOS keeps freed large blocks dirty for reuse, still counted in the
/// footprint; hands them back to the system.
pub(crate) fn release_freed() {
    // SAFETY: part of the C library since Mac OS X 10.7. No zone stands for all of them, and a goal
    // of 0 for as much as there is.
    unsafe {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

pub(crate) fn key_of(r: &Resource) -> Option<(Arc<Path>, u32)> {
    let Resource::Uri(u) = r else { return None };
    KEYS.with(|k| k.borrow().get(u).cloned())
}

impl ImageCache for DocImages {
    fn peek(&self, r: &Resource) -> Option<Decoded> {
        let mut map = self.0.borrow_mut();
        if let Some(Some(d)) = map.get(r).map(|s| s.image.clone()) {
            return Some(d);
        }
        let path = map.get(r).map_or_else(|| key_of(r).map(|k| k.0), |s| s.path.clone());
        Self::stand_in(&mut map, &path, None)
    }
    fn load(&mut self, r: &Resource, window: &mut Window, cx: &mut App) -> Option<Decoded> {
        let id = window.window_handle().window_id();
        let now = Instant::now();
        let untracked = FRAMES.with(|f| !f.borrow().contains_key(&id));
        if let Some(s) = self.0.borrow_mut().get_mut(r) {
            s.used = now;
            s.windows.insert(id, s.used);
            s.whole |= untracked;
            s.wanted.store(ms(), Ordering::Relaxed);
            if s.image.is_some() {
                return s.image.clone();
            }
            if !s.waiters.contains(&window.current_view()) {
                s.waiters.push(window.current_view());
            }
        } else {
            let key = key_of(r);
            let generation = Arc::new(());
            let wanted = Arc::new(AtomicU64::new(if untracked { u64::MAX } else { ms() }));
            self.keep_sweeping(cx);
            self.0.borrow_mut().insert(
                r.clone(),
                Slot {
                    path: key.as_ref().map(|k| k.0.clone()),
                    image: None,
                    used: now,
                    windows: HashMap::from([(id, now)]),
                    generation: generation.clone(),
                    waiters: vec![window.current_view()],
                    ready: None,
                    whole: untracked,
                    wanted: wanted.clone(),
                },
            );
            let generation = Arc::downgrade(&generation);
            // Animated GIFs keep all their frames at full size (gpui's loader); cached GIFs and WebPs in animation.
            let gif = key.as_ref().is_some_and(|(p, _)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")));
            let work: Work = match key {
                Some((p, c)) if !gif => Ok((p, c)),
                Some((p, _)) => Err(Box::pin(<ImgResourceLoader as Asset>::load(Resource::Path(p), cx))),
                None => Err(Box::pin(<ImgResourceLoader as Asset>::load(r.clone(), cx))),
            };
            let out = Arc::new(async_lock::OnceCell::new());
            QUEUE.lock().unwrap().push(Job {
                seq: SEQ.fetch_add(1, Ordering::Relaxed),
                work,
                slot: generation.clone(),
                wanted,
                window: id,
                out: out.clone(),
            });
            cx.background_executor().spawn(run_next()).detach();
            let (map, r) = (self.0.clone(), r.clone());
            cx.spawn(async move |cx| {
                let d = out.wait().await.clone();
                let mut map = map.borrow_mut();
                // Still wanted (not removed for a retry meanwhile)?
                if let Some(s) = map.get_mut(&r)
                    && generation.ptr_eq(&Arc::downgrade(&s.generation))
                {
                    match d {
                        Some(d) => {
                            s.image = Some(d);
                            s.ready = Some(Instant::now());
                            cx.update(|cx| {
                                for view in s.waiters.drain(..) {
                                    cx.notify(view);
                                }
                            });
                        }
                        // Skipped as off screen: asked for again when drawn. A view
                        // reused from the last frame may still show it (the frame
                        // that looked newer just didn't paint it), so its views
                        // draw again and ask once more if it is there.
                        None => {
                            let waiters = map.remove(&r).map(|s| s.waiters).unwrap_or_default();
                            cx.update(|cx| {
                                for view in waiters {
                                    cx.notify(view);
                                }
                            });
                        }
                    }
                }
                drop(map);
                // Decoding leaves big freed buffers behind (the file, RGB rows).
                release_freed();
            })
            .detach();
        }
        let mut map = self.0.borrow_mut();
        let path = map.get(r).and_then(|s| s.path.clone());
        Self::stand_in(&mut map, &path, Some((id, now)))
    }
}

#[cfg(test)]
mod tests {
    use super::decode::decode_kept;

    use crate::editor::picture::remote::remote_name;

    #[test]
    fn remote_gif_keeps_frames_without_an_extension() {
        let dir = fdl_core::vfs::TestDir::new("quiet-gif");
        let file = dir.join(remote_name("https://example.org/pic?id=1"));
        let mut bytes = vec![];
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for (c, ms) in [(0, 80), (255, 200)] {
                encoder
                    .encode_frame(image::Frame::from_parts(
                        image::RgbaImage::from_pixel(40, 20, image::Rgba([c, 0, 0, 255])),
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(ms, 1),
                    ))
                    .unwrap();
            }
        }
        std::fs::write(&file, bytes).unwrap();
        let im = decode_kept(&file, 10).unwrap();
        assert_eq!((im.frame_count(), im.size(0).width.0), (2, 10));
        assert_eq!(
            [0, 1].map(|i| {
                let (n, d) = im.delay(i).numer_denom_ms();
                n / d
            }),
            [80, 200]
        );
        assert_ne!(im.as_bytes(0), im.as_bytes(1));
    }
}
