//! Decoding a picture at the size it is shown, and turning it the way it was taken.

use crate::pictures::svg::{is_svg, svg_pixels};
use crate::pictures::{Decoded, TINY, TINY_SIDE};
use gpui::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// Device pixels to decode for a long edge of `px`: rounded up to a step, so
/// resizing an image re-decodes it now and then, not every frame. 0 is the
/// file's own size.
pub(crate) fn cap(px: f32) -> u32 {
    if px.is_nan() || px <= 0. || px >= 8192. {
        return 0;
    }
    let step = if px <= 1024. { 128. } else { 512. };
    ((px / step).ceil() * step) as u32
}

/// Decodes `path` with its long edge at most `cap` pixels (0: as is), keeping a few pixels of
/// it for `tiny`.
pub(crate) fn decode_kept(path: &Path, cap: u32) -> Decoded {
    if let Some(moving) = animation(path, cap) {
        return Ok(moving);
    }
    let (im, w, _) = shrunk(path, cap)?;
    if cap > 0 {
        let mut t = im.thumbnail(TINY_SIDE, TINY_SIDE).into_rgba8();
        let n = (t.width() * t.height()).max(1) as u64;
        let sum = t.pixels().fold([0u64; 3], |s, p| [s[0] + p[0] as u64, s[1] + p[1] as u64, s[2] + p[2] as u64]);
        let mean: Hsla = gpui::Rgba {
            r: (sum[0] / n) as f32 / 255.,
            g: (sum[1] / n) as f32 / 255.,
            b: (sum[2] / n) as f32 / 255.,
            a: 1.,
        }
        .into();
        for px in t.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let small = Arc::new(RenderImage::new(vec![image::Frame::new(t)]));
        TINY.lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(Arc::from(path), (small, mean, Instant::now(), false));
    }
    finish(im, w)
}

/// A GIF or animated WebP with its frames (only its first showed), each with its long edge at most `cap`,
/// as a still one is. None for any other file, told by its first bytes, and for one whose frames don't
/// all read: its first is shown then, as a still.
pub(super) fn animation(path: &Path, cap: u32) -> Option<Arc<RenderImage>> {
    let mut head = [0u8; 21];
    std::io::Read::read_exact(&mut std::fs::File::open(path).ok()?, &mut head).ok()?;
    // Remote cache names are hashes with no extension.
    if head.starts_with(b"GIF89a") || head.starts_with(b"GIF87a") {
        let bytes = std::fs::read(path).ok()?;
        return animation_frames(image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?, cap);
    }
    // The extended header's flags: 0x02 is the animation's.
    if !(head.starts_with(b"RIFF") && &head[8..16] == b"WEBPVP8X" && head[20] & 0x02 != 0) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut d = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(&bytes)).ok()?;
    if !d.has_animation() {
        return None;
    }
    let _ = d.set_background_color(image::Rgba([0, 0, 0, 0]));
    animation_frames(d, cap)
}

fn animation_frames<'a>(
    d: impl image::ImageDecoder + image::AnimationDecoder<'a>,
    cap: u32,
) -> Option<Arc<RenderImage>> {
    let (w, h) = d.dimensions();
    let k = if cap > 0 { (cap as f64 / w.max(h).max(1) as f64).min(1.) } else { 1. };
    let (sw, sh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
    let mut frames = vec![];
    for f in d.into_frames() {
        let f = f.ok()?;
        let delay = f.delay();
        let mut im = f.into_buffer();
        if k < 1. {
            im = image::imageops::thumbnail(&im, sw, sh);
        }
        for px in im.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        frames.push(image::Frame::from_parts(im, 0, 0, delay));
    }
    if frames.is_empty() {
        return None;
    }
    Some(Arc::new(RenderImage::new(frames).with_scale_factor(sw as f32 / w.max(1) as f32)))
}

/// The shrunken image keeps the file's size for layout through its scale factor.
pub(crate) fn finish(im: image::DynamicImage, w: u32) -> Decoded {
    let mut rgba = im.into_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let scale = rgba.width() as f32 / w.max(1) as f32;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]).with_scale_factor(scale)))
}

