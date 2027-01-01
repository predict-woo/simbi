//! What shows and controls a running recording, under the transcript and in the menu bar's panel.

use std::collections::VecDeque;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _, h_flex};
use gpui_kit::{App, Div, Entity, IntoElement, ParentElement as _, SharedString, Styled as _, div, relative, text};
use simbi_core::transcript::{citation, speaker};
use simbi_recording::models::ModelStatus;
use simbi_recording::recording::RecordingStatus;

use super::Transcript;
use crate::jobs::Recorder;
use crate::ui::{SpeakerName, icon_button, tabular_digits};

/// How many levels the meter shows. There are ten a second.
const LEVELS: usize = 20;

/// How loud the last seconds were, the newest at the end.
#[derive(Default)]
pub struct LevelMeter(VecDeque<f32>);

impl LevelMeter {
    /// Has to be told whenever the recording reports something.
    pub fn follow(&mut self, status: Option<&RecordingStatus>) {
        match status {
            Some(status) => {
                self.0.push_back(status.level);
                let excess = self.0.len().saturating_sub(LEVELS);
                self.0.drain(..excess);
            }
            None => self.0.clear(),
        }
    }

    pub fn render(&self, cx: &App) -> impl IntoElement + use<> {
        let color = cx.theme().danger.opacity(0.75);
        let bar = |level: &f32| {
            // Speech is far quieter than the loudest sound there is.
            let height = level.sqrt().clamp(0.1, 1.);
            div().w_0p5().h(relative(height)).rounded_full().bg(color)
        };
        h_flex().flex_shrink_0().h_4().gap_px().children(self.0.iter().map(bar))
    }
}

pub fn stop_button(recorder: &Entity<Recorder>) -> Button {
    let recorder = recorder.clone();
    Button::new("stop")
        .danger()
        .small()
        .icon(Icon::new(IconName::Square))
        .label("Stop")
        .on_click(move |_, _, cx| recorder.update(cx, Recorder::stop))
}

/// Leaves the microphone out of the recording for a while. `None` if it isn't recorded anyway.
pub fn mute_button(recorder: &Entity<Recorder>, cx: &App) -> Option<Button> {
    recorder.read(cx).status()?.microphone.as_ref()?;
    let is_muted = recorder.read(cx).is_muted();
    let (icon, name) =
        if is_muted { (IconName::MicOff, "Unmute the microphone") } else { (IconName::Mic, "Mute the microphone") };
    let recorder = recorder.clone();
    let button = icon_button("mute", icon, name).selected(is_muted);
    Some(button.on_click(move |_, _, cx| recorder.update(cx, Recorder::toggle_mute)))
}

/// Who seems to be talking right now, under the name that the transcript has for them.
pub fn talking(recorder: &Entity<Recorder>, transcript: &Entity<Transcript>, cx: &App) -> Option<SpeakerName> {
    let name = SharedString::from(speaker::label(recorder.read(cx).status()?.speaker?));
    let slot = transcript.read(cx).content().slot_of(&name);
    Some(SpeakerName::new(name, slot))
}

/// A position in the recording.
pub fn time(position: Duration) -> Div {
    div().flex_shrink_0().font_features(tabular_digits()).text_xs().child(citation::render(position))
}

/// Says what has to be waited for.
pub fn working(text: impl Into<SharedString>) -> Div {
    h_flex().gap_2().text_sm().child(Spinner::new().small()).child(div().flex_1().min_w_0().child(text!(text)))
}

/// What a recording that is about to start waits for.
pub fn preparation(models: &ModelStatus) -> String {
    match models {
        // The first time only, and after an update of macOS.
        ModelStatus::Preparing { fraction, .. } => {
            format!("Getting the speaker model ready ({:.0}%). Recording starts by itself.", fraction * 100.)
        }
        ModelStatus::Idle | ModelStatus::Ready | ModelStatus::Failed(_) => "Getting ready…".into(),
    }
}
