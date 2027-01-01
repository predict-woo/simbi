//! Whether the system is set to show less motion.

use objc2_app_kit::NSWorkspace;

pub(crate) fn on() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}
