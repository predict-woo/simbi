//! Where the user allows what they denied before.

use gpui_kit::component::button::Button;

/// A page of the Mac's own settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSettings {
    Microphone,
    SystemAudio,
}

impl SystemSettings {
    fn url(self) -> &'static str {
        match self {
            Self::Microphone => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
            Self::SystemAudio => "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture",
        }
    }

    pub fn button(self) -> Button {
        Button::new(("system-settings", self as usize))
            .label("Open System Settings")
            .on_click(move |_, _, cx| cx.open_url(self.url()))
    }
}
