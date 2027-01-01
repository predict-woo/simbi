//! What the Mac tells when the user does something with the item.

use std::cell::{Cell, RefCell};

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Bool};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSMenu, NSMenuItem, NSStatusItem};
use objc2_foundation::{NSObject, NSObjectProtocol as _};

use crate::Event;
use crate::elsewhere::{MousePress, PressesElsewhere};

pub(crate) struct Ivars {
    tell: Box<dyn Fn(Event)>,
    item: Retained<NSStatusItem>,
    menu: RefCell<Retained<NSMenu>>,
    /// Whether a click opens the panel. Otherwise it opens the menu, which the Mac takes care of.
    has_panel: Cell<bool>,
    is_panel_open: Cell<bool>,
    /// While the panel is open.
    elsewhere: RefCell<Option<PressesElsewhere>>,
    /// The press that has closed the panel last, if one did.
    closing_press: Cell<Option<MousePress>>,
}

define_class!(
    // SAFETY: NSObject may be subclassed freely, and the class does nothing when it is dropped.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub(crate) struct Target;

    impl Target {
        #[unsafe(method(chose:))]
        fn chose(&self, chosen: &NSMenuItem) {
            if let Ok(place) = chosen.tag().try_into() {
                (self.ivars().tell)(Event::Chosen(place));
            }
        }

        #[unsafe(method(pressed:))]
        fn pressed(&self, _: &AnyObject) {
            match self.press() {
                Press::Secondary => self.show_menu(),
                // The Mac begins or ends a session.
                Press::Primary if self.has_sessions() => {}
                Press::Primary if self.was_closed_by_this_press() => {}
                Press::Primary | Press::Spoken => self.toggle_panel(),
            }
        }

        #[unsafe(method(statusItem:didBeginExpandedInterfaceSession:))]
        fn session_began(&self, _: &AnyObject, _: &AnyObject) {
            if self.was_closed_by_this_press() {
                // A session can only be cancelled once it has begun.
                // SAFETY: this object has such a method, which takes nothing.
                let () = unsafe {
                    msg_send![self, performSelector: sel!(endSession), withObject: None::<&AnyObject>, afterDelay: 0_f64]
                };
            } else {
                self.set_panel_open(true);
            }
        }

        #[unsafe(method(endSession))]
        fn end_session_now(&self) {
            self.end_session();
        }

        #[unsafe(method(statusItemDidEndExpandedInterfaceSession:animated:))]
        fn session_ended(&self, _: &AnyObject, _: Bool) {
            self.set_panel_open(false);
        }
    }
);

/// How the item was pressed.
enum Press {
    Primary,
    Secondary,
    /// Not with the mouse, but by VoiceOver or a script.
    Spoken,
}

impl Target {
    pub(crate) fn new(
        item: Retained<NSStatusItem>,
        tell: impl Fn(Event) + 'static,
        main_thread: MainThreadMarker,
    ) -> Retained<Self> {
        let ivars = Ivars {
            tell: Box::new(tell),
            item,
            menu: RefCell::new(NSMenu::new(main_thread)),
            has_panel: Cell::new(false),
            is_panel_open: Cell::new(false),
            elsewhere: RefCell::new(None),
            closing_press: Cell::new(None),
        };
        let this = Self::alloc(main_thread).set_ivars(ivars);
        // SAFETY: this is how an NSObject is initialized.
        unsafe { msg_send![super(this), init] }
    }

    pub(crate) fn set_menu(&self, menu: Retained<NSMenu>) {
        self.ivars().menu.replace(menu);
        self.offer(self.ivars().has_panel.get());
    }

    pub(crate) fn set_has_panel(&self, has_panel: bool) {
        if self.ivars().has_panel.replace(has_panel) != has_panel {
            self.offer(has_panel);
        }
    }

