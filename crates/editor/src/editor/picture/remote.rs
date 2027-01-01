//! Pictures a page shows from the web: which ones, and the copies kept of them.

use crate::editor::picture::fetch::{FETCH_FOR, fetch};
use crate::editor::picture::insert::{image_block_from_file_in, image_block_named};
use crate::editor::picture::{PICTURES, Src, local_file};
use crate::editor::view::{Editor, EditorEvent};
use crate::model::{Block, BlockKind};
use crate::pictures::DocImages;
use crate::pictures::store::{is_svg_ext, store_image_in};
use gpui::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Remote {
    Queued,
    Pending,
    Failed,
}

// A retry may be replacing a damaged file. Don't hand the same bytes
// back to the decoder while its replacement is queued or in flight.
pub(super) fn remote_source(
    state: Option<Remote>,
    path: PathBuf,
    cached: impl FnOnce(&Path) -> bool,
    allowed: impl FnOnce() -> bool,
) -> Src {
    match state {
        Some(Remote::Failed) => Src::Failed,
        Some(Remote::Queued | Remote::Pending) => Src::Pending,
        None if cached(&path) => Src::Local(path),
        None if !allowed() => Src::Blocked,
        None => Src::Pending,
    }
}

/// `blocks` with each picture from the web named by its copy downloaded into `remote_dir`, where it is
/// there: its address alone left other apps an HTML picture to fetch, which WPS never showed.
pub(crate) fn with_local_copies(blocks: &[Block], remote_dir: &Path) -> Vec<Block> {
    fn walk(dir: &Path, b: &mut Block) {
        if let BlockKind::Image { src, .. } = &mut b.kind
            && (src.starts_with("http://") || src.starts_with("https://"))
            && let p = dir.join(remote_name(src))
            && p.is_file()
        {
            *src = p.to_string_lossy().into_owned();
        }
        for c in &mut b.children {
            walk(dir, c)
        }
    }
    let mut out = blocks.to_vec();
    for b in &mut out {
        walk(remote_dir, b)
    }
    out
}

impl Editor {
    pub(super) fn retry_image(&mut self, src: &str, cx: &mut Context<Self>) {
        if self.img.retried.get(src).is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.img.retried.insert(src.to_string(), Instant::now());
        let p = if src.starts_with("http://") || src.starts_with("https://") {
            if self.img.remote.borrow().get(src) == Some(&Remote::Pending) {
                return;
            }
            self.img.remote.borrow_mut().insert(src.to_string(), Remote::Queued);
            Some(remote_path(src))
        } else {
            local_file(src)
        };
        if let Some(p) = p {
            self.img.dims.borrow_mut().remove(&p);
            DocImages::remove(&p, cx);
        }
        self.img.generation += 1;
        cx.notify();
    }

