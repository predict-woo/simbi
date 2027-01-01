//! SVG pictures, drawn to pixels.

use crate::pictures::store::BAD_DIMS;
use gpui::*;
use std::sync::Arc;

/// SVG source: it opens with `<svg` or
/// an XML prolog / comment / doctype before one.
pub(crate) fn is_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let t = head.trim_start_matches('\u{feff}').trim_start();
    t.starts_with("<svg")
        || ((t.starts_with("<?xml") || t.starts_with("<!--") || t.starts_with("<!DOCTYPE")) && head.contains("<svg"))
}

/// An SVG drawn into pixels: at its own size, the long edge at most `cap`
/// (0: as is, but never past 4096); with its own size, as `shrunk` returns.
/// Text in it uses the system fonts (loaded once).
pub(crate) fn svg_pixels(bytes: &[u8], cap: u32) -> Option<(image::DynamicImage, u32, u32)> {
    use resvg::{tiny_skia, usvg};
    static FONTS: std::sync::OnceLock<Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    let mut o = usvg::Options {
        fontdb: FONTS
            .get_or_init(|| {
                let mut db = usvg::fontdb::Database::new();
                db.load_system_fonts();
                Arc::new(db)
            })
            .clone(),
        ..Default::default()
    };
    o.resources_dir = None;
    let tree = usvg::Tree::from_data(bytes, &o).ok()?;
    let size = tree.size();
    let (w, h) = (size.width().ceil().max(1.) as u32, size.height().ceil().max(1.) as u32);
    let limit = if cap > 0 { cap } else { 4096 };
    let k = (limit as f32 / w.max(h) as f32).min(1.);
    let mut pm =
        tiny_skia::Pixmap::new(((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(pm.width() as f32 / size.width(), pm.height() as f32 / size.height()),
        &mut pm.as_mut(),
    );
    let px: Vec<u8> = pm
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Some((image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(pm.width(), pm.height(), px)?), w, h))
}

/// An SVG drawn as a PNG: twice its size, at least 512 and at most 4096 pixels on its longer
/// side, so it stays sharp shown at its own size on a Retina screen.
pub(crate) fn svg_to_png(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    let tree = svg_tree(bytes).ok_or(BAD_DIMS)?;
    // Nothing drawn (a lazy page's placeholder): no picture.
    if !tree.root().has_children() {
        return Err(BAD_DIMS);
    }
    let size = tree.size();
    let long = size.width().max(size.height());
    if long < 1. {
        return Err(BAD_DIMS);
    }
    let scale = (2. * long).clamp(512., 4096.) / long;
    let (w, h) = (((size.width() * scale).round() as u32).max(1), ((size.height() * scale).round() as u32).max(1));
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or(BAD_DIMS)?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha; a PNG wants it straight.
    let mut rgba = pixmap.take();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8
            }
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_raw(w, h, rgba)
        .ok_or(BAD_DIMS)?
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|_| BAD_DIMS)?;
    Ok(png.into_inner())
}

pub(crate) fn svg_tree(bytes: &[u8]) -> Option<resvg::usvg::Tree> {
    let opt = resvg::usvg::Options { fontdb: svg_fonts(), ..Default::default() };
    resvg::usvg::Tree::from_data(bytes, &opt).ok()
}

/// The fonts an SVG's text is drawn in: the system's, read once, on the first SVG.
pub(crate) fn svg_fonts() -> std::sync::Arc<resvg::usvg::fontdb::Database> {
    static DB: std::sync::OnceLock<std::sync::Arc<resvg::usvg::fontdb::Database>> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        std::sync::Arc::new(db)
    })
    .clone()
}

/// An SVG's own size, in points.
pub(crate) fn svg_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let opt = resvg::usvg::Options::default();
    let s = resvg::usvg::Tree::from_data(bytes, &opt).ok()?.size();
    (s.width() >= 1. && s.height() >= 1.).then(|| (s.width(), s.height()))
}
