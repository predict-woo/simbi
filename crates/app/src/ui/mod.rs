//! What the screens share. Nothing here knows about notes.

mod banner;
mod folder;
mod speaker;
mod system_settings;

pub use banner::Banner;
pub use folder::{abbreviated, pick_folder};
pub use speaker::SpeakerName;
pub use system_settings::SystemSettings;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{ElementId, SharedString};

/// A button of a toolbar: only an icon, with its name as the tooltip.
pub fn icon_button(id: impl Into<ElementId>, icon: IconName, name: impl Into<SharedString>) -> Button {
    let name = name.into();
    Button::new(id).ghost().small().icon(Icon::new(icon)).accessibility_label(name.clone()).tooltip(name)
}