    /// Fetches queued remote images into the cache (`curl`, off the main thread).
    pub(crate) fn start_downloads(&mut self, cx: &mut Context<Self>) {
        // A few at a time: a long article pasted at once asked one image host for dozens of
        // pictures together, and those past what it allows failed. The rest start as these land.
        let queued = next_downloads(&self.img.remote.borrow());
        for url in queued {
            self.img.remote.borrow_mut().insert(url.clone(), Remote::Pending);
            let dest = remote_path(&url);
            let u = url.clone();
            let refs = referers(&u);
            let task = cx.background_executor().spawn(async move { fetch(&u, &dest, &refs, FETCH_FOR) });
            cx.spawn(async move |this, cx| {
                let ok = task.await;
                let _ = this.update(cx, |e, cx| {
                    if ok {
                        e.img.remote.borrow_mut().remove(&url);
                        e.adopt_remote(cx);
                    } else {
                        e.img.remote.borrow_mut().insert(url, Remote::Failed);
                    }
                    e.img.generation += 1;
                    e.start_downloads(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// Web images pasted this session, with their copy in the assets
/// folder once made. Links like Feishu's expire within hours, so a pasted
/// one becomes an owned asset as soon as it is downloaded. Process-wide: the
/// document may be closed before the download lands, and is relinked the
/// next time an editor opens it.
static PASTED: std::sync::Mutex<Vec<(String, Option<PathBuf>)>> = std::sync::Mutex::new(Vec::new());

/// The page each pasted web picture was copied from (`clipboard::source_page`), for its Referer.
static PAGES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Remembers `page` as where these pasted pictures came from.
pub(crate) fn note_pasted_page(urls: &[String], page: Option<String>) {
    let Some(page) = page else { return };
    let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
    for u in urls {
        pages.retain(|(x, _)| x != u);
        pages.push((u.clone(), page.clone()));
    }
}

/// The Referers a picture is fetched with, in turn: the page it was copied from, else its own
/// site (`https://host/`: WordPress and WeChat-style hotlink guards take their own site), then none
/// (hosts that take only an empty one).
pub(super) fn referers(url: &str) -> Vec<Option<String>> {
    let page = PAGES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(u, _)| u == url).map(|(_, p)| p.clone());
    let site = url.split_once("://").and_then(|(scheme, rest)| {
        let host = rest.split(['/', '?', '#']).next().filter(|h| !h.is_empty())?;
        Some(format!("{scheme}://{host}/"))
    });
    let mut out: Vec<Option<String>> = vec![];
    for r in [page, site].into_iter().flatten() {
        if !out.contains(&Some(r.clone())) {
            out.push(Some(r))
        }
    }
    out.push(None);
    out
}

impl Editor {
    /// Queues pasted web images for download now (not only once scrolled
    /// to) and adopts any already cached. With web pictures turned off they stay
    /// links; a failed download too.
    pub(crate) fn adopt_pasted(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        if urls.is_empty() || !crate::prefs::remote_pictures() {
            return;
        }
        {
            let mut pasted = PASTED.lock().unwrap_or_else(|e| e.into_inner());
            for url in urls {
                if !remote_path(&url).is_file() {
                    self.img.remote.borrow_mut().entry(url.clone()).or_insert(Remote::Queued);
                }
                if !pasted.iter().any(|(u, _)| *u == url) {
                    pasted.push((url, None));
                }
            }
        }
        self.adopt_remote(cx);
        self.start_downloads(cx);
        cx.notify();
    }

    /// Where this page's new pictures go.
    pub(crate) fn files_dir(&self) -> PathBuf {
        self.folder.join(PICTURES)
    }

    /// Points this document's pasted web images at their downloaded copies,
    /// copying a download into the assets folder the first time (not an undo
    /// step: the undo history is relinked too). Saves like any other edit.
    pub(crate) fn adopt_remote(&mut self, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let mut pasted = PASTED.lock().unwrap_or_else(|e| e.into_inner());
        if pasted.is_empty() {
            return;
        }
        let mut srcs = std::collections::HashSet::new();
        self.core.doc.for_each_block(|b| {
            if let BlockKind::Image { src, .. } = &b.kind
                && src.starts_with("http")
            {
                srcs.insert(src.clone());
            }
        });
        let mut changed = false;
        let dir = self.files_dir();
        pasted.retain_mut(|(url, copy)| {
            if !srcs.contains(url.as_str()) {
                return true;
            }
            if copy.is_none() {
                let Some(cached) = cached_remote(url) else { return true };
                // Not an image we can keep (too big, odd format): it stays a link.
                let Some(p) = adopt_file(&cached, &dir) else { return false };
                *copy = Some(p);
            }
            let to = copy.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            changed |= self.core.relink_image(url, &to);
            true
        });
        drop(pasted);
        // Right after a paste the caller's `changed()` reports it.
        if changed && !self.core.dirty {
            cx.emit(EditorEvent::Changed);
            cx.notify();
        }
    }
}

/// The `http(s)` image sources among pasted blocks, for `adopt_pasted`.
pub(crate) fn pasted_remote(blocks: &[Block]) -> Vec<String> {
    let mut out = vec![];
    remote_srcs(blocks, &mut out);
    out
}

fn remote_srcs(blocks: &[Block], out: &mut Vec<String>) {
    for b in blocks {
        remote_srcs(&b.children, out);
        if let BlockKind::Table(t) = &b.kind {
            for cell in t.rows.iter().flatten() {
                remote_srcs(&cell.blocks, out);
            }
        }
        if let BlockKind::Image { src, .. } = &b.kind
            && (src.starts_with("http://") || src.starts_with("https://"))
            && !out.contains(src)
        {
            out.push(src.clone());
        }
    }
}

/// Bytes that begin as an SVG document does (after any XML declaration, doctype or comment).
pub(super) fn looks_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with("<svg") || (head.starts_with('<') && head.contains("<svg"))
}

/// A downloaded remote image (no extension in the cache) as a new asset.
fn adopt_file(cached: &Path, dir: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(cached).ok()?;
    if looks_svg(&bytes) {
        return store_image_in(dir, &bytes, "svg", None).ok();
    }
    let ext = match image::guess_format(&bytes).ok()? {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        image::ImageFormat::Bmp => "bmp",
        _ => return None,
    };
    store_image_in(dir, &bytes, ext, None).ok()
}

/// Some image hosts refuse requests that don't look like a browser — Zhihu's
/// zhimg.com answers `curl/8.x` with 403 before it even looks at the path — so
/// the fetch goes out with a browser's User-Agent.
/// Remote pictures fetched at once; the others wait their turn.
pub(super) const MAX_DOWNLOADS: usize = 4;

pub(super) fn next_downloads(remote: &HashMap<String, Remote>) -> Vec<String> {
    let busy = remote.values().filter(|s| **s == Remote::Pending).count();
    remote
        .iter()
        .filter(|(_, s)| **s == Remote::Queued)
        .map(|(u, _)| u.clone())
        .take(MAX_DOWNLOADS.saturating_sub(busy))
        .collect()
}

/// Where web pictures are downloaded to.
pub(crate) fn remote_dir() -> PathBuf {
    crate::cache().join("pictures")
}

pub(super) fn remote_path(url: &str) -> PathBuf {
    remote_dir().join(remote_name(url))
}

/// File name of a remote image's download in `remote_dir`.
pub(crate) fn remote_name(url: &str) -> String {
    let mut h = rustc_hash::FxHasher::default();
    url.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The downloaded copy of a remote image, if it has been fetched.
pub(crate) fn cached_remote(url: &str) -> Option<PathBuf> {
    Some(remote_path(url)).filter(|p| p.is_file())
}

/// Pasted HTML images: `data:` URIs and local files become owned assets in `assets`
/// (`Editor::files_dir`, an import's library's); unreadable ones are dropped. Remote images stay remote.
pub(crate) fn localize_images_in(assets: &Path, blocks: &mut Vec<Block>) {
    use base64::Engine;
    blocks.retain_mut(|b| {
        localize_images_in(assets, &mut b.children);
        if let BlockKind::Table(t) = &mut b.kind {
            for cell in t.rows.iter_mut().flatten() {
                localize_images_in(assets, &mut cell.blocks);
                if cell.blocks.is_empty() && !cell.is_covered() {
                    cell.blocks.push(Block::text(""));
                }
            }
        }
        let BlockKind::Image { src, .. } = &b.kind else { return true };
        let local = if let Some(data) = src.strip_prefix("data:image/") {
            let Some((head, payload)) = data.split_once(',') else { return false };
            let ext = head.split(';').next().unwrap_or_default().replace("jpeg", "jpg");
            let bytes = if head.contains(";base64") || !is_svg_ext(&ext) {
                let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(payload.trim()) else { return false };
                bytes
            } else {
                // `data:image/svg+xml,%3Csvg…` / `;utf8,<svg…`: the SVG written out.
                fdl_core::paste::percent_decode_str(payload).into_bytes()
            };
            image_block_named(assets, &bytes, &ext, None)
        } else if let Some(file) = local_file(src) {
            // Any absolute path, Windows' `C:\…` too: never left pointing at the folder it came from.
            image_block_from_file_in(assets, &file)
        } else {
            return true;
        };
        // The copy keeps the width and caption the page gave the picture (`<img width>`, `![[a.png|300]]`).
        let (old_width, old_caption) = match &b.kind {
            BlockKind::Image { width, caption, .. } => (*width, caption.clone()),
            _ => (None, None),
        };
        match local {
            Ok(n) => {
                b.kind = n.kind;
                if let BlockKind::Image { width, height, caption, .. } = &mut b.kind {
                    if old_width.is_some() {
                        (*width, *height) = (old_width, None);
                    }
                    if old_caption.is_some() {
                        *caption = old_caption;
                    }
                }
                true
            }
            Err(_) => false,
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{note_pasted_page, referers};

    #[test]
    fn pasted_queue_refills_slots_after_both_failure_and_success() {
        use super::{MAX_DOWNLOADS, Remote, next_downloads};
        let mut jobs = (0..MAX_DOWNLOADS + 3).map(|n| (n.to_string(), Remote::Queued)).collect();
        let first = next_downloads(&jobs);
        assert_eq!(first.len(), MAX_DOWNLOADS);
        for url in &first {
            jobs.insert(url.clone(), Remote::Pending);
        }
        assert!(next_downloads(&jobs).is_empty());
        jobs.remove(&first[0]);
        jobs.insert(first[1].clone(), Remote::Failed);
        let next = next_downloads(&jobs);
        assert_eq!(next.len(), 2);
        assert!(next.iter().all(|u| !first.contains(u)));
    }

    #[test]
    fn remote_retry_ignores_a_broken_cache_until_replaced() {
        use super::{Remote, Src, remote_source};
        let get = |state, cached| remote_source(state, "cache".into(), |_| cached, || false);
        for state in [Remote::Queued, Remote::Pending] {
            assert!(matches!(get(Some(state), true), Src::Pending));
        }
        assert!(matches!(get(Some(Remote::Failed), true), Src::Failed));
        assert!(matches!(get(None, true), Src::Local(_)));
    }

    /// a pasted picture is fetched with the page it came from as the Referer, then its own site,
    /// then none; one the browser named no page for, its site then none.
    #[test]
    fn pasted_pictures_fetch_with_their_page_then_their_site() {
        let u = "https://www.gndown.com/wp-content/uploads/2025/06/df12507bdd3bb35.png".to_string();
        assert_eq!(referers(&u), [Some("https://www.gndown.com/".to_string()), None]);
        note_pasted_page(std::slice::from_ref(&u), Some("https://www.gndown.com/14712.html".into()));
        assert_eq!(
            referers(&u),
            [Some("https://www.gndown.com/14712.html".to_string()), Some("https://www.gndown.com/".to_string()), None]
        );
        assert_eq!(referers("http://a.b:8080?x=1"), [Some("http://a.b:8080/".to_string()), None]);
    }
}
