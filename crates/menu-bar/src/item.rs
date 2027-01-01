use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly as _, sel};
use objc2_app_kit::{
    NSAccessibility as _, NSCellImagePosition, NSEventMask, NSFont, NSFontWeightRegular, NSMenu, NSMenuItem,
    NSStatusBar, NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSNumber, NSString, ns_string};

use crate::Picture;
use crate::target::Target;

/// What the user does with the item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The entry at this place in the menu was chosen.
    Chosen(usize),
    /// The panel should open, as the item was clicked.
    PanelOpens,
    /// The panel should close, as the item was clicked again or the Mac has no place for it.
    PanelCloses,
}

/// A line of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Item(String),
    Separator,
}

/// Where the item is right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// The display's Core Graphics number.
    pub display: u32,
    /// The middle of the item's lower edge in points, counted from the display's top left corner.
    pub x: f64,
    pub y: f64,
}

/// An item in the menu bar. It is there until it is dropped.
///
/// A click opens its menu, or the panel while there is one. Then the secondary mouse button still
/// opens the menu.
pub struct StatusItem {
    item: Retained<NSStatusItem>,
    target: Retained<Target>,
    main_thread: MainThreadMarker,
}

impl StatusItem {
    /// Under its `name` the Mac remembers where the user has put it. `tell` is called on the main
    /// thread, in the middle of handling the click.
    pub fn new(name: &str, tell: impl Fn(Event) + 'static, main_thread: MainThreadMarker) -> Self {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        item.setAutosaveName(Some(&NSString::from_str(name)));
        let target = Target::new(item.clone(), tell, main_thread);
        let this = Self { item, target, main_thread };
        if let Some(button) = this.button() {
            // The digits of a running clock are of equal width, so that nothing next to it moves.
            let size = NSFont::menuBarFontOfSize(0.).pointSize();
            // SAFETY: a constant of AppKit.
            let weight = unsafe { NSFontWeightRegular };
            button.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(size, weight)));
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
            // SAFETY: the target has this method, and is dropped together with the button.
            unsafe {
                button.setTarget(Some(&this.target));
                button.setAction(Some(sel!(pressed:)));
            }
        }
        this
    }

    pub fn set_picture(&self, picture: &Picture) {
        if let Some(button) = self.button() {
            button.setImage(Some(picture.image()));
        }
    }

    /// The text next to the picture.
    pub fn set_text(&self, text: Option<&str>) {
        if let Some(button) = self.button() {
            button.setTitle(&NSString::from_str(text.unwrap_or_default()));
            button.setImagePosition(match text {
                Some(_) => NSCellImagePosition::ImageLeading,
                None => NSCellImagePosition::ImageOnly,
            });
        }
    }

    /// What a screen reader says instead of picture and text.
    pub fn describe(&self, description: &str) {
        if let Some(button) = self.button() {
            button.setAccessibilityLabel(Some(&NSString::from_str(description)));
        }
    }

    pub fn set_menu(&self, entries: &[Entry]) {
        let menu = NSMenu::new(self.main_thread);
        for (place, entry) in entries.iter().enumerate() {
            let item = match entry {
                Entry::Item(title) => self.menu_item(title, place),
                Entry::Separator => NSMenuItem::separatorItem(self.main_thread),
            };
            menu.addItem(&item);
        }
        self.target.set_menu(menu);
    }

    fn menu_item(&self, title: &str, place: usize) -> Retained<NSMenuItem> {
        let (title, no_key) = (NSString::from_str(title), ns_string!(""));
        let item = NSMenuItem::alloc(self.main_thread);
        // SAFETY: the target has this method.
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(item, &title, Some(sel!(chose:)), no_key) };
        let target: &AnyObject = &self.target;
        // SAFETY: as above. The item doesn't keep its target alive, and the menu is gone with it.
        unsafe { item.setTarget(Some(target)) };
        // No menu has more lines than that.
        item.setTag(place.try_into().unwrap_or(-1));
        item
    }

    /// Whether a click opens the panel instead of the menu.
    pub fn set_has_panel(&self, has_panel: bool) {
        self.target.set_has_panel(has_panel);
    }

    /// Has to be told when the panel is closed without [`Event::PanelCloses`].
    pub fn panel_closed(&self) {
        self.target.panel_closed();
    }

    /// `None` while the item is on no display.
    pub fn anchor(&self) -> Option<Anchor> {
        let window = self.button()?.window()?;
        let (item, screen) = (window.frame(), window.screen()?);
        let display = screen.deviceDescription().objectForKey(ns_string!("NSScreenNumber"))?;
        let screen = screen.frame();
        Some(Anchor {
            display: display.downcast::<NSNumber>().ok()?.unsignedIntValue(),
            x: item.origin.x + item.size.width / 2. - screen.origin.x,
            // The Mac counts from the bottom.
            y: screen.origin.y + screen.size.height - item.origin.y,
        })
    }

    fn button(&self) -> Option<Retained<NSStatusBarButton>> {
        self.item.button(self.main_thread)
    }
}

impl Drop for StatusItem {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}
