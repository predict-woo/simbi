//! Who speaks: a dot and a name in the speaker's color.

use gpui_kit::component::h_flex;
use gpui_kit::{App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div};

use crate::theme::speaker_color;

#[derive(IntoElement)]
pub struct SpeakerName {
    name: SharedString,
    slot: usize,
}

impl SpeakerName {
    /// `slot` is the speaker's place on the color wheel.
    pub fn new(name: impl Into<SharedString>, slot: usize) -> Self {
        Self { name: name.into(), slot }
    }
}

impl RenderOnce for SpeakerName {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = speaker_color(self.slot, cx);
        h_flex()
            .gap_1p5()
            .min_w_0()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color)
            .child(div().flex_shrink_0().size_1p5().rounded_full().bg(color))
            .child(div().truncate().child(self.name))
    }
}