/// A photo's EXIF orientation: a phone stores a portrait shot landscape and says how to turn
/// it. A JPEG's comes from its APP1 `Exif` segment (the `image` crate here has no JPEG decoder of its
/// own), a TIFF's from its decoder. A PNG's `eXIf` is left alone: PNGs decode row by row
/// (`decode_png`), never turned, and their size must say the same.
pub(crate) fn orientation_of(bytes: &[u8]) -> image::metadata::Orientation {
    use image::{ImageDecoder as _, metadata::Orientation};
    let o = if bytes.starts_with(&[0xFF, 0xD8]) {
        jpeg_exif(bytes).and_then(Orientation::from_exif_chunk)
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_decoder().ok())
            .and_then(|mut d| d.orientation().ok())
    } else {
        None
    };
    o.unwrap_or(Orientation::NoTransforms)
}

/// A JPEG's Exif data (from its TIFF header on), walking the segments before the scan.
pub(crate) fn jpeg_exif(b: &[u8]) -> Option<&[u8]> {
    let mut i = 2;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let (marker, len) = (b[i + 1], u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize);
        if marker == 0xDA || len < 2 {
            return None;
        }
        let seg = b.get(i + 4..i + 2 + len)?;
        if marker == 0xE1
            && let Some(tiff) = seg.strip_prefix(b"Exif\0\0")
        {
            return Some(tiff);
        }
        i += 2 + len;
    }
    None
}

/// The small copy a camera keeps in a JPEG's Exif data (`tiff`, from its TIFF header on): where the
/// second directory's JPEGInterchangeFormat (0x0201) and its length (0x0202) point.
pub(crate) fn exif_thumb(tiff: &[u8]) -> Option<&[u8]> {
    let le = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16_at = |i: usize| {
        tiff.get(i..i + 2).map(|b| {
            let b = [b[0], b[1]];
            (if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }) as usize
        })
    };
    let u32_at = |i: usize| {
        tiff.get(i..i + 4).map(|b| {
            let b = [b[0], b[1], b[2], b[3]];
            (if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }) as usize
        })
    };
    let first = u32_at(4)?;
    let second = u32_at(first.checked_add(2 + u16_at(first)? * 12)?)?;
    if second == 0 {
        return None;
    }
    let tag = |t: usize| {
        (0..u16_at(second)?).map(|i| second + 2 + i * 12).find(|&e| u16_at(e) == Some(t)).and_then(|e| u32_at(e + 8))
    };
    let (at, len) = (tag(0x0201)?, tag(0x0202)?);
    tiff.get(at..at.checked_add(len)?).filter(|b| b.starts_with(&[0xFF, 0xD8]))
}

/// A photo's own small copy, turned as the photo is: read from the file's head in a millisecond or
/// two, to stand in while a twelve-megapixel one decodes. None for a file without one, and for one
/// of another shape (some cameras pad theirs to 4:3).
pub(crate) fn camera_thumb(path: &Path) -> Option<image::DynamicImage> {
    let (pw, ph) = shown_dims(path)?;
    let mut head = vec![];
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(path).ok()?, 128 * 1024), &mut head)
        .ok()?;
    if !head.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let thumb = exif_thumb(jpeg_exif(&head)?)?;
    let (mut im, _, _) = std::panic::catch_unwind(|| decode_jpeg(thumb, 512)).ok().flatten()?;
    im.apply_orientation(orientation_of(&head));
    let (a, b) = (im.width() as f32 / im.height().max(1) as f32, pw as f32 / ph.max(1) as f32);
    ((a / b - 1.).abs() < 0.04).then_some(im)
}

/// An orientation that turns the picture a quarter: its width and height swap.
pub(crate) fn turns(o: image::metadata::Orientation) -> bool {
    use image::metadata::Orientation::*;
    matches!(o, Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH)
}

/// `path`'s size as shown, its EXIF orientation applied (a header and the Exif segment read, not
/// the pixels).
pub(crate) fn shown_dims(path: &Path) -> Option<(u32, u32)> {
    let f = std::fs::File::open(path).ok()?;
    let (w, h) =
        image::ImageReader::new(std::io::BufReader::new(f)).with_guessed_format().ok()?.into_dimensions().ok()?;
    let mut head = vec![];
    if let Ok(f) = std::fs::File::open(path) {
        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(f, 256 * 1024), &mut head);
    }
    Some(if turns(orientation_of(&head)) { (h, w) } else { (w, h) })
}

/// `path` decoded whole and turned as its EXIF says.
pub(crate) fn decode_shown(path: &Path) -> Option<image::DynamicImage> {
    let bytes = std::fs::read(path).ok()?;
    let mut im = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?.decode().ok()?;
    im.apply_orientation(orientation_of(&bytes));
    Some(im)
}

