//! A strip that says what is wrong and what helps.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div};

/// The one way a pane shows that something doesn't work as it should.
#[derive(IntoElement)]
pub struct Banner {
    icon: IconName,
    message: SharedString,
    actions: Vec<Button>,
}

impl Banner {
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self { icon: IconName::TriangleAlert, message: message.into(), actions: Vec::new() }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = icon;
        self
    }

    pub fn action(mut self, button: Button) -> Self {
        self.actions.push(button);
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .w_full()
            .flex_shrink_0()
            .items_start()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .bg(theme.warning.opacity(0.12))
            .text_sm()
            // Level with the first line of the message.
            .child(div().pt(gpui_kit::rems(0.15)).child(Icon::new(self.icon).small().text_color(theme.warning)))
            .child(div().flex_1().min_w_0().child(self.message))
            .children(self.actions.into_iter().map(|button| button.xsmall()))
    }
}
