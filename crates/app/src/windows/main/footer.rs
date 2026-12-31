//! The strip below the list of notes: Codex and the settings.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{
    Anchor, AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div,
};
use simbi_codex::SetupState;

use super::account::AccountPanel;
use crate::app::Simbi;
use crate::menus::ShowSettings;
use crate::ui::icon_button;

pub struct Footer {
    /// Exists while the panel is open.
    account: Option<Entity<AccountPanel>>,
    _subscription: Subscription,
}

impl Footer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let codex = Simbi::global(cx).codex.clone();
        Self { account: None, _subscription: cx.observe(&codex, |_, _, cx| cx.notify()) }
    }

    fn render_codex(&self, cx: &mut Context<Self>) -> AnyElement {
        let codex = Simbi::global(cx).codex.clone();
        let theme = cx.theme();
        let button = |color, label: &'static str| {
            let dot = div().size_1p5().rounded_full().bg(color);
            Button::new("codex")
                .ghost()
                .small()
                .accessibility_label(label)
                .child(h_flex().gap_2().child(dot).child(label))
        };
        let setup = codex.read(cx).setup();
        let (label, hint) = match setup {
            SetupState::Connected => {
                let account = self.account.clone();
                return Popover::new("account")
                    .anchor(Anchor::BottomLeft)
                    .trigger(button(theme.success, "Codex"))
                    .open(account.is_some())
                    .on_open_change(cx.listener(|this, is_open: &bool, _, cx| {
                        this.account = is_open.then(|| cx.new(AccountPanel::new));
                        cx.notify();
                    }))
                    .content(move |_, _, _| div().children(account.clone()))
                    .into_any_element();
            }
            SetupState::NotInstalled => ("Get ChatGPT", "Simbi uses the ChatGPT app to transcribe and to think"),
            SetupState::SignedOut => ("Sign in to ChatGPT", "Simbi connects by itself once you are signed in"),
        };
        button(theme.warning, label)
            .tooltip(hint)
            .on_click(move |_, _, cx| codex.read(cx).continue_setup(cx))
            .into_any_element()
    }
}

impl Render for Footer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = icon_button("settings", IconName::Settings, "Settings")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowSettings), cx));
        h_flex().flex_shrink_0().p_2().justify_between().child(self.render_codex(cx)).child(settings)
    }
}
