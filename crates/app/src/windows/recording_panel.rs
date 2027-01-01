//! The panel that grows out of the menu bar while a note is recorded. It shows what was said so far,
//! for a look at it from any other app, and controls the recording.

#[cfg(test)]
mod tests;

use gpui_kit::assets::IconName;
use gpui_kit::base::Root;
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, DisplayId, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Role, Size,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, div, point, px, size, text, transparent_black,
};
use simbi_core::NoteFolder;
use simbi_menu_bar::{Anchor, Look, Margin, Panel, SHRINKING};

use super::show_main;
use crate::app::Simbi;
use crate::jobs::{NoteJobs, Recorder, RecorderState};
use crate::menus::CloseWindow;
use crate::transcript::{
    LevelMeter, ListEvent, Transcript, TranscriptFile, TranscriptList, banners, mute_button, preparation,
    rename_speaker, stop_button, talking, time, working,
};
use crate::ui::icon_button;

/// The key context of the panel.
pub const RECORDING_PANEL: &str = "RecordingPanel";

const SIZE: Size<Pixels> = size(px(340.), px(440.));
/// As round as the glass of the Mac's own panels.
const RADIUS: Pixels = px(28.);
/// How much larger the window is at the sides and below. The light around the glass needs some space.
const MARGIN: Pixels = px(24.);
/// Between the menu bar and the panel, which is also all that the window has above it: over the menu
/// bar it would take the clicks meant for the item.
const GAP: Pixels = px(6.);
/// Between the panel and the sides of the display.
const EDGE: Pixels = px(8.);
/// How much the glass is tinted: enough to read on it over any window.
const TINT: f64 = 0.6;

pub struct RecordingPanel {
    jobs: Entity<NoteJobs>,
    recorder: Entity<Recorder>,
    transcript: Entity<Transcript>,
    lines: Entity<TranscriptList>,
    levels: LevelMeter,
    focus: FocusHandle,
    window: Option<AnyWindowHandle>,
    /// What the window is made of. `None` without a display.
    sheet: Option<Panel>,
    is_closed: bool,
    _subscriptions: Vec<Subscription>,
}

/// The panel is on its way back into the menu bar.
pub struct Closed;

impl EventEmitter<Closed> for RecordingPanel {}

/// Opens the panel under the item in the menu bar.
pub fn open_recording_panel(jobs: &Entity<NoteJobs>, anchor: Anchor, cx: &mut App) -> Entity<RecordingPanel> {
    let panel = cx.new(|cx| RecordingPanel::new(jobs.clone(), cx));
    let display = DisplayId::new(anchor.display.into());
    let screen = cx.find_display(display).map_or(SIZE.width, |display| display.bounds().size.width);
    let (bounds, origin) = place(anchor, screen);
    let options = WindowOptions {
        display_id: Some(display),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_background: WindowBackgroundAppearance::Transparent,
        titlebar: None,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..WindowOptions::default()
    };
    let opened = gpui_kit::open_window(options, cx, {
        let panel = panel.clone();
        move |window, cx| {
            panel.update(cx, |panel, cx| panel.appear(origin, window, cx));
            panel
        }
    });
    cx.spawn({
        let panel = panel.clone();
        async move |cx| match opened.await {
            // It may be closed again already.
            Ok((window, _)) => _ = window.update(cx, |_, window, cx| show_glass(&panel, window, cx)),
            Err(error) => {
                tracing::error!("the panel in the menu bar can't be shown: {error}");
                panel.update(cx, RecordingPanel::close);
            }
        }
    })
    .detach();
    panel
}

/// Lets the panel grow, with nothing between its content and the glass behind the window's view.
fn show_glass(panel: &Entity<RecordingPanel>, window: &mut Window, cx: &mut App) {
    Root::update(window, cx, |root, _, cx| {
        root.style().background = Some(transparent_black().into());
        cx.notify();
    });
    let panel = panel.clone();
    window.on_next_frame(move |_, cx| panel.read(cx).sheet.iter().for_each(Panel::grow));
}

/// Where the window goes on a display of this width, and how far from its left edge the item is.
fn place(anchor: Anchor, screen: Pixels) -> (Bounds<Pixels>, Pixels) {
    let (item, below) = (px(anchor.x as f32), px(anchor.y as f32));
    let furthest = (screen - EDGE - SIZE.width).max(EDGE);
    let left = (item - SIZE.width / 2.).clamp(EDGE, furthest) - MARGIN;
    let window = SIZE + size(MARGIN * 2., GAP + MARGIN);
    (Bounds::new(point(left, below), window), item - left)
}

impl RecordingPanel {
    fn new(jobs: Entity<NoteJobs>, cx: &mut Context<Self>) -> Self {
        let disk = Simbi::global(cx).disk.clone();
        let (note, recorder) = (jobs.read(cx).note().clone(), jobs.read(cx).recorder().clone());
        let transcript = cx.new(|cx| Transcript::new(note, TranscriptFile::Missing, &disk, cx));
        let lines = cx.new(|cx| TranscriptList::newest_on_glass(transcript.clone(), cx));
        let subscriptions = vec![
            cx.observe(&recorder, |this, recorder, cx| {
                this.levels.follow(recorder.read(cx).status());
                if !recorder.read(cx).is_active() {
                    this.close(cx);
                }
                cx.notify();
            }),
            cx.observe(&jobs, |_, _, cx| cx.notify()),
            cx.observe(&transcript, |_, _, cx| cx.notify()),
        ];
        Self {
            jobs,
            recorder,
            transcript,
            lines,
            levels: LevelMeter::default(),
            focus: cx.focus_handle(),
            window: None,
            sheet: None,
            is_closed: false,
            _subscriptions: subscriptions,
        }
    }

