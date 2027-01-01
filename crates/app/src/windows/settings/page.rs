//! What the pages of the settings are made of: groups of items, each with its control.

use gpui_kit::assets::IconName;
use gpui_kit::component::group_box::GroupBox;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, text,
};
use simbi_core::Settings;

use crate::app::Simbi;
use crate::settings::change;

pub struct Page {
    pub title: &'static str,
    pub icon: IconName,
    pub groups: Vec<Group>,
}

#[derive(IntoElement)]
pub struct Group {
    pub title: &'static str,
    description: Option<&'static str>,
    items: Vec<Item>,
}

impl Group {
    pub fn new(title: &'static str, items: impl IntoIterator<Item = Item>) -> Self {
        Self { title, description: None, items: items.into_iter().collect() }
    }

    pub fn description(mut self, description: impl Into<Option<&'static str>>) -> Self {
        self.description = description.into();
        self
    }
}

impl RenderOnce for Group {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let description = self.description.map(|text| div().text_sm().child(text!(text)));
        GroupBox::new()
            .id(self.title)
            .title(
                v_flex().gap_1().text_color(cx.theme().muted_foreground).child(text!(self.title)).children(description),
            )
            .children(self.items)
    }
}

/// A setting: what it is called at the left, and its control at the right.
#[derive(IntoElement)]
pub struct Item {
    title: SharedString,
    description: Option<SharedString>,
    is_disabled: bool,
    control: Control,
}

enum Control {
    Switch(fn(&mut Settings) -> &mut bool),
    Other(AnyElement),
}

impl Item {
    pub fn new(title: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self::with_control(title, Control::Other(control.into_any_element()))
    }

    /// One of the settings that are either on or off.
    pub fn switch(title: &'static str, value: fn(&mut Settings) -> &mut bool) -> Self {
        Self::with_control(title, Control::Switch(value))
    }

    fn with_control(title: impl Into<SharedString>, control: Control) -> Self {
        Self { title: title.into(), description: None, is_disabled: false, control }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Dims the item and its switch. Any other control looks after itself.
    pub fn disabled(mut self, is_disabled: bool) -> Self {
        self.is_disabled = is_disabled;
        self
    }
}

impl RenderOnce for Item {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { title, description, is_disabled, control } = self;
        let control = match control {
            Control::Switch(value) => Switch::new(title.clone())
                .accessibility_label(title.clone())
                .checked(*value(&mut Simbi::global(cx).settings.read(cx).current().clone()))
                .disabled(is_disabled)
                .on_click(move |is_on, _, cx| change(cx, |settings| *value(settings) = *is_on))
                .into_any_element(),
            Control::Other(control) => control,
        };
        let description =
            description.map(|description| div().text_color(cx.theme().muted_foreground).child(text!(description)));
        h_flex()
            .id(title.clone())
            .justify_between()
            .gap_3()
            .child(
                v_flex()
                    .flex_1()
                    .max_w_3_5()
                    .text_sm()
                    .when(is_disabled, |text| text.opacity(0.5))
                    .child(text!(title))
                    .children(description),
            )
            .child(control)
    }
}
