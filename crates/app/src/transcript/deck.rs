//! The controls under the transcript: recording, importing and playing.

use std::collections::VecDeque;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, relative, text,
};
use simbi_codex::FixerStatus;
use simbi_core::transcript::{citation, speaker};
use simbi_core::{NoteFolder, NoteState};
use simbi_recording::import::ImportStage;
use simbi_recording::models::ModelStatus;
use simbi_recording::recording::RecordingStatus;

use super::player::Player;
use super::{PLAYER, Transcript, turn_to_recording};
use crate::app::Simbi;
use crate::jobs::{Importer, NoteJobs, Recorder, RecorderState};
use crate::settings::SourcesButton;
use crate::ui::{SpeakerName, icon_button, tabular_digits};
use crate::windows::{ShownThread, show_inspector, show_thread};

/// How many levels the meter shows. There are ten a second.
const LEVELS: usize = 20;

pub struct Deck {
    transcript: Entity<Transcript>,
    recorder: Entity<Recorder>,
    importer: Entity<Importer>,
    jobs: Entity<NoteJobs>,
    player: Entity<Player>,
    scrubber: Entity<SliderState>,
    /// Where the user holds the scrubber right now.
    scrubbing: Option<Duration>,
    /// How loud the last seconds were, the newest at the end.
    levels: VecDeque<f32>,
    _subscriptions: Vec<Subscription>,
    /// Replaced together with the jobs.
    _jobs_subscriptions: [Subscription; 3],
}

impl Deck {
    pub fn new(
        transcript: Entity<Transcript>,
        jobs: Entity<NoteJobs>,
        player: Entity<Player>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scrubber = cx.new(|_| SliderState::new().min(0.).max(1.).step(0.1));
        let Simbi { settings, sound, .. } = Simbi::global(cx).clone();
        let subscriptions = vec![
            cx.observe_in(&player, window, |this, _, window, cx| this.player_changed(window, cx)),
            cx.subscribe(&scrubber, |this, _, event, cx| this.scrub(event, cx)),
            cx.observe(&settings, |_, _, cx| cx.notify()),
            cx.observe(&sound.microphones, |_, _, cx| cx.notify()),
        ];
        let jobs_subscriptions = Self::follow_jobs(&jobs, cx);
        let (recorder, importer) = (jobs.read(cx).recorder().clone(), jobs.read(cx).importer().clone());
        Self {
            transcript,
            recorder,
            importer,
            jobs,
            player,
            scrubber,
            scrubbing: None,
            levels: VecDeque::new(),
            _subscriptions: subscriptions,
            _jobs_subscriptions: jobs_subscriptions,
        }
    }

    pub fn set_jobs(&mut self, jobs: Entity<NoteJobs>, cx: &mut Context<Self>) {
        self._jobs_subscriptions = Self::follow_jobs(&jobs, cx);
        (self.recorder, self.importer) = (jobs.read(cx).recorder().clone(), jobs.read(cx).importer().clone());
        self.jobs = jobs;
        cx.notify();
    }

    fn follow_jobs(jobs: &Entity<NoteJobs>, cx: &mut Context<Self>) -> [Subscription; 3] {
        let jobs = jobs.read(cx);
        let (recorder, importer, transcriber) =
            (jobs.recorder().clone(), jobs.importer().clone(), jobs.transcriber().clone());
        [
            cx.observe(&recorder, |this, recorder, cx| {
                match recorder.read(cx).status() {
                    Some(status) => {
                        this.levels.push_back(status.level);
                        let excess = this.levels.len().saturating_sub(LEVELS);
                        this.levels.drain(..excess);
                    }
                    None => this.levels.clear(),
                }
                cx.notify();
            }),
            cx.observe(&importer, |_, _, cx| cx.notify()),
            cx.observe(&transcriber, |_, _, cx| cx.notify()),
        ]
    }

    fn player_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let player = self.player.read(cx);
        let (position, duration) = (player.position().as_secs_f32(), player.duration());
        if self.scrubbing.is_none() {
            self.scrubber.update(cx, |scrubber, cx| {
                scrubber.set_max(duration.map_or(1., |duration| duration.as_secs_f32().max(0.1)), window, cx);
                scrubber.set_value(position, window, cx);
            });
        }
        cx.notify();
    }

    fn scrub(&mut self, event: &SliderEvent, cx: &mut Context<Self>) {
        match event {
            SliderEvent::Change(value) => self.scrubbing = Some(Duration::from_secs_f32(value.end().max(0.))),
            SliderEvent::Release(value) => {
                self.scrubbing = None;
                let position = Duration::from_secs_f32(value.end().max(0.));
                self.player.update(cx, |player, cx| player.seek(position, cx));
            }
        }
        cx.notify();
    }
}

