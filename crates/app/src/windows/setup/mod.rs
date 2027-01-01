//! Setting Simbi up: a list of what it needs, to be done in any order.
//!
//! It is all there is until the user has chosen a notes folder. The Help menu opens it again
//! later, when the folder is a given.

mod permissions;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
    size, text,
};
use simbi_audio::Permission;
use simbi_codex::{SetupState, suggested_choice};
use simbi_core::onboarding::{self, Draft};
use simbi_core::{AgentRole, Home, ModelChoices, Settings};
use simbi_recording::models::{ModelStatus, PreparationStep};

use self::permissions::Permissions;
use super::{Shape, Subject, TAGLINE, frame, show, title_bar};
use crate::app::{Foundation, Simbi};
use crate::follow::follow;
use crate::ui::{Banner, SystemSettings, abbreviated, pick_folder};

const REPOSITORY: &str = "https://github.com/predict-woo/simbi";

pub fn show_setup(cx: &mut App) {
    let shape = Shape::new("Welcome to Simbi", size(px(620.), px(640.)), size(px(520.), px(600.)));
    show(Subject::Setup, shape, cx, |_, cx| cx.new(Setup::new));
}

struct Setup {
    foundation: Foundation,
    draft: Draft,
    /// The notes folder is chosen and in use. That can only be changed in the settings.
    is_done: bool,
    permissions: Entity<Permissions>,
    speech_models: ModelStatus,
    failure: Option<SharedString>,
    /// Asks for the plan of the user, to suggest models that go with it.
    suggesting: Option<Task<()>>,
    _following: Task<()>,
    _subscriptions: [Subscription; 2],
}

impl Setup {
    fn new(cx: &mut Context<Self>) -> Self {
        let foundation = Foundation::global(cx).clone();
        let is_preview = foundation.flags.preview.as_ref().is_some_and(|preview| preview.onboarding);
        let home = cx.try_global::<Simbi>().map(|simbi| simbi.home.clone());
        let is_done = home.is_some();
        let home = home.unwrap_or_else(|| Home::chosen(&foundation.defaults));

        let permissions = cx.new(|cx| Permissions::new(is_preview, cx));
        let status = foundation.sound.models.status();
        let speech_models = status.borrow().clone();
        let subscriptions = [
            cx.observe(&permissions, |_, _, cx| cx.notify()),
            cx.observe(&foundation.codex, |this, _, cx| {
                this.suggest_models(cx);
                cx.notify();
            }),
        ];
        let following = follow(
            status,
            |this: &mut Self, status, cx| {
                this.speech_models = status;
                cx.notify();
            },
            cx,
        );
        let mut setup = Self {
            foundation,
            draft: draft_for(&home),
            is_done,
            permissions,
            speech_models,
            failure: None,
            suggesting: None,
            _following: following,
            _subscriptions: subscriptions,
        };
        setup.suggest_models(cx);
        setup
    }

    /// Starts new users with the models that suit their plan. Whoever has used Simbi before
    /// keeps what they chose.
    fn suggest_models(&mut self, cx: &mut Context<Self>) {
        let is_wanted = !self.is_done && self.suggesting.is_none();
        if !is_wanted || !self.foundation.codex.read(cx).is_connected() {
            return;
        }
        let server = self.foundation.codex.read(cx).server().clone();
        self.suggesting = Some(cx.spawn(async move |this, cx| {
            let (account, models) = (server.account().await, server.models().await);
            let plan = account.ok().flatten().and_then(|account| account.plan_type);
            _ = this.update(cx, |this, _| {
                let has_settings = matches!(Settings::load(&Home::new(&this.draft.root)), Ok(Some(_)));
                if let Some(choice) = suggested_choice(plan.as_deref(), &models).filter(|_| !has_settings) {
                    AgentRole::ALL.into_iter().for_each(|role| this.draft.models[role] = choice.clone());
                }
            });
        }));
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        pick_folder(window, cx, move |folder, _, cx| {
            _ = this.update(cx, |this, cx| {
                let suggested = this.draft.models.clone();
                this.draft = draft_for(&Home::new(folder));
                if this.draft.models == ModelChoices::default() {
                    this.draft.models = suggested;
                }
                cx.notify();
            });
        });
    }

