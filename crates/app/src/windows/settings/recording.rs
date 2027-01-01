//! What recordings listen to by default.

use gpui_kit::App;
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};

use crate::app::Simbi;
use crate::settings::{change, microphone_items, microphone_name};
use crate::ui::OpensPopup as _;

pub fn page(cx: &App) -> SettingPage {
    let settings = Simbi::global(cx).settings.read(cx).current();
    let microphone = SettingField::render(|_, _, cx| {
        let name = microphone_name(cx);
        Button::new("microphone")
            .outline()
            .small()
            .accessibility_label(format!("Microphone: {name}"))
            .label(name)
            .dropdown_caret(true)
            .opens_popup()
            .dropdown_menu(|menu, _, cx| microphone_items(menu, cx))
    });
    let system_audio = SettingField::switch(
        |cx| Simbi::global(cx).settings.read(cx).current().system_audio_enabled,
        |is_on, cx| change(cx, |settings| settings.system_audio_enabled = is_on),
    );
    SettingPage::new("Recording").icon(IconName::Mic).group(
        SettingGroup::new()
            .title("Sources")
            .item(SettingItem::new("Microphone", microphone).description("Your side of the conversation."))
            .item(
                SettingItem::new("Sound of this Mac", system_audio)
                    .description("The other side: calls, videos and meetings.")
                    // Something has to be recorded.
                    .disabled(!settings.mic_enabled),
            ),
    )
}