    /// Lets the next click open either the panel or the menu, which the Mac does by itself.
    fn offer(&self, panel: bool) {
        let menu = self.ivars().menu.borrow().clone();
        self.item().setMenu((!panel).then_some(&menu));
        // Since macOS 27 the Mac runs sessions for panels: it marks the item while one is open, and
        // ends it when another item's begins.
        if self.has_sessions() {
            let delegate = panel.then_some(self);
            // SAFETY: the item has such a property, which doesn't keep the delegate alive. This
            // object implements both methods of its protocol.
            let () = unsafe { msg_send![self.item(), setExpandedInterfaceDelegate: delegate] };
        }
    }

    /// The panel was closed by something else than the item.
    pub(crate) fn panel_closed(&self) {
        // First, as what ends now is no news.
        self.ivars().is_panel_open.set(false);
        self.ivars().elsewhere.replace(None);
        self.end_session();
    }

    fn end_session(&self) {
        if let Some(session) = self.session() {
            // SAFETY: a session can be cancelled at any time.
            let () = unsafe { msg_send![&session, cancel] };
        }
    }

    /// For the secondary button, while the panel has the primary one.
    fn show_menu(&self) {
        self.offer(false);
        if let Some(button) = self.item().button(self.mtm()) {
            // SAFETY: a button can be clicked without a sender. This returns when the menu is closed.
            unsafe { button.performClick(None) };
        }
        // By now the recording may be over.
        self.offer(self.ivars().has_panel.get());
    }

    fn toggle_panel(&self) {
        let is_open = self.ivars().is_panel_open.get();
        self.set_panel_open(!is_open);
        if is_open {
            self.panel_closed();
        }
    }

    fn set_panel_open(&self, is_open: bool) {
        if self.ivars().is_panel_open.replace(is_open) != is_open {
            if is_open {
                self.watch_elsewhere();
            }
            (self.ivars().tell)(if is_open { Event::PanelOpens } else { Event::PanelCloses });
        }
    }

    /// The Mac doesn't tell when the item is pressed while the panel is open. Since macOS 27 that is
    /// a press in another app, which doesn't even take the keys from the panel.
    fn watch_elsewhere(&self) {
        let this = Weak::new(self);
        self.ivars().elsewhere.replace(PressesElsewhere::watch(move |press| {
            if let Some(this) = this.load()
                && this.ivars().is_panel_open.get()
            {
                this.ivars().closing_press.set(Some(press));
                // This isn't the place to stop watching. The panel does that when it is closed.
                this.set_panel_open(false);
            }
        }));
    }

    /// Whether the user has pressed the item to close the panel. It must not open again when the
    /// press gets to the item.
    fn was_closed_by_this_press(&self) -> bool {
        self.ivars().closing_press.take().is_some_and(MousePress::is_going_on)
    }

    fn press(&self) -> Press {
        let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
        // Whatever happened last stays the current event, in any window.
        let Some(event) = event.filter(|event| self.is_about_item(event)) else { return Press::Spoken };
        let is_control_click = event.modifierFlags().contains(NSEventModifierFlags::Control);
        match event.r#type() {
            NSEventType::RightMouseDown | NSEventType::RightMouseUp => Press::Secondary,
            NSEventType::LeftMouseDown | NSEventType::LeftMouseUp if is_control_click => Press::Secondary,
            NSEventType::LeftMouseDown | NSEventType::LeftMouseUp => Press::Primary,
            _ => Press::Spoken,
        }
    }

    fn is_about_item(&self, event: &NSEvent) -> bool {
        let button = self.item().button(self.mtm());
        button.and_then(|button| button.window()).is_some_and(|window| window.windowNumber() == event.windowNumber())
    }

    fn has_sessions(&self) -> bool {
        self.item().respondsToSelector(sel!(setExpandedInterfaceDelegate:))
    }

    fn session(&self) -> Option<Retained<AnyObject>> {
        // SAFETY: the item has such a property if it has sessions at all. It is an object or nil.
        if self.has_sessions() { unsafe { msg_send![self.item(), expandedInterfaceSession] } } else { None }
    }

    fn item(&self) -> &NSStatusItem {
        &self.ivars().item
    }
}