/// Drawing.
impl Deck {
    fn render_player(&self, cx: &Context<Self>) -> impl IntoElement {
        let player = self.player.read(cx);
        let (icon, name) =
            if player.is_playing() { (IconName::Pause, "Pause") } else { (IconName::Play, "Play the recording") };
        let position = self.scrubbing.unwrap_or(player.position());
        h_flex()
            .key_context(PLAYER)
            .capture_any_mouse_down(|_, window, cx| turn_to_recording(window, cx))
            .gap_2()
            .child(
                icon_button("play", icon, name)
                    .on_click(cx.listener(|this, _, _, cx| this.player.update(cx, Player::toggle))),
            )
            .child(time(position))
            .child(
                // The thumb hangs over at both ends.
                div().flex_1().px_1p5().child(
                    Slider::new(&self.scrubber)
                        .disabled(player.duration().is_none())
                        .accessibility_label("Position in the recording"),
                ),
            )
            .children(player.duration().map(|duration| time(duration).text_color(cx.theme().muted_foreground)))
    }

    fn render_recorder(&self, cx: &Context<Self>) -> AnyElement {
        let recorder = self.recorder.read(cx);
        match recorder.state() {
            RecorderState::Preparing { models, .. } => working(preparation(models))
                .child(
                    Button::new("cancel-recording")
                        .ghost()
                        .small()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| this.recorder.update(cx, Recorder::stop))),
                )
                .into_any_element(),
            RecorderState::Recording(_) => self.render_recording(recorder.status(), cx),
            RecorderState::Stopping => working("Saving the recording…").into_any_element(),
            RecorderState::Idle | RecorderState::Failed(_) => {
                let label = if self.player.read(cx).has_audio() { "Continue recording" } else { "Record" };
                let dot = div().size_2p5().rounded_full().bg(cx.theme().danger);
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("record")
                            .outline()
                            .small()
                            .child(h_flex().gap_2().child(dot).child(label))
                            .accessibility_label(label)
                            .on_click(cx.listener(|this, _, _, cx| this.recorder.update(cx, Recorder::start))),
                    )
                    .child(div().flex_1().min_w_0().children(self.render_backlog(cx)))
                    .child(SourcesButton)
                    .into_any_element()
            }
        }
    }

    /// Words that are still on their way, from this recording or an earlier one.
    fn render_backlog(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let status = self.jobs.read(cx).transcriber().read(cx).status();
        let left = status.waiting + status.uploading;
        (left > 0).then(|| {
            let text =
                if status.hold.is_some() { format!("{left} waiting") } else { format!("Transcribing, {left} left") };
            div().truncate().text_xs().text_color(cx.theme().muted_foreground).child(text!(text)).into_any_element()
        })
    }

    fn render_recording(&self, status: Option<&RecordingStatus>, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let elapsed = status.map(|status| status.elapsed).unwrap_or_default();
        let talking = status.and_then(|status| status.speaker).map(|slot| {
            let name = SharedString::from(speaker::label(slot));
            let slot = self.transcript.read(cx).content().slot_of(&name);
            SpeakerName::new(name, slot)
        });
        let bar = |level: &f32| {
            // Speech is far quieter than the loudest sound there is.
            let height = level.sqrt().clamp(0.1, 1.);
            div().w_0p5().h(relative(height)).rounded_full().bg(theme.danger.opacity(0.75))
        };
        let is_checking = self.recorder.read(cx).fixer_status() != FixerStatus::Off;
        let note = self.jobs.read(cx).note().clone();
        let inspector = icon_button("inspector", IconName::ChartNoAxesGantt, "Pipeline inspector").on_click({
            let note = note.clone();
            move |_, _, cx| show_inspector(&note, cx)
        });
        h_flex()
            .gap_2()
            .child(
                Button::new("stop")
                    .danger()
                    .small()
                    .icon(Icon::new(IconName::Square))
                    .label("Stop")
                    .on_click(cx.listener(|this, _, _, cx| this.recorder.update(cx, Recorder::stop))),
            )
            .child(time(elapsed).text_sm().font_weight(FontWeight::MEDIUM))
            .child(h_flex().h_4().gap_px().children(self.levels.iter().map(bar)))
            .child(div().flex_1().min_w_0().children(talking))
            .child(h_flex().children(is_checking.then(|| fixer_button(note))).child(inspector))
            .into_any_element()
    }

    fn render_import(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let import = self.importer.read(cx).current()?;
        let step = import_step(&import.stage);
        let theme = cx.theme();
        Some(
            v_flex()
                .gap_1p5()
                .text_sm()
                .child(
                    h_flex()
                        .gap_2()
                        .child(Spinner::new().small())
                        .child(div().flex_1().min_w_0().truncate().child(import.file.to_string()))
                        .when(matches!(import.stage, ImportStage::Fixing), |row| {
                            row.child(fixer_button(self.jobs.read(cx).note().clone()))
                        }),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child(text!(step.text)))
                .children(step.fraction.map(|fraction| Progress::new("import").value(fraction * 100.).h_1()))
                .into_any_element(),
        )
    }
}

