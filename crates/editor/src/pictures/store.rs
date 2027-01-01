//! Picture files: which kinds are taken, and keeping one beside its page.

use crate::pictures::svg::svg_to_png;
use gpui::*;
use std::path::{Path, PathBuf};

pub(crate) const FORMATS: [&str; 6] = ["jpeg", "jpg", "png", "gif", "webp", "bmp"];

/// What a picture block can be made of: `FORMATS`, and SVG, kept as a PNG drawn from it.
pub(crate) fn takes(ext: &str) -> bool {
    FORMATS.contains(&ext) || is_svg_ext(ext)
}

pub(crate) fn is_svg_ext(ext: &str) -> bool {
    matches!(ext, "svg" | "svg+xml")
}

pub(crate) const MAX_BYTES: u64 = 20 * 1024 * 1024;

pub(crate) const BAD_FORMAT: &str = "Supported image formats: JPEG, JPG, PNG, GIF, WebP and BMP";

pub(crate) const BAD_DIMS: &str = "Could not read image dimensions";

pub(crate) const TOO_BIG: &str = "Images must be 20 MB or smaller";

/// macOS screenshots may only offer TIFF. Store those as lossless PNG;
/// other clipboard formats keep their original bytes (including animation).
pub(crate) fn clipboard_image_data(
    img: &gpui::Image,
) -> Result<(std::borrow::Cow<'_, [u8]>, &'static str), &'static str> {
    if img.bytes.len() as u64 > MAX_BYTES {
        return Err(TOO_BIG);
    }
    let ext = match img.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Gif => "gif",
        ImageFormat::Webp => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Svg => "svg",
        ImageFormat::Ico | ImageFormat::Pnm => return Err(BAD_FORMAT),
        ImageFormat::Tiff => {
            let im = image::ImageReader::with_format(std::io::Cursor::new(&img.bytes), image::ImageFormat::Tiff)
                .decode()
                .map_err(|_| BAD_DIMS)?;
            let mut png = std::io::Cursor::new(Vec::new());
            im.write_to(&mut png, image::ImageFormat::Png).map_err(|_| BAD_DIMS)?;
            return Ok((std::borrow::Cow::Owned(png.into_inner()), "png"));
        }
    };
    Ok((std::borrow::Cow::Borrowed(&img.bytes), ext))
}

/// `store_image_named` into `assets`: an import names the library it writes to, never the one in front.
pub(crate) fn store_image_in(
    assets: &Path,
    bytes: &[u8],
    ext: &str,
    name: Option<&str>,
) -> Result<PathBuf, &'static str> {
    let mut ext = ext.to_ascii_lowercase();
    if !takes(&ext) {
        return Err(BAD_FORMAT);
    }
    if bytes.len() as u64 > MAX_BYTES {
        return Err(TOO_BIG);
    }
    let drawn;
    let bytes = if is_svg_ext(&ext) {
        drawn = svg_to_png(bytes)?;
        ext = "png".into();
        &drawn[..]
    } else {
        bytes
    };
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .ok_or(BAD_DIMS)?;
    let id = uuid::Uuid::new_v4().to_string();
    let name: Option<String> = name
        .map(|n| {
            n.chars()
                .map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c })
                .take(80)
                .collect::<String>()
        })
        .map(|n| n.trim().trim_start_matches('.').to_string())
        .filter(|n| !n.is_empty());
    let file = match name {
        Some(n) => format!("{}-{n}.{ext}", &id[..8]),
        None => format!("{id}.{ext}"),
    };
    let _ = std::fs::create_dir_all(assets);
    let path = assets.join(file);
    std::fs::write(&path, bytes).map_err(|_| BAD_DIMS)?;
    Ok(path)
}

pub(crate) fn is_local_image_file(p: &Path) -> bool {
    let ext = p.extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase();
    p.is_absolute() && takes(&ext) && p.is_file()
}

#[cfg(test)]
mod tests {
    use super::{BAD_DIMS, clipboard_image_data};

    use gpui::ImageFormat;

    #[test]
    fn clipboard_tiff_preserves_pixels_as_png() {
        let pixels = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 80, 255, 128]).unwrap();
        let mut tiff = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(pixels.clone()).write_to(&mut tiff, image::ImageFormat::Tiff).unwrap();
        let img = gpui::Image::from_bytes(ImageFormat::Tiff, tiff.into_inner());
        let (png, ext) = clipboard_image_data(&img).unwrap();
        assert_eq!(ext, "png");
        assert_eq!(image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap().into_rgba8(), pixels);
    }

    #[test]
    fn clipboard_invalid_tiff_is_rejected() {
        let img = gpui::Image::from_bytes(ImageFormat::Tiff, b"broken tiff".to_vec());
        assert_eq!(clipboard_image_data(&img).unwrap_err(), BAD_DIMS);
    }

    #[test]
    fn clipboard_gif_keeps_original_bytes() {
        let img = gpui::Image::from_bytes(ImageFormat::Gif, b"GIF89a".to_vec());
        let (bytes, ext) = clipboard_image_data(&img).unwrap();
        assert_eq!(ext, "gif");
        assert!(matches!(bytes, std::borrow::Cow::Borrowed(_)));
        assert_eq!(&*bytes, img.bytes);
    }
}
