//! Buttons that show a list or a form.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::{App, IntoElement, SharedString};

pub trait OpensPopup {
    /// Lets a screen reader press the button, which GPUI allows only where a click does something. Popups open when the
    /// mouse goes down, and a press counts as that too.
    fn opens_popup(self) -> Self;
}

impl OpensPopup for Button {
    fn opens_popup(self) -> Self {
        self.on_click(|_, _, _| {})
    }
}

/// Shows on the button what is chosen, and the other choices behind it. The name is for screen readers.
pub fn choice_menu<T: Clone + PartialEq + 'static>(
    button: Button,
    name: impl Into<SharedString>,
    chosen: T,
    choices: Vec<T>,
    title: impl Fn(&T) -> SharedString + 'static,
    on_pick: impl Fn(T, &mut App) + 'static,
) -> impl IntoElement {
    let on_pick = Rc::new(on_pick);
    let (name, label) = (name.into(), title(&chosen));
    let button = button.accessibility_label(format!("{name}: {label}")).label(label).dropdown_caret(true);
    button.opens_popup().dropdown_menu(move |menu, _, _| {
        choices.iter().cloned().fold(menu.scrollable(true), |menu, choice| {
            let item = PopupMenuItem::new(title(&choice)).checked(choice == chosen);
            let on_pick = on_pick.clone();
            menu.item(item.on_click(move |_, _, cx| on_pick(choice.clone(), cx)))
        })
    })
}