/// `path` decoded with its long edge at most `cap` (0: as is), with the
/// file's own size (as shown: a photo's EXIF orientation applied).
pub(crate) fn shrunk(path: &Path, cap: u32) -> Result<(image::DynamicImage, u32, u32), ImageCacheError> {
    // A PNG streams from the file, never read whole.
    let (im, w, h) = match if cap > 0 { decode_png(path, cap) } else { None } {
        Some(p) => p,
        None => {
            let bytes = std::fs::read(path)?;
            // drawn at its own size, or shrunk to `cap`
            if is_svg(&bytes) {
                return svg_pixels(&bytes, cap).ok_or(ImageCacheError::Asset("not an SVG that can be drawn".into()));
            }
            let format = image::guess_format(&bytes)?;
            let jpeg = if format == image::ImageFormat::Jpeg && cap > 0 {
                std::panic::catch_unwind(|| decode_jpeg(&bytes, cap)).ok().flatten()
            } else {
                None
            };
            let (mut im, w, h) = match jpeg {
                Some(j) => j,
                None => {
                    let im = image::load_from_memory_with_format(&bytes, format)?;
                    let (w, h) = (im.width(), im.height());
                    (im, w, h)
                }
            };
            let o = orientation_of(&bytes);
            im.apply_orientation(o);
            if turns(o) { (im, h, w) } else { (im, w, h) }
        }
    };
    let long = w.max(h);
    // Shrink before adding alpha: a JPEG decodes to 3 bytes a pixel.
    let im = if cap > 0 && im.width().max(im.height()) > cap {
        let k = cap as f64 / long as f64;
        let small = im.thumbnail_exact(((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
        drop(im);
        small
    } else {
        im
    };
    Ok((im, w, h))
}

/// A PNG shrunk row by row as it decodes (box filter, alpha-weighted), so only
/// a row of the file and a row of sums are ever held, never the full image.
/// With the file's own size; None for what is left to `image` (interlaced,
/// or not larger than `cap`).
pub(crate) fn decode_png(path: &Path, cap: u32) -> Option<(image::DynamicImage, u32, u32)> {
    let mut d = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().ok()?;
    let info = r.info();
    let (w, h) = (info.width, info.height);
    if info.interlaced || w.max(h) <= cap {
        return None;
    }
    let k = cap as f64 / w.max(h) as f64;
    let (tw, th) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
    let n = match r.output_color_type() {
        (png::ColorType::Grayscale, _) => 1,
        (png::ColorType::GrayscaleAlpha, _) => 2,
        (png::ColorType::Rgb, _) => 3,
        (png::ColorType::Rgba, _) => 4,
        _ => return None,
    };
    let col: Vec<u32> = (0..w).map(|x| (x as u64 * tw as u64 / w as u64) as u32).collect();
    // Per output pixel: alpha-weighted r, g, b, then alpha and pixel count.
    let mut sum = vec![[0u64; 5]; tw as usize];
    let mut out = vec![0u8; tw as usize * th as usize * 4];
    let flush = |sum: &mut [[u64; 5]], row: &mut [u8]| {
        for (s, px) in sum.iter_mut().zip(row.as_chunks_mut::<4>().0) {
            for c in 0..3 {
                if let Some(v) = (s[c] + s[3] / 2).checked_div(s[3]) {
                    px[c] = v as u8;
                }
            }
            if let Some(a) = (s[3] + s[4] / 2).checked_div(s[4]) {
                px[3] = a as u8;
            }
            *s = [0; 5];
        }
    };
    let mut oy = 0;
    for y in 0..h {
        let ty = (y as u64 * th as u64 / h as u64) as u32;
        if ty != oy {
            flush(&mut sum, &mut out[(oy * tw * 4) as usize..((oy + 1) * tw * 4) as usize]);
            oy = ty;
        }
        let row = r.next_row().ok()??;
        for (x, p) in row.data().chunks_exact(n).enumerate() {
            let (v, a) = match n {
                1 => ([p[0]; 3], 255),
                2 => ([p[0]; 3], p[1]),
                3 => ([p[0], p[1], p[2]], 255),
                _ => ([p[0], p[1], p[2]], p[3]),
            };
            let s = &mut sum[col[x] as usize];
            let a = a as u64;
            for c in 0..3 {
                s[c] += v[c] as u64 * a;
            }
            s[3] += a;
            s[4] += 1;
        }
    }
    flush(&mut sum, &mut out[(oy * tw * 4) as usize..((oy + 1) * tw * 4) as usize]);
    Some((image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(tw, th, out)?), w, h))
}

/// A JPEG shrunk while it decodes (the IDCT outputs 1/2, 1/4 or 1/8 of each
/// block), so a photo never sits in memory at full size. With the file's own
/// size; None for what is left to `image` (CMYK, 16-bit).
pub(crate) fn decode_jpeg(bytes: &[u8], cap: u32) -> Option<(image::DynamicImage, u32, u32)> {
    use jpeg_decoder::{Decoder, PixelFormat};
    let mut d = Decoder::new(bytes);
    d.read_info().ok()?;
    let info = d.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    if w.max(h) > cap {
        // The IDCT only halves; a step up to 15% under the cap is close enough
        // (a 4032 px photo at a 2048 cap decodes at 2016, not in full).
        let k = cap as f64 * 0.85 / w.max(h) as f64;
        d.scale(((w as f64 * k).ceil() as u16).max(1), ((h as f64 * k).ceil() as u16).max(1)).ok()?;
    }
    let pixels = d.decode().ok()?;
    let out = d.info()?;
    let (ow, oh) = (out.width as u32, out.height as u32);
    let im = match out.pixel_format {
        PixelFormat::RGB24 => image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(ow, oh, pixels)?),
        PixelFormat::L8 => image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(ow, oh, pixels)?),
        _ => return None,
    };
    Some((im, w, h))
}

