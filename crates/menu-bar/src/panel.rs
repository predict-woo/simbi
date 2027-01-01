use objc2::rc::Retained;
use objc2::{ClassType as _, MainThreadMarker, available};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization as _, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSAutoresizingMaskOptions, NSColor, NSGlassEffectView, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindowOrderingMode, NSWorkspace,
};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::motion;

/// Turns a transparent window into a sheet of glass that grows out of the menu bar. Nothing shows
/// of the window until then.
///
/// The glass is real since macOS 26. Before, it is the blur that the Mac puts behind its menus.
pub struct Panel {
    /// Everything in the window.
    content: Retained<NSView>,
    sheet: Sheet,
    origin: CGPoint,
}

enum Sheet {
    Glass(Retained<NSGlassEffectView>),
    Blur(Retained<NSVisualEffectView>),
}

/// How the glass goes with what is on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub is_dark: bool,
    /// Red, green, blue and how much of it there is, each from 0 to 1. It keeps text readable over
    /// whatever is behind the glass.
    pub tint: [f64; 4],
}

/// What the sheet leaves free at the edges of the window, where the glass casts its light.
#[derive(Clone, Copy, Debug)]
pub struct Margin {
    pub top: f64,
    pub rest: f64,
}

impl Panel {
    /// `origin` is how far from the left edge of the window the panel comes out of the menu bar.
    ///
    /// `None` if this isn't a window of this Mac.
    pub fn new(window: &impl HasWindowHandle, margin: Margin, radius: f64, origin: f64) -> Option<Self> {
        let main_thread = MainThreadMarker::new()?;
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
        // SAFETY: the handle has a pointer to a view, which lives at least as long as the borrow
        // of the window.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let window = view.window()?;
        let content = window.contentView()?;
        // Its shadow would be that of a rectangle.
        window.setHasShadow(false);
        let NSRect { origin: corner, size } = content.bounds();
        let sheet = Sheet::new(radius, main_thread);
        sheet.view().setFrame(NSRect::new(
            NSPoint::new(corner.x + margin.rest, corner.y + if content.isFlipped() { margin.top } else { margin.rest }),
            NSSize::new(size.width - 2. * margin.rest, size.height - margin.top - margin.rest),
        ));
        sheet.view().setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        content.addSubview_positioned_relativeTo(sheet.view(), NSWindowOrderingMode::Below, None);
        // Only layers that were there in an earlier frame can move.
        content.setWantsLayer(true);
        content.layer()?.setOpacity(0.);
        let top = if content.isFlipped() { margin.top } else { size.height - margin.top };
        Some(Self { content, sheet, origin: CGPoint::new(origin, top) })
    }

    pub fn set_look(&self, look: Look) {
        // SAFETY: constants of AppKit.
        let name = unsafe { if look.is_dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
        // Glass would otherwise follow what is behind it, and turn dark under dark text.
        self.sheet.view().setAppearance(NSAppearance::appearanceNamed(name).as_deref());
        if let Sheet::Glass(glass) = &self.sheet {
            let [red, green, blue, alpha] = look.tint;
            glass.setTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, alpha)));
        }
    }

    /// Shows the panel. The window has to have drawn its first frame.
    pub fn grow(&self) {
        if let Some(layer) = self.layer() {
            motion::grow(&layer, self.origin, is_motion_reduced());
        }
    }

    /// Hides the panel. After [`motion::SHRINKING`] the window can go.
    pub fn shrink(&self) {
        if let Some(layer) = self.layer() {
            motion::shrink(&layer, self.origin, is_motion_reduced());
        }
    }

    fn layer(&self) -> Option<Retained<CALayer>> {
        self.content.layer()
    }
}

impl Sheet {
    fn new(radius: f64, main_thread: MainThreadMarker) -> Self {
        if available!(macos = 26.0) {
            let glass = NSGlassEffectView::new(main_thread);
            glass.setCornerRadius(radius);
            return Self::Glass(glass);
        }
        let blur = NSVisualEffectView::new(main_thread);
        blur.setMaterial(NSVisualEffectMaterial::Menu);
        blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        // Also while another app is in front, which it usually is.
        blur.setState(NSVisualEffectState::Active);
        blur.setWantsLayer(true);
        if let Some(layer) = blur.layer() {
            layer.setCornerRadius(radius);
            layer.setMasksToBounds(true);
        }
        Self::Blur(blur)
    }

    fn view(&self) -> &NSView {
        match self {
            Self::Glass(glass) => glass.as_super(),
            Self::Blur(blur) => blur.as_super(),
        }
    }
}

/// Whether the user has asked the Mac for less of it.
fn is_motion_reduced() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}