    /// Starts Simbi with the chosen folder, and leaves the rest for later.
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_preview = self.foundation.flags.preview.as_ref().is_some_and(|preview| preview.onboarding);
        if self.is_done || is_preview {
            window.remove_window();
            return;
        }
        match self.draft.apply(&self.foundation.defaults) {
            Ok(home) => {
                onboarding::mark_completed(&self.foundation.defaults);
                let foundation = self.foundation.clone();
                cx.defer(move |cx| super::start(foundation, home, cx));
                window.remove_window();
            }
            Err(error) => {
                tracing::error!("the notes folder can't be set up: {error}");
                self.failure = Some("Simbi can't write to this folder. Choose another one.".into());
                cx.notify();
            }
        }
    }

    fn is_everything_ready(&self, cx: &App) -> bool {
        let permissions = self.permissions.read(cx);
        permissions.microphone == Permission::Granted
            && permissions.system_audio == Permission::Granted
            && self.foundation.codex.read(cx).is_connected()
            && self.speech_models == ModelStatus::Ready
    }
}

/// A folder that Simbi has used before brings its choices along.
fn draft_for(home: &Home) -> Draft {
    let settings = Settings::load(home).ok().flatten();
    Draft { root: home.root().to_owned(), models: settings.map(|settings| settings.models).unwrap_or_default() }
}

/// One thing Simbi needs, and what the user can do about it.
struct Step {
    icon: IconName,
    title: &'static str,
    text: SharedString,
    status: Status,
}

enum Status {
    Done,
    Open(Box<Button>),
    /// From 0 to 100.
    Underway(f32),
}

/// Drawing.
impl Setup {
    fn folder_step(&self, cx: &mut Context<Self>) -> Step {
        let folder = abbreviated(&self.draft.root);
        let (text, status) = if self.is_done {
            (format!("Your notes are plain files in {folder}. The settings can change that."), Status::Done)
        } else {
            let change = Button::new("folder")
                .label("Change…")
                .on_click(cx.listener(|this, _, window, cx| this.choose_folder(window, cx)));
            (format!("Your notes are plain files in {folder}."), Status::Open(change.into()))
        };
        Step { icon: IconName::Folder, title: "Notes folder", text: text.into(), status }
    }

    fn microphone_step(&self, cx: &App) -> Step {
        let permissions = self.permissions.clone();
        let allow = Button::new("microphone")
            .label("Allow…")
            .on_click(move |_, _, cx| permissions.update(cx, Permissions::ask_for_microphone));
        Step {
            icon: IconName::Mic,
            title: "Microphone",
            text: "Hears your side of the conversation.".into(),
            status: permission_status(self.permissions.read(cx).microphone, allow, SystemSettings::Microphone),
        }
    }

    fn system_audio_step(&self, cx: &App) -> Step {
        let permissions = self.permissions.clone();
        let allow = Button::new("system-audio")
            .label("Allow…")
            .on_click(move |_, _, cx| permissions.update(cx, Permissions::ask_for_system_audio));
        Step {
            icon: IconName::Volume2,
            title: "Sound of this Mac",
            text: "Hears the other side: calls, videos and meetings.".into(),
            status: permission_status(self.permissions.read(cx).system_audio, allow, SystemSettings::SystemAudio),
        }
    }

