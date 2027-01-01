//! What the screens share. Nothing here knows about notes.

mod app_icon;
mod banner;
mod fade;
mod finder;
mod folder;
mod heights;
mod popup;
mod speaker;
mod system_settings;

pub use app_icon::app_icon;
pub use banner::Banner;
pub use fade::{FADE_REACH, edge_fades};
pub use finder::reveal_in_finder;
pub use folder::{abbreviated, pick_folder};
pub use heights::AssumedHeights;
pub use popup::{OpensPopup, choice_menu};
pub use speaker::SpeakerName;
pub use system_settings::SystemSettings;

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{ElementId, FontFeatures, Rems, SharedString, rems};

/// The space at the right of rows that fill their width, which the scroll bar has to itself.
pub const SCROLL_BAR_GUTTER: Rems = rems(0.875);

/// A button of a toolbar: only an icon, with its name as the tooltip.
pub fn icon_button(id: impl Into<ElementId>, icon: IconName, name: impl Into<SharedString>) -> Button {
    let name = name.into();
    Button::new(id).ghost().small().icon(Icon::new(icon)).accessibility_label(name.clone()).tooltip(name)
}

/// Digits of equal width, for numbers that change: nothing next to them moves.
pub fn tabular_digits() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}
