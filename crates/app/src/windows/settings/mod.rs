//! The settings. They are the controls for `settings.json`, which can also be edited by hand.

mod appearance;
mod codex;
mod general;
mod recording;
mod writing;

use gpui_kit::component::setting::{self, SettingField};
use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
    size,
};

use simbi_core::Settings;

use super::{Shape, Subject, frame, show, title_bar};
use crate::app::Simbi;
use crate::codex::Codex;
use crate::settings::change;
use crate::ui::Banner;

pub fn show_settings(cx: &mut App) {
    let shape = Shape::new("Settings", size(px(760.), px(600.)), size(px(620.), px(420.)));
    show(Subject::Settings, shape, cx, |_, cx| cx.new(SettingsWindow::new));
}

struct SettingsWindow {
    _subscriptions: [Subscription; 4],
}

impl SettingsWindow {
    fn new(cx: &mut Context<Self>) -> Self {
        let Simbi { settings, codex, sound, updates, .. } = Simbi::global(cx).clone();
        codex.update(cx, Codex::load_models);
        let subscriptions = [
            cx.observe(&settings, |_, _, cx| cx.notify()),
            cx.observe(&updates, |_, _, cx| cx.notify()),
            cx.observe(&sound.microphones, |_, _, cx| cx.notify()),
            cx.observe(&codex, |_, codex, cx| {
                // The user may have signed in just now.
                codex.update(cx, Codex::load_models);
                cx.notify();
            }),
        ];
        Self { _subscriptions: subscriptions }
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_unreadable = Simbi::global(cx).settings.read(cx).is_unreadable();
        let trouble = is_unreadable.then(|| {
            div().px_4().pb_2().child(Banner::new(
                "The file settings.json has a mistake in it, so changes here aren't saved. Correct it, or delete it to \
                 start over.",
            ))
        });
        let pages = setting::Settings::new("settings")
            .searchable(false)
            .sidebar_width(px(170.))
            .page(general::page(cx))
            .page(appearance::page())
            .page(writing::page())
            .page(recording::page(cx))
            .page(codex::page(cx));
        frame("settings", window, cx)
            .child(title_bar("Settings", cx))
            .children(trouble)
            .child(div().flex_1().min_h_0().child(pages))
    }
}

/// A switch for one of the settings that are either on or off.
fn switch(value: fn(&mut Settings) -> &mut bool) -> SettingField<bool> {
    SettingField::switch(
        move |cx| *value(&mut Simbi::global(cx).settings.read(cx).current().clone()),
        move |is_on, cx| change(cx, |settings| *value(settings) = is_on),
    )
}
