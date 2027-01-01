//! The icons of other apps on this Mac.

use std::sync::Arc;

use gpui_kit::{Image, ImageFormat};
use objc2::AnyThread as _;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSWorkspace};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

/// In pixels: enough for the 36 points it is shown with at most.
const SIDE: f64 = 72.;

/// The icon that the Finder shows for the app with this bundle identifier. `None` if it isn't on
/// this Mac.
pub fn app_icon(id: &str) -> Option<Arc<Image>> {
    let workspace = NSWorkspace::sharedWorkspace();
    let app = workspace.URLForApplicationWithBundleIdentifier(&NSString::from_str(id))?;
    let png = png(&workspace.iconForFile(&*app.path()?))?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

fn png(icon: &NSImage) -> Option<Vec<u8>> {
    let mut place = NSRect::new(NSPoint::ZERO, NSSize::new(SIDE, SIDE));
    // SAFETY: a valid rectangle, and no hints that could be of a wrong type.
    let picture = unsafe { icon.CGImageForProposedRect_context_hints(&mut place, None, None) }?;
    let picture = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &picture);
    // SAFETY: there are no properties that could be of a wrong type.
    let png = unsafe { picture.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(png.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_that_are_here_have_an_icon() {
        assert!(app_icon("com.apple.finder").is_some_and(|icon| icon.bytes.starts_with(b"\x89PNG")));
        assert!(app_icon("com.example.calls").is_none());
    }
}
