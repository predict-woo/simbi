//! A strip that says what is wrong and what helps.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};

use super::icon_button;

/// The one way a pane shows that something doesn't work as it should.
#[derive(IntoElement)]
pub struct Banner {
    icon: IconName,
    message: SharedString,
    actions: Vec<Button>,
    dismiss: Option<Button>,
}

impl Banner {
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self { icon: IconName::TriangleAlert, message: message.into(), actions: Vec::new(), dismiss: None }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = icon;
        self
    }

    pub fn action(mut self, button: Button) -> Self {
        self.actions.push(button);
        self
    }

    /// Lets the user put the message away, when nothing else would.
    pub fn on_dismiss(mut self, dismiss: impl Fn(&mut App) + 'static) -> Self {
        self.dismiss = Some(icon_button("dismiss", IconName::X, "Dismiss").on_click(move |_, _, cx| dismiss(cx)));
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .id(ElementId::Name(self.message.clone()))
            .role(Role::Alert)
            .aria_label(self.message.clone())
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
            .child(div().pt(rems(0.15)).child(Icon::new(self.icon).small().text_color(theme.warning)))
            .child(
                // In a narrow column the buttons go below the message.
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_2()
                    .child(div().flex_1().min_w(rems(14.)).child(self.message))
                    .children(self.actions.into_iter().map(|button| button.xsmall())),
            )
            .children(self.dismiss.map(|button| button.xsmall()))
    }
}