#[cfg(test)]
mod tests {
    use super::{camera_thumb, cap, decode_kept, decode_png, decode_shown, orientation_of, shown_dims, shrunk};

    fn photo(dir: &std::path::Path, w: u32, h: u32) -> std::path::PathBuf {
        let p = dir.join(format!("{w}x{h}.jpg"));
        let im = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8])
        });
        image::DynamicImage::ImageRgb8(im).save_with_format(&p, image::ImageFormat::Jpeg).unwrap();
        p
    }

    /// A photo's own small copy is found in its Exif data, turned with it, and let alone when it is another shape.
    #[test]
    fn a_photo_shows_its_own_small_copy_first() {
        let jpeg = |w: u32, h: u32| {
            let mut out = vec![];
            jpeg_encoder_like(w, h, &mut out);
            out
        };
        // a baseline grey JPEG by hand: one quantiser, one DC and one AC table, every block empty
        fn jpeg_encoder_like(w: u32, h: u32, out: &mut Vec<u8>) {
            out.extend([0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0]);
            out.extend([1u8; 64]);
            out.extend([0xFF, 0xC0, 0, 11, 8, (h >> 8) as u8, h as u8, (w >> 8) as u8, w as u8, 1, 1, 0x11, 0]);
            for class in [0x00u8, 0x10] {
                out.extend([0xFF, 0xC4, 0, 20, class, 1]);
                out.extend([0u8; 15]);
                out.push(0);
            }
            out.extend([0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0]);
            // two zero bits a block
            let blocks = (w.div_ceil(8) * h.div_ceil(8)) as usize;
            let (full, rest) = (blocks / 4, blocks % 4);
            out.extend(std::iter::repeat_n(0u8, full));
            if rest > 0 {
                out.push(0xFFu8 >> (rest * 2));
            }
            out.extend([0xFF, 0xD9]);
        }
        // Exif: the first directory holds the orientation, the second points at the copy
        let photo = |(w, h): (u32, u32), thumb: &[u8], turn: u8| {
            let mut t: Vec<u8> = b"MM\0*".to_vec();
            t.extend(8u32.to_be_bytes());
            t.extend([0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, turn, 0, 0]);
            t.extend(26u32.to_be_bytes());
            t.extend([0, 2, 0x02, 0x01, 0, 4, 0, 0, 0, 1]);
            t.extend(56u32.to_be_bytes());
            t.extend([0x02, 0x02, 0, 4, 0, 0, 0, 1]);
            t.extend((thumb.len() as u32).to_be_bytes());
            t.extend(0u32.to_be_bytes());
            assert_eq!(t.len(), 56);
            t.extend(thumb);
            let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
            out.extend(((t.len() + 8) as u16).to_be_bytes());
            out.extend(b"Exif\0\0");
            out.extend(&t);
            out.extend(&jpeg(w, h)[2..]);
            out
        };
        let dir = fdl_core::vfs::TestDir::new("camera-thumb");
        let p = dir.join("a.jpg");
        let size = |b: Vec<u8>| {
            std::fs::write(&p, b).unwrap();
            camera_thumb(&p).map(|im| (im.width(), im.height()))
        };
        assert_eq!(size(photo((800, 600), &jpeg(160, 120), 1)), Some((160, 120)));
        assert_eq!(size(photo((800, 600), &jpeg(160, 120), 6)), Some((120, 160)), "turned with the photo");
        assert_eq!(size(photo((900, 600), &jpeg(160, 120), 1)), None, "padded to another shape");
        assert_eq!(size(jpeg(800, 600)), None, "none kept");
        // a directory that points past the end
        let mut cut = photo((800, 600), &jpeg(160, 120), 1);
        cut.truncate(60);
        assert_eq!(size(cut), None);
    }

    /// an animated WebP keeps its frames and their times, shrunk like a still; a still one is one frame.
    #[test]
    fn animated_webps_keep_their_frames() {
        let still = |c: [u8; 4]| {
            let mut out = vec![];
            image::codecs::webp::WebPEncoder::new_lossless(&mut out)
                .encode(&c.repeat(40 * 20), 40, 20, image::ExtendedColorType::Rgba8)
                .unwrap();
            out
        };
        let (red, blue) = (still([255, 0, 0, 255]), still([0, 0, 255, 255]));
        let chunk = |name: &[u8; 4], data: &[u8]| {
            let mut c = name.to_vec();
            c.extend((data.len() as u32).to_le_bytes());
            c.extend(data);
            if data.len() % 2 == 1 {
                c.push(0)
            }
            c
        };
        let u24 = |n: u32| n.to_le_bytes()[..3].to_vec();
        // The still files' own image chunk (after RIFF, size, WEBP), framed.
        let frame = |f: &[u8], ms: u32| {
            chunk(b"ANMF", &[u24(0), u24(0), u24(39), u24(19), u24(ms), vec![0], f[12..].to_vec()].concat())
        };
        let body = [
            b"WEBP".to_vec(),
            chunk(b"VP8X", &[vec![0x12, 0, 0, 0], u24(39), u24(19)].concat()),
            chunk(b"ANIM", &[0; 6]),
            frame(&red, 80),
            frame(&blue, 200),
        ]
        .concat();
        let dir = fdl_core::vfs::TestDir::new("quiet-webp");
        let (moving, one) = (dir.join("a.webp"), dir.join("b.webp"));
        std::fs::write(&moving, chunk(b"RIFF", &body)).unwrap();
        std::fs::write(&one, &red).unwrap();
        for (cap, w) in [(0, 40), (10, 10)] {
            let im = decode_kept(&moving, cap).unwrap();
            assert_eq!((im.frame_count(), im.size(0).width.0), (2, w), "cap {cap}");
            assert_eq!([0, 1].map(|i| im.delay(i).numer_denom_ms().0 / im.delay(i).numer_denom_ms().1), [80, 200]);
            // BGRA (the decoder's blending may round a channel down by one)
            for (i, want) in [[0u8, 0, 255, 255], [255, 0, 0, 255]].iter().enumerate() {
                assert!(im.as_bytes(i).unwrap()[..4].iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= 1), "frame {i}");
            }
        }
        assert_eq!(decode_kept(&one, 0).unwrap().frame_count(), 1);
    }

    /// an 8×4 JPEG whose EXIF says turn 90° clockwise (a phone's portrait shot) shows 4×8, as
    /// its size for layout says too; its left half (blue) ends up on top.
    #[test]
    fn exif_orientation_turns_a_photo() {
        use base64::Engine;
        let jpeg = base64::engine::general_purpose::STANDARD.decode("/9j/4AAQSkZJRgABAQAAAQABAAD/4QAiRXhpZgAATU0AKgAAAAgAAQESAAMAAAABAAYAAAAAAAD/2wBDAAIBAQEBAQIBAQECAgICAgQDAgICAgUEBAMEBgUGBgYFBgYGBwkIBgcJBwYGCAsICQoKCgoKBggLDAsKDAkKCgr/2wBDAQICAgICAgUDAwUKBwYHCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgr/wAARCAAEAAgDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwD4D+Bf/MU/7Yf+1KKKKn6SX/J6c1/7gf8AqNRP7x8AP+TR5b/3G/8AUiqf/9k=").unwrap();
        assert_eq!(orientation_of(&jpeg), image::metadata::Orientation::Rotate90);
        assert_eq!(orientation_of(b"\x89PNG\r\n\x1a\n"), image::metadata::Orientation::NoTransforms);
        let dir = fdl_core::vfs::TestDir::new("exif-turn");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("portrait.jpg");
        std::fs::write(&path, &jpeg).unwrap();
        assert_eq!(shown_dims(&path), Some((4, 8)));
        for cap in [0, 6] {
            let (im, w, h) = shrunk(&path, cap).unwrap();
            assert_eq!((w, h), (4, 8), "cap {cap}");
            assert!(im.height() > im.width(), "cap {cap}: {}×{}", im.width(), im.height());
        }
        let shown = decode_shown(&path).unwrap().into_rgb8();
        assert_eq!((shown.width(), shown.height()), (4, 8));
        let (top, bottom) = (shown.get_pixel(1, 1), shown.get_pixel(1, 6));
        assert!(top[2] > top[0] && bottom[0] > bottom[2], "turned the wrong way: top {top:?} bottom {bottom:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn caps_round_up_in_steps() {
        assert_eq!((cap(0.), cap(1.), cap(386.), cap(1380.), cap(2017.), cap(9000.)), (0, 128, 512, 1536, 2048, 0));
    }

    /// Shrunk at decode (the JPEG at most 15% under the cap), never above it;
    /// the hollow copy keeps id and size.
    #[test]
    fn pictures_decode_at_their_shown_size() {
        let dir = fdl_core::vfs::TestDir::new("qmd-pic");
        std::fs::create_dir_all(&dir).unwrap();
        let p = photo(&dir, 4032, 3024);
        for (c, long) in [(2048, 2016), (512, 504), (384, 384)] {
            let im = decode_kept(&p, c).unwrap();
            let s = im.size(0);
            assert_eq!(s.width.0 as u32, long, "cap {c}");
            assert!(s.width.0 as u32 <= c && s.width.0 as f32 >= c as f32 * 0.85);
            let h = im.hollow().unwrap();
            assert!(h.is_hollow() && h.id == im.id && h.size(0) == s && h.as_bytes(0).is_none());
        }
        // 0 keeps every pixel; a PNG shrinks through `image`.
        assert_eq!(decode_kept(&p, 0).unwrap().size(0).width.0, 4032);
        let png = dir.join("wide.png");
        image::RgbaImage::new(3000, 1000).save(&png).unwrap();
        assert_eq!(decode_kept(&png, 1024).unwrap().size(0).width.0, 1024);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// PNGs shrink row by row to the same size as `thumbnail_exact`, and close
    /// to its pixels, whatever the color type; small or interlaced ones are
    /// left to `image`.
    #[test]
    fn pngs_shrink_while_streaming() {
        let dir = fdl_core::vfs::TestDir::new("qmd-png");
        std::fs::create_dir_all(&dir).unwrap();
        let px = |x: u32, y: u32| {
            image::Rgba([
                (x * 255 / 2999) as u8,
                (y * 255 / 1199) as u8,
                ((x + y) % 256) as u8,
                (255 - y * 255 / 1199) as u8,
            ])
        };
        let rgba = image::RgbaImage::from_fn(3000, 1200, px);
        let opaque = image::DynamicImage::ImageRgba8(rgba.clone()).to_rgb8();
        let gray = image::DynamicImage::ImageRgba8(rgba.clone()).to_luma8();
        let cases: [(&str, image::DynamicImage); 3] =
            [("rgba", rgba.into()), ("rgb", opaque.into()), ("gray", gray.into())];
        for (name, im) in cases {
            let p = dir.join(format!("{name}.png"));
            im.save(&p).unwrap();
            let (got, w, h) = decode_png(&p, 1024).unwrap();
            assert_eq!((w, h, got.width(), got.height()), (3000, 1200, 1024, 410), "{name}");
            let want = im.thumbnail_exact(1024, 410).into_rgba8();
            let got = got.into_rgba8();
            // Away from the box edges (the filters split them differently).
            for (x, y) in [(10, 10), (500, 200), (1000, 400), (300, 50)] {
                let (a, b) = (got.get_pixel(x, y).0, want.get_pixel(x, y).0);
                let close = (0..4).all(|c| (a[c] as i32 - b[c] as i32).abs() <= 4 || (c < 3 && a[3] < 8));
                assert!(close, "{name} at {x},{y}: {a:?} vs {b:?}");
            }
            assert_eq!(decode_kept(&p, 1024).unwrap().size(0).width.0, 1024);
        }
        assert!(decode_png(&dir.join("rgb.png"), 4096).is_none());
        assert!(decode_png(&dir.join("missing.png"), 512).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
