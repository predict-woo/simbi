//! The strip below the list of notes: a recording that goes on elsewhere, a new version, Codex
//! and the settings.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div,
};
use simbi_codex::SetupState;
use simbi_core::NoteFolder;
use simbi_core::updates::UpdateNotice;

use super::account::AccountPanel;
use crate::app::Simbi;
use crate::jobs::NoteJobs;
use crate::menus::ShowSettings;
use crate::ui::{OpensPopup as _, icon_button};
use crate::updates::Updates;

pub struct Footer {
    /// Exists while the panel is open.
    account: Option<Entity<AccountPanel>>,
    _subscriptions: [Subscription; 4],
}

impl Footer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let Simbi { codex, updates, library, jobs, .. } = Simbi::global(cx).clone();
        let subscriptions = [
            cx.observe(&codex, |_, _, cx| cx.notify()),
            cx.observe(&updates, |_, _, cx| cx.notify()),
            cx.observe(&library, |_, _, cx| cx.notify()),
            cx.observe(&jobs, |_, _, cx| cx.notify()),
        ];
        Self { account: None, _subscriptions: subscriptions }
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
                    .trigger(button(theme.success, "Codex").opens_popup())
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

/// Leads back to a note that is being recorded while another one is open.
fn render_recordings(cx: &App) -> Vec<AnyElement> {
    let Simbi { library, jobs, .. } = Simbi::global(cx).clone();
    let open = library.read(cx).open_path();
    let elsewhere = jobs.read(cx).recorded(cx).map(NoteJobs::note).filter(|note| Some(note.path()) != open);
    let button = |(index, note): (usize, &NoteFolder)| {
        let (library, path) = (library.clone(), note.path().to_owned());
        let dot = div().flex_shrink_0().size_1p5().rounded_full().bg(cx.theme().danger);
        let name = div().truncate().child(note.name().to_string());
        Button::new(("recording", index))
            .ghost()
            .small()
            .max_w_full()
            .child(h_flex().min_w_0().gap_2().child(dot).child(name))
            .accessibility_label(format!("Go to {}, which is being recorded", note.name()))
            .tooltip("Go to the note that is being recorded")
            .on_click(move |_, _, cx| library.update(cx, |library, cx| library.open(&path, cx)))
            .into_any_element()
    };
    elsewhere.enumerate().map(button).collect()
}

/// The only thing that ever asks the user to update.
fn render_update(cx: &App) -> Option<AnyElement> {
    let updates = Simbi::global(cx).updates.clone();
    let theme = cx.theme();
    let button = |label: String| {
        Button::new("update")
            .ghost()
            .small()
            .icon(Icon::new(IconName::CircleArrowDown).text_color(theme.primary))
            .label(label)
            .on_click(move |_, _, cx| updates.update(cx, Updates::check))
            .into_any_element()
    };
    match Simbi::global(cx).updates.read(cx).notice() {
        UpdateNotice::Hidden => None,
        UpdateNotice::Available { version } => Some(button(format!("Update to {version}"))),
        UpdateNotice::ReadyToInstall { version } => Some(button(format!("Restart to update to {version}"))),
        // Nothing to click by mistake during a meeting.
        UpdateNotice::WaitingForRecording { version } => {
            let text = format!("Simbi {version} installs after this recording");
            Some(div().px_2().text_xs().text_color(theme.muted_foreground).child(text).into_any_element())
        }
    }
}

impl Render for Footer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = icon_button("settings", IconName::Settings, "Settings")
            .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowSettings), cx));
        v_flex()
            .flex_shrink_0()
            .p_2()
            .gap_1()
            .children(render_recordings(cx).into_iter().chain(render_update(cx)).map(|item| h_flex().child(item)))
            .child(h_flex().justify_between().child(self.render_codex(cx)).child(settings))
    }
}
