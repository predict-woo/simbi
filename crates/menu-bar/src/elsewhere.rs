//! Presses of a mouse button outside of this app.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use objc2_foundation::NSProcessInfo;

/// How long after the button was released the Mac may still act on the press, in seconds.
const AFTERMATH: f64 = 0.3;

/// The time of a press is not exactly the same everywhere. Two presses are further apart than this.
const INACCURACY: f64 = 0.05;

/// Notices presses for as long as it exists. What is pressed gets them all the same.
pub(crate) struct PressesElsewhere {
    monitor: Retained<AnyObject>,
}

impl PressesElsewhere {
    pub(crate) fn watch(noticed: impl Fn(MousePress) + 'static) -> Option<Self> {
        let buttons = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
        let handler = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: the Mac passes an event that lives as long as the call.
            noticed(MousePress { at: unsafe { event.as_ref() }.timestamp() });
        });
        let monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(buttons, &handler)?;
        Some(Self { monitor })
    }
}

impl Drop for PressesElsewhere {
    fn drop(&mut self) {
        // SAFETY: this is what the Mac has returned for it.
        unsafe { NSEvent::removeMonitor(&self.monitor) };
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MousePress {
    /// In seconds since the Mac was started.
    at: f64,
}

impl MousePress {
    /// Whether what happens now comes from this press, however long the button is held.
    pub(crate) fn is_going_on(self) -> bool {
        let since =
            |event| CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::CombinedSessionState, event);
        let now = NSProcessInfo::processInfo().systemUptime();
        self.explains(now, since(CGEventType::LeftMouseDown), since(CGEventType::LeftMouseUp))
    }

    fn explains(self, now: f64, since_pressed: f64, since_released: f64) -> bool {
        let is_newest = now - since_pressed < self.at + INACCURACY;
        let is_held = since_pressed < since_released;
        is_newest && (is_held || since_released < AFTERMATH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESS: MousePress = MousePress { at: 1000. };

    #[test]
    fn what_happens_while_the_button_is_held_comes_from_the_press() {
        assert!(PRESS.explains(1000.04, 0.04, 60.));
        assert!(PRESS.explains(1003., 3., 60.), "however long that takes");
    }

    #[test]
    fn so_does_what_happens_right_after_the_button_was_released() {
        assert!(PRESS.explains(1000.12, 0.12, 0.02));
        assert!(PRESS.explains(1003.02, 3.02, 0.02), "also after a long press");
        assert!(!PRESS.explains(1005., 5., 4.9), "the user has used the keyboard since");
    }

    #[test]
    fn what_happens_after_another_press_comes_from_that_one() {
        assert!(!PRESS.explains(1000.22, 0.02, 0.12), "a quick second click");
        assert!(!PRESS.explains(1000.3, 0.1, 0.01));
    }
}