    fn appear(&mut self, origin: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        // The user may have been faster than the window.
        if self.is_closed {
            window.remove_window();
            return;
        }
        self.window = Some(window.window_handle());
        self.sheet = Panel::new(window, Margin { top: GAP.into(), rest: MARGIN.into() }, RADIUS.into(), origin.into());
        self.follow_theme(cx);
        window.focus(&self.focus, cx);
        self._subscriptions.extend([
            cx.observe_global::<Theme>(|this, cx| this.follow_theme(cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.close(cx);
                }
            }),
            cx.subscribe_in(&self.lines, window, |this, _, event, window, cx| {
                if let ListEvent::RenameSpeaker { from, to } = event {
                    rename_speaker(&this.jobs, from.clone(), to.clone(), window, cx);
                }
            }),
        ]);
    }

    fn follow_theme(&self, cx: &Context<Self>) {
        let theme = cx.theme();
        // Without its hue, of which the glass would make far more than there is in the color.
        let gray = f64::from(theme.popover.l);
        if let Some(sheet) = &self.sheet {
            sheet.set_look(Look { is_dark: theme.is_dark(), tint: [gray, gray, gray, TINT] });
        }
    }

    /// Goes back into the menu bar.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_closed, true) {
            return;
        }
        cx.emit(Closed);
        let Some(window) = self.window else { return };
        self.sheet.iter().for_each(Panel::shrink);
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SHRINKING).await;
            // It may be gone with the whole app.
            _ = window.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    }

    fn open_note(&mut self, cx: &mut Context<Self>) {
        let (library, note) = (Simbi::global(cx).library.clone(), self.note(cx).path().to_owned());
        self.close(cx);
        show_main(cx);
        library.update(cx, |library, cx| library.open(&note, cx));
    }

    fn note<'a>(&self, cx: &'a App) -> &'a NoteFolder {
        self.jobs.read(cx).note()
    }
}

/// Drawing.
impl RecordingPanel {
    /// How the recording is going.
    fn render_status(&self, cx: &Context<Self>) -> impl IntoElement {
        let recorder = self.recorder.read(cx);
        match recorder.state() {
            RecorderState::Preparing { models, .. } => working(preparation(models)),
            RecorderState::Stopping => working("Saving the recording…"),
            RecorderState::Recording(_) | RecorderState::Idle | RecorderState::Failed(_) => {
                let elapsed = recorder.status().map(|status| status.elapsed).unwrap_or_default();
                let talking = talking(&self.recorder, &self.transcript, cx);
                h_flex()
                    .gap_2()
                    .child(time(elapsed).text_sm().font_weight(FontWeight::MEDIUM))
                    .child(self.levels.render(cx))
                    .child(div().flex_1().min_w_0().children(talking))
            }
        }
    }

    fn render_lines(&self, cx: &Context<Self>) -> impl IntoElement {
        let lines = div().flex_1().min_h_0();
        if self.transcript.read(cx).content().has_speech() {
            return lines.child(self.lines.clone());
        }
        let hint = "What is said appears here, a moment after someone has finished.";
        lines
            .flex()
            .items_center()
            .justify_center()
            .px_8()
            .text_sm()
            .text_center()
            .text_color(cx.theme().muted_foreground)
            .child(div().w_full().child(text!(hint)))
    }
}

impl Render for RecordingPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let name = self.note(cx).name().to_string();
        let header = v_flex()
            .px_4()
            .pt_4()
            .pb_3()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text!(name.clone())),
                    )
                    .child(
                        icon_button("open-note", IconName::SquareArrowOutUpRight, "Open the note")
                            .on_click(cx.listener(|this, _, _, cx| this.open_note(cx))),
                    ),
            )
            .child(self.render_status(cx));
        let is_muted = self.recorder.read(cx).is_muted();
        let mute = mute_button(&self.recorder, cx).map(|button| button.label(if is_muted { "Unmute" } else { "Mute" }));
        let controls = h_flex().p_3().gap_2().child(stop_button(&self.recorder)).children(mute);
        // The theme's own border is made for a page of one color.
        let line = || div().flex_shrink_0().h_px().bg(theme.foreground.opacity(0.12));
        let troubles = banners(&self.jobs, cx).into_iter().map(|banner| div().px_3().pb_2().child(banner));
        div()
            .id("recording-panel")
            .role(Role::Dialog)
            .aria_label(format!("Recording of {name}"))
            .key_context(RECORDING_PANEL)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &CloseWindow, _, cx| this.close(cx)))
            .size_full()
            .p(MARGIN)
            .pt(GAP)
            .text_color(theme.foreground)
            .child(
                v_flex()
                    .size_full()
                    // Nobody sees that the window goes on there.
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(cx)))
                    .child(header)
                    .children(troubles)
                    .child(line())
                    .child(self.render_lines(cx))
                    .child(line())
                    .child(controls),
            )
    }
}