impl Render for Deck {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_recording = matches!(self.recorder.read(cx).state(), RecorderState::Recording(_));
        let theme = cx.theme();
        let edge = if is_recording { theme.danger.opacity(0.5) } else { theme.border };
        let (surface, radius) = (theme.background, theme.radius_lg);
        let can_play = self.player.read(cx).is_available();
        let import = self.render_import(cx);
        // An import waits for a recording to end, which someone has to be able to do.
        let can_record = import.is_none() || self.recorder.read(cx).is_active();
        v_flex()
            .flex_shrink_0()
            .p_2()
            .gap_2()
            .rounded(radius)
            .border_1()
            .border_color(edge)
            .bg(surface)
            .when(can_play, |deck| deck.child(self.render_player(cx)))
            .children(import)
            .when(can_record, |deck| deck.child(self.render_recorder(cx)))
    }
}

/// Leads to the Codex thread that checks the note's transcript.
fn fixer_button(note: NoteFolder) -> Button {
    icon_button("fixer", IconName::Sparkles, "Watch Codex check the transcript").on_click(move |_, _, cx| {
        let Some(fixer) = NoteState::current(&note).fixer else { return };
        let title = format!("Checking the transcript of {}", note.name()).into();
        show_thread(ShownThread { id: fixer.id, title, note: note.clone(), is_one_off: false }, cx);
    })
}

/// A position in the recording.
fn time(position: Duration) -> Div {
    div().flex_shrink_0().font_features(tabular_digits()).text_xs().child(citation::render(position))
}

fn working(text: impl Into<SharedString>) -> Div {
    h_flex().gap_2().text_sm().child(Spinner::new().small()).child(div().flex_1().min_w_0().child(text!(text)))
}

fn preparation(models: &ModelStatus) -> String {
    match models {
        // The first time only, and after an update of macOS.
        ModelStatus::Preparing { fraction, .. } => {
            format!("Getting the speaker model ready ({:.0}%). Recording starts by itself.", fraction * 100.)
        }
        ModelStatus::Idle | ModelStatus::Ready | ModelStatus::Failed(_) => "Getting ready…".into(),
    }
}

struct ImportStep {
    text: String,
    fraction: Option<f32>,
}

fn import_step(stage: &ImportStage) -> ImportStep {
    let step = |text: String| ImportStep { text, fraction: None };
    match stage {
        ImportStage::Waiting => step("Waiting for the recording to end".into()),
        ImportStage::Analyzing { decoded } if decoded.is_zero() => step("Getting ready…".into()),
        ImportStage::Analyzing { decoded } => step(format!("Reading the audio, {} so far", citation::render(*decoded))),
        ImportStage::IdentifyingSpeakers => step("Telling the speakers apart".into()),
        ImportStage::Transcribing { done, total, hold } => ImportStep {
            text: if hold.is_some() {
                "Waiting for ChatGPT".into()
            } else {
                format!("Transcribing, {done} of {total}")
            },
            fraction: Some(*done as f32 / (*total).max(1) as f32),
        },
        ImportStage::Fixing => step("Checking the transcript".into()),
        ImportStage::Finished | ImportStage::Failed(_) => step(String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_says_how_far_it_is() {
        let step = import_step(&ImportStage::Transcribing { done: 3, total: 12, hold: None });
        assert_eq!((step.text.as_str(), step.fraction), ("Transcribing, 3 of 12", Some(0.25)));
        assert_eq!(import_step(&ImportStage::Transcribing { done: 0, total: 0, hold: None }).fraction, Some(0.));
    }
}
