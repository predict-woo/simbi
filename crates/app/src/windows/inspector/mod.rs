//! What a recording does under the hood: what the models hear, where the audio is cut and why.

mod rules;
mod timeline;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
    size,
};
use simbi_core::NoteFolder;
use simbi_core::transcript::{citation, speaker};
use simbi_recording::grid::frame_time;
use simbi_recording::inspector::{InspectedCue, InspectorTimeline, LogEntry, rule_of_flush};
use tokio::sync::broadcast::error::RecvError;

use super::{Shape, Subject, frame, sheet, show, title_bar};
use crate::app::Simbi;
use crate::jobs::{Recorder, RecorderState};
use crate::library::LibraryEvent;
use crate::ui::SpeakerName;

/// Opens the inspector for a note, which shows its recording from then on.
pub fn show_inspector(note: &NoteFolder, cx: &mut App) {
    let shape = Shape {
        title: "Pipeline inspector".into(),
        size: size(px(1000.), px(720.)),
        min_size: size(px(760.), px(520.)),
    };
    let subject = Subject::Inspector(note.path().to_owned());
    let note = note.clone();
    show(subject, shape, cx, |_, cx| cx.new(|cx| Inspector::new(note, cx)));
}

struct Inspector {
    note: NoteFolder,
    recorder: Entity<Recorder>,
    timeline: InspectorTimeline,
    /// Exists while there is a recording to watch, and until its last cue has a text.
    watching: Option<Task<()>>,
    /// Whether this is about the recording that is running.
    is_live: bool,
    _recorder_changes: Subscription,
    _library_changes: Subscription,
}

impl Inspector {
    fn new(note: NoteFolder, cx: &mut Context<Self>) -> Self {
        let library = Simbi::global(cx).library.clone();
        let library_changes = cx.subscribe(&library, |this, _, event, cx| {
            if let LibraryEvent::Moved(moved) = event
                && let Some(path) = moved.apply(this.note.path())
            {
                this.note = NoteFolder::new(path);
                (this.recorder, this._recorder_changes) = Self::follow(&this.note, cx);
                this.recorder_changed(cx);
            }
        });
        let (recorder, recorder_changes) = Self::follow(&note, cx);
        let mut inspector = Self {
            note,
            recorder,
            timeline: InspectorTimeline::default(),
            watching: None,
            is_live: false,
            _recorder_changes: recorder_changes,
            _library_changes: library_changes,
        };
        inspector.recorder_changed(cx);
        inspector
    }

    fn follow(note: &NoteFolder, cx: &mut Context<Self>) -> (Entity<Recorder>, Subscription) {
        let jobs = Simbi::global(cx).jobs.clone();
        let recorder = jobs.update(cx, |jobs, cx| jobs.of(note, cx)).read(cx).recorder().clone();
        let changes = cx.observe(&recorder, |this, _, cx| this.recorder_changed(cx));
        (recorder, changes)
    }

    fn recorder_changed(&mut self, cx: &mut Context<Self>) {
        let recording = match self.recorder.read(cx).state() {
            RecorderState::Recording(recording) => Some(recording),
            _ => None,
        };
        let is_new = recording.is_some() && !self.is_live;
        self.is_live = recording.is_some();
        if let Some(mut events) = recording.filter(|_| is_new).map(|recording| recording.inspect()) {
            self.watching = Some(cx.spawn(async move |this, cx| {
                loop {
                    let event = match events.recv().await {
                        Ok(event) => event,
                        // Drawing was too slow. The timeline copes with gaps.
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => return,
                    };
                    let shown = this.update(cx, |this, cx| {
                        this.timeline.apply(event);
                        cx.notify();
                    });
                    if shown.is_err() {
                        return;
                    }
                }
            }));
        }
        cx.notify();
    }
}

/// Drawing.
impl Inspector {
    fn render_uploads(&self, cx: &App) -> AnyElement {
        let start = self.timeline.latest.session_start;
        let rows = self.timeline.cues.iter().rev().map(|InspectedCue { cue, flush, text }| {
            let length = frame_time(flush.frames.len()).as_secs_f32();
            let position = citation::render(start + frame_time(flush.frames.start));
            let speaker = flush.speaker.map(|slot| SpeakerName::new(speaker::label(slot), slot));
            v_flex()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .child(quiet(cx).child(format!("#{cue}")))
                        .child(quiet(cx).child(position))
                        .children(speaker)
                        .child(div().flex_1())
                        .child(quiet(cx).child(format!("{length:.1} s, {}", rule_of_flush(flush.reason)))),
                )
                .child(match text {
                    Some(text) => div().child(text.clone()),
                    None => div().text_color(cx.theme().muted_foreground).child("Transcribing…"),
                })
        });
        list("uploads", "Uploads", rows, "Pieces of the recording appear here once they are uploaded.", cx)
    }

    fn render_log(&self, cx: &App) -> AnyElement {
        let rows = self.timeline.log.iter().map(|LogEntry { time, rule, message, .. }| {
            h_flex()
                .items_start()
                .gap_2()
                .child(quiet(cx).w_12().child(citation::render(*time)))
                .child(quiet(cx).w_10().child(*rule))
                .child(div().flex_1().min_w_0().child(message.clone()))
        });
        list("log", "Decisions", rows, "Every cut appears here with the rule behind it.", cx)
    }
}

/// Something that is good to know but not what one looks for.
fn quiet(cx: &App) -> Div {
    div().flex_shrink_0().text_xs().text_color(cx.theme().muted_foreground)
}

fn heading(title: &'static str) -> Div {
    div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title)
}

/// A column that scrolls by itself.
fn list<E: IntoElement>(
    id: &'static str,
    title: &'static str,
    rows: impl ExactSizeIterator<Item = E>,
    empty: &'static str,
    cx: &App,
) -> AnyElement {
    let is_empty = rows.len() == 0;
    v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .gap_2()
        .child(heading(title))
        .child(
            v_flex()
                .id(id)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap_2()
                .text_sm()
                .children(rows)
                .children(is_empty.then(|| quiet(cx).child(empty))),
        )
        .into_any_element()
}

impl Render for Inspector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = format!("Pipeline inspector: {}", self.note.name());
        let is_empty = self.timeline.latest.samples == 0;
        let content = if is_empty {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(if self.is_live { "Listening…" } else { "Record this note, and its pipeline shows here." })
        } else {
            v_flex()
                .size_full()
                .p_4()
                .gap_5()
                .child(timeline::render(&self.timeline, cx))
                .child(rules::render(&self.timeline.latest, cx))
                .child(
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .items_start()
                        .gap_6()
                        .child(self.render_uploads(cx))
                        .child(self.render_log(cx)),
                )
        };
        frame("inspector", cx).child(title_bar(title, cx)).child(sheet(content, cx))
    }
}
