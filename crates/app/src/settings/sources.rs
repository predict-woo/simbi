//! Choosing what recordings listen to. At least one source always stays on.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{Anchor, App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window};
use simbi_audio::InputDevice;
use simbi_core::Settings;

use crate::app::Simbi;
use crate::ui::OpensPopup as _;

/// The user's choice of microphone, as `settings.json` stores it in two values.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MicrophoneChoice {
    Off,
    SystemDefault,
    Device(String),
}

impl MicrophoneChoice {
    fn of(settings: &Settings) -> Self {
        match &settings.mic_device_uid {
            _ if !settings.mic_enabled => Self::Off,
            None => Self::SystemDefault,
            Some(id) => Self::Device(id.clone()),
        }
    }

    fn save(self, cx: &mut App) {
        change(cx, |settings| match self {
            // The device is still there when the microphone is turned on again.
            Self::Off => settings.mic_enabled = false,
            Self::SystemDefault => (settings.mic_enabled, settings.mic_device_uid) = (true, None),
            Self::Device(id) => (settings.mic_enabled, settings.mic_device_uid) = (true, Some(id)),
        });
    }

    fn name(&self, connected: &[InputDevice]) -> String {
        match self {
            Self::Off => "Off".into(),
            Self::SystemDefault => "System default".into(),
            Self::Device(id) => match connected.iter().find(|device| device.id == *id) {
                Some(device) => device.name.clone(),
                None => "Your microphone (not connected)".into(),
            },
        }
    }
}

pub fn change(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    Simbi::global(cx).settings.clone().update(cx, |settings, cx| settings.update(change, cx));
}

/// The microphone that is chosen, by name.
pub fn microphone_name(cx: &App) -> String {
    let simbi = Simbi::global(cx);
    let connected = simbi.sound.microphones.read(cx).connected();
    MicrophoneChoice::of(simbi.settings.read(cx).current()).name(connected)
}

/// An item for every microphone, and one for none.
pub fn microphone_items(menu: PopupMenu, cx: &App) -> PopupMenu {
    let simbi = Simbi::global(cx);
    let settings = simbi.settings.read(cx).current();
    let connected = simbi.sound.microphones.read(cx).connected();
    let chosen = MicrophoneChoice::of(settings);

    let mut choices = vec![MicrophoneChoice::SystemDefault];
    choices.extend(connected.iter().map(|device| MicrophoneChoice::Device(device.id.clone())));
    // The user's choice shows even while it isn't connected.
    if !choices.contains(&chosen) && chosen != MicrophoneChoice::Off {
        choices.push(chosen.clone());
    }
    choices.push(MicrophoneChoice::Off);
    choices.into_iter().fold(menu, |menu, choice| {
        let item = PopupMenuItem::new(choice.name(connected))
            .checked(choice == chosen)
            .disabled(choice == MicrophoneChoice::Off && !settings.system_audio_enabled);
        menu.item(item.on_click(move |_, _, cx| choice.clone().save(cx)))
    })
}

/// A button with the microphone and the Mac's own sound, and the menu behind it.
#[derive(IntoElement)]
pub struct SourcesButton;

impl RenderOnce for SourcesButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let settings = Simbi::global(cx).settings.read(cx).current();
        let theme = cx.theme();
        let icon = |is_on: bool, on: IconName, off: IconName| {
            Icon::new(if is_on { on } else { off }).small().text_color(if is_on {
                theme.foreground
            } else {
                theme.muted_foreground.opacity(0.7)
            })
        };
        let summary = summary(settings, &microphone_name(cx));
        Button::new("sources")
            .ghost()
            .small()
            .accessibility_label(summary.clone())
            .tooltip(summary)
            .child(h_flex().gap_1p5().child(icon(settings.mic_enabled, IconName::Mic, IconName::MicOff)).child(icon(
                settings.system_audio_enabled,
                IconName::Volume2,
                IconName::VolumeX,
            )))
            .opens_popup()
            .dropdown_menu_with_anchor(Anchor::BottomRight, |menu, _, cx| {
                let settings = Simbi::global(cx).settings.read(cx).current();
                let (microphone, system_audio) = (settings.mic_enabled, settings.system_audio_enabled);
                microphone_items(menu.label("Microphone"), cx).separator().item(
                    PopupMenuItem::new("Sound of this Mac")
                        .checked(system_audio)
                        .disabled(!microphone)
                        .on_click(move |_, _, cx| change(cx, |settings| settings.system_audio_enabled = !system_audio)),
                )
            })
    }
}

/// Such as “Records System default and the sound of this Mac”.
fn summary(settings: &Settings, microphone: &str) -> String {
    let microphone = settings.mic_enabled.then(|| format!("the microphone ({microphone})"));
    let system_audio = settings.system_audio_enabled.then(|| "the sound of this Mac".to_owned());
    let sources: Vec<_> = [microphone, system_audio].into_iter().flatten().collect();
    format!("Records {}", sources.join(" and "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_what_is_on() {
        let mut settings = Settings::default();
        assert_eq!(
            summary(&settings, "System default"),
            "Records the microphone (System default) and the sound of this Mac"
        );
        settings.mic_enabled = false;
        assert_eq!(summary(&settings, "Off"), "Records the sound of this Mac");
    }

    #[test]
    fn a_microphone_that_is_not_connected_keeps_its_place() {
        let settings = Settings { mic_device_uid: Some("usb".into()), ..Settings::default() };
        let choice = MicrophoneChoice::of(&settings);
        assert_eq!(choice, MicrophoneChoice::Device("usb".into()));
        assert_eq!(choice.name(&[]), "Your microphone (not connected)");
        assert_eq!(choice.name(&[InputDevice { id: "usb".into(), name: "Podcast Mic".into() }]), "Podcast Mic");
    }
}