    fn codex_step(&self, cx: &App) -> Step {
        let codex = self.foundation.codex.clone();
        let button = |label: &'static str| {
            let codex = codex.clone();
            let button = Button::new("codex").label(label).on_click(move |_, _, cx| codex.read(cx).continue_setup(cx));
            Status::Open(button.into())
        };
        let (text, status) = match codex.read(cx).setup() {
            SetupState::NotInstalled => {
                ("Simbi transcribes and thinks through the ChatGPT app.", button("Get ChatGPT"))
            }
            SetupState::SignedOut => ("Sign in there, and Simbi connects by itself.", button("Open ChatGPT")),
            SetupState::Connected => ("Simbi transcribes and thinks through the ChatGPT app.", Status::Done),
        };
        Step { icon: IconName::Sparkles, title: "ChatGPT", text: text.into(), status }
    }

    fn speech_model_step(&self) -> Step {
        let text = "Tells voices apart, on this Mac. It is downloaded once.";
        let (text, status) = match &self.speech_models {
            ModelStatus::Ready => (text.to_owned(), Status::Done),
            ModelStatus::Idle => (text.to_owned(), Status::Underway(0.)),
            ModelStatus::Preparing { fraction, step } => {
                let text = match step {
                    PreparationStep::Optimizing => "macOS is preparing it for this Mac, once.",
                    PreparationStep::Starting | PreparationStep::Downloading => text,
                };
                (text.to_owned(), Status::Underway(*fraction as f32 * 100.))
            }
            ModelStatus::Failed(error) => {
                let models = self.foundation.sound.models.clone();
                let retry = Button::new("model").label("Try again").on_click(move |_, _, _| models.warm_up());
                (error.to_string(), Status::Open(retry.into()))
            }
        };
        Step { icon: IconName::AudioLines, title: "Speaker model", text: text.into(), status }
    }
}

fn permission_status(permission: Permission, allow: Button, settings: SystemSettings) -> Status {
    match permission {
        Permission::Granted => Status::Done,
        Permission::Undecided => Status::Open(allow.into()),
        Permission::Denied => Status::Open(settings.button().into()),
    }
}

fn render_step(step: Step, is_last: bool, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let status = match step.status {
        Status::Done => Icon::new(IconName::Check).text_color(theme.success).into_any_element(),
        Status::Open(button) => (*button).outline().small().into_any_element(),
        Status::Underway(percent) => {
            div().w_24().child(Progress::new("progress").h_1().loading(percent == 0.).value(percent)).into_any_element()
        }
    };
    h_flex()
        .id(step.title)
        .role(Role::Group)
        .aria_label(format!("{}. {}", step.title, step.text))
        .px_4()
        .py_3()
        .gap_3()
        .when(!is_last, |row| row.border_b_1().border_color(theme.border))
        .child(Icon::new(step.icon).text_color(theme.muted_foreground))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(step.title))
                .child(div().text_sm().text_color(theme.muted_foreground).child(step.text)),
        )
        .child(div().flex_shrink_0().child(status))
}

impl Render for Setup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let steps = [
            self.folder_step(cx),
            self.microphone_step(cx),
            self.system_audio_step(cx),
            self.codex_step(cx),
            self.speech_model_step(),
        ];
        let is_ready = self.is_everything_ready(cx);
        let finish = Button::new("finish")
            .map(|button| if is_ready || self.is_done { button.primary() } else { button.outline() })
            .label(match (self.is_done, is_ready) {
                (true, _) => "Done",
                (false, true) => "Start",
                (false, false) => "Do the rest later",
            })
            .on_click(cx.listener(|this, _, window, cx| this.finish(window, cx)));
        let star = Button::new("star")
            .ghost()
            .small()
            .icon(Icon::new(IconName::Star))
            .label("Star Simbi on GitHub")
            .on_click(|_, _, cx| cx.open_url(REPOSITORY));

        let last = steps.len() - 1;
        let rows: Vec<_> = steps
            .into_iter()
            .enumerate()
            .map(|(index, step)| render_step(step, index == last, cx).into_any_element())
            .collect();
        let frame = frame("setup", window, cx);
        let theme = cx.theme();
        let list =
            v_flex().rounded(theme.radius_lg).border_1().border_color(theme.border).bg(theme.background).children(rows);
        frame.child(title_bar("", cx)).child(
            v_flex()
                .flex_1()
                .px_8()
                .pb_6()
                .gap_6()
                .child(
                    v_flex()
                        .items_center()
                        .gap_1()
                        .pt_2()
                        .child(div().text_2xl().font_weight(FontWeight::BOLD).child(text!("Welcome to Simbi")))
                        .child(div().text_color(theme.muted_foreground).child(text!(TAGLINE))),
                )
                .child(list)
                .children(self.failure.clone().map(Banner::new))
                .child(div().flex_1())
                .child(h_flex().justify_between().child(star).child(finish)),
        )
    }
}
