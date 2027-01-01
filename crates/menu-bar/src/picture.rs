use std::ptr;
use std::slice;

use objc2::AnyThread as _;
use objc2::rc::Retained;
use objc2_app_kit::{NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage};
use objc2_foundation::NSSize;

/// How many pixels there are to a point on the displays of most Macs.
const SCALE: f64 = 2.;

/// A picture for the menu bar. Only its opacity counts: the Mac colors it like everything else
/// there.
#[derive(Clone, Debug)]
pub struct Picture(Retained<NSImage>);

impl Picture {
    /// From four bytes for every pixel, the opacity last, with two pixels to a point. `None` if
    /// there are too few or too many of them.
    pub fn new(pixels: &[u8], width: usize, height: usize) -> Option<Self> {
        if pixels.is_empty() || pixels.len() != width * height * 4 {
            return None;
        }
        let [wide, high] = [width, height].map(|side| side.try_into().ok());
        let (wide, high) = (wide?, high?);
        // SAFETY: without planes the new object allocates its own.
        let drawn = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), ptr::null_mut(), wide, high, 8, 4, true, false, NSDeviceRGBColorSpace, wide * 4, 32,
            )
        }?;
        // SAFETY: that many bytes were just allocated, in rows without a gap, and nobody else
        // knows about them yet.
        unsafe { slice::from_raw_parts_mut(drawn.bitmapData(), pixels.len()) }.copy_from_slice(pixels);
        let picture = NSImage::initWithSize(NSImage::alloc(), NSSize::new(width as f64 / SCALE, height as f64 / SCALE));
        picture.addRepresentation(&drawn);
        picture.setTemplate(true);
        Some(Self(picture))
    }

    pub(crate) fn image(&self) -> &NSImage {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_sharp_and_gets_its_color_from_the_menu_bar() {
        let picture = Picture::new(&[0, 0, 0, 255].repeat(44 * 36), 44, 36).unwrap();
        assert_eq!(picture.image().size(), NSSize::new(22., 18.));
        assert!(picture.image().isTemplate());
    }

    #[test]
    fn pixels_have_to_fill_the_picture() {
        assert!(Picture::new(&[0; 16], 2, 2).is_some());
        assert!(Picture::new(&[0; 12], 2, 2).is_none());
        assert!(Picture::new(&[], 0, 0).is_none());
    }
}
