//! What recordings listen to by default, and when to offer one.

use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::{App, SharedString};
use simbi_core::Settings;
use simbi_meetings::App as MeetingApp;

use super::switch;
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
    let system_audio = switch(|settings| &mut settings.system_audio_enabled);
    let sources = SettingGroup::new()
        .title("Sources")
        .item(SettingItem::new("Microphone", microphone).description("Your side of the conversation."))
        .item(
            SettingItem::new("Sound of this Mac", system_audio)
                .description("The other side: calls, videos and meetings.")
                // Something has to be recorded.
                .disabled(!settings.mic_enabled),
        );
    SettingPage::new("Recording").icon(IconName::Mic).group(sources).group(meetings(settings))
}

fn meetings(settings: &Settings) -> SettingGroup {
    let offer = SettingItem::new("Offer to record meetings", switch(|settings| &mut settings.meeting_alerts_enabled))
        .description(
            "A banner asks when another app starts to use the microphone. Nothing is recorded until you say so.",
        );
    let ignored = settings.ignored_meeting_apps.iter().map(|id| {
        let app = MeetingApp::with_id(id);
        SettingItem::new(app.name.clone(), ask_again(app)).description("Simbi doesn't ask about this app.")
    });
    SettingGroup::new().title("Meetings").item(offer).items(ignored)
}

fn ask_again(app: MeetingApp) -> SettingField<SharedString> {
    SettingField::render(move |_, _, _| {
        let id = app.id.clone();
        Button::new(SharedString::from(id.clone()))
            .outline()
            .small()
            .label("Ask again")
            .accessibility_label(format!("Ask again about {}", app.name))
            .on_click(move |_, _, cx| change(cx, |settings| settings.ignored_meeting_apps.retain(|known| *known != id)))
    })
}
