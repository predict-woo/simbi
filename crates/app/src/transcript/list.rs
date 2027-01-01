//! The transcript, line by line.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FollowMode, InteractiveElement as _,
    IntoElement, ListAlignment, ListOffset, ListState, ParentElement as _, Pixels, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, list, px, rems,
};
use jiff::tz::TimeZone;
use simbi_core::WallClock;
use simbi_core::transcript::citation;
use simbi_editor::{AssumedHeights, edge_fades};

use super::into_view::IntoView;
use super::{Content, Line, LineKind, Transcript};
use crate::theme::speaker_color;
use crate::ui::{OpensPopup as _, SCROLL_BAR_GUTTER, SpeakerName};

/// How long a cited line stays marked.
const MARK_TIME: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListEvent {
    /// The user wants to hear the recording from here.
    Play(Duration),
    /// The user gave a speaker another name.
    RenameSpeaker { from: SharedString, to: SharedString },
}

pub struct TranscriptList {
    transcript: Entity<Transcript>,
    /// What the list state is made for.
    shown: Content,
    list: ListState,
    heights: AssumedHeights,
    into_view: IntoView,
    typical_height: Pixels,
    /// The line that is being played.
    playing: Option<usize>,
    /// A line someone was just sent to.
    marked: Option<(usize, Task<()>)>,
    renaming: Option<Renaming>,
    can_play: bool,
    _subscription: Subscription,
}

struct Renaming {
    line: usize,
    speaker: SharedString,
    name: Entity<InputState>,
    _subscription: Subscription,
}

impl EventEmitter<ListEvent> for TranscriptList {}

impl TranscriptList {
    pub fn new(transcript: Entity<Transcript>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&transcript, |this, _, cx| this.update_lines(cx));
        let shown = transcript.read(cx).content().clone();
        let list = ListState::new(shown.lines().len(), ListAlignment::Top, px(600.));
        // New lines come into view while the end is, and leave a reader further up alone.
        list.set_follow_mode(FollowMode::Tail);
        list.scroll_to(ListOffset::default());
        Self {
            transcript,
            typical_height: typical_height(&shown),
            shown,
            list,
            heights: AssumedHeights::default(),
            into_view: IntoView::default(),
            playing: None,
            marked: None,
            renaming: None,
            can_play: false,
            _subscription: subscription,
        }
    }

    fn update_lines(&mut self, cx: &mut Context<Self>) {
        let content = self.transcript.read(cx).content();
        if *content != self.shown {
            let (old, count) = self.shown.difference(content);
            if old.len() == self.shown.lines().len() {
                self.heights.forget();
            }
            self.shown = content.clone();
            self.typical_height = typical_height(content);
            self.list.splice(old, count);
        }
        cx.notify();
    }

    /// Whether a click on a line plays it.
    pub fn set_can_play(&mut self, can_play: bool, cx: &mut Context<Self>) {
        if self.can_play != can_play {
            self.can_play = can_play;
            cx.notify();
        }
    }

    /// Follows playback, which is at `position`, or has stopped.
    pub fn set_position(&mut self, position: Option<Duration>, cx: &mut Context<Self>) {
        let playing = position.and_then(|position| self.shown.line_at(position));
        if self.playing != playing {
            self.playing = playing;
            if let Some(line) = playing {
                self.into_view.scroll_to(&self.list, line, cx.theme().font_size);
            }
            cx.notify();
        }
    }

    /// Shows the line that a citation of `position` means.
    pub fn reveal(&mut self, position: Duration, cx: &mut Context<Self>) {
        let Some(line) = self.shown.line_cited_at(position) else { return };
        self.into_view.scroll_to(&self.list, line, cx.theme().font_size);
        let unmark = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MARK_TIME).await;
            // Nothing is left to unmark once the list is gone.
            _ = this.update(cx, |this, cx| {
                this.marked = None;
                cx.notify();
            });
        });
        self.marked = Some((line, unmark));
        cx.notify();
    }

    fn start_renaming(&mut self, line: usize, speaker: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(speaker.clone()));
        name.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let subscription = cx.subscribe(&name, |this, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.finish_renaming(cx);
            }
        });
        self.renaming = Some(Renaming { line, speaker, name, _subscription: subscription });
        cx.notify();
    }

    fn finish_renaming(&mut self, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else { return };
        let to = SharedString::from(renaming.name.read(cx).value().trim().to_owned());
        if !to.is_empty() && to != renaming.speaker {
            cx.emit(ListEvent::RenameSpeaker { from: renaming.speaker, to });
        }
        cx.notify();
    }
}

/// Drawing.
impl TranscriptList {
    fn render_line(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(line) = self.shown.lines().get(index).cloned() else { return div().into_any_element() };
        match line.kind.clone() {
            LineKind::Speech { speaker, slot, text, continues } => {
                self.render_speech(index, &line, speaker, slot, text, continues, cx)
            }
            LineKind::Silence => {
                let text = format!("{} s of silence", (line.end - line.start).as_secs_f32().round());
                div()
                    .id(("line", index))
                    .role(Role::ListItem)
                    .aria_label(text.clone())
                    .w_full()
                    .py_1()
                    .text_xs()
                    .text_center()
                    .text_color(cx.theme().muted_foreground)
                    .child(text)
                    .into_any_element()
            }
            LineKind::Session { number, at } => {
                let rule = || div().flex_1().h_px().bg(cx.theme().border);
                let text = format!("Session {number} · {}", day_and_time(at));
                h_flex()
                    .id(("line", index))
                    .role(Role::ListItem)
                    .aria_label(text.clone())
                    .w_full()
                    .py_2()
                    .px_2()
                    .gap_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(rule())
                    .child(text)
                    .child(rule())
                    .into_any_element()
            }
        }
    }

    #[expect(clippy::too_many_arguments, reason = "these are the parts of one line")]
    fn render_speech(
        &self,
        index: usize,
        line: &Line,
        speaker: SharedString,
        slot: usize,
        text: SharedString,
        continues: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spoken = format!("{speaker}, {}: {text}", citation::render(line.start));
        let speaker = self.render_speaker(index, speaker, slot, cx).into_any_element();
        let theme = cx.theme();
        let start = line.start;
        let is_lit = self.playing == Some(index) || self.marked.as_ref().is_some_and(|(marked, _)| *marked == index);
        let tint = speaker_color(slot, cx).opacity(0.12);
        let hover = theme.accent;
        let copied = text.clone();
        v_flex()
            .id(("line", index))
            .role(Role::ListItem)
            .aria_label(spoken)
            .w_full()
            .px_2()
            .py_1p5()
            .gap_0p5()
            .rounded(theme.radius)
            .when(is_lit, |line| line.bg(tint))
            .when(!is_lit && self.can_play, |line| line.hover(|line| line.bg(hover)))
            .when(self.can_play, |line| line.on_click(cx.listener(move |_, _, _, cx| cx.emit(ListEvent::Play(start)))))
            .child(
                h_flex()
                    .gap_2()
                    .child(speaker)
                    .when(continues, |header| {
                        header.child(
                            Icon::new(IconName::CornerDownRight)
                                .xsmall()
                                .text_color(theme.muted_foreground.opacity(0.6)),
                        )
                    })
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(theme.muted_foreground).child(citation::render(start))),
            )
            .child(div().text_sm().line_height(rems(1.35)).child(text))
            .context_menu(move |menu, _, _| {
                let copied = copied.clone();
                menu.item(PopupMenuItem::new("Copy").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string()));
                }))
            })
            .into_any_element()
    }

    /// The speaker's name, which opens a small form for another one.
    fn render_speaker(
        &self,
        index: usize,
        speaker: SharedString,
        slot: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let renaming = self.renaming.as_ref().filter(|renaming| renaming.line == index);
        let form = renaming.map(|renaming| (renaming.speaker.clone(), renaming.name.clone()));
        let list = cx.entity();
        Popover::new(("speaker", index))
            .open(form.is_some())
            .trigger(
                Button::new(("speaker-name", index))
                    .ghost()
                    .xsmall()
                    .px_0()
                    .accessibility_label(format!("Rename {speaker}"))
                    .opens_popup()
                    .child(SpeakerName::new(speaker.clone(), slot)),
            )
            .on_open_change(cx.listener(move |this, is_open: &bool, window, cx| {
                if *is_open {
                    this.start_renaming(index, speaker.clone(), window, cx);
                } else {
                    this.renaming = None;
                    cx.notify();
                }
            }))
            .when_some(form, |popover, (speaker, name)| {
                popover.content(move |_, _, _| {
                    let list = list.clone();
                    v_flex()
                        .w_64()
                        .gap_2()
                        .child(div().text_sm().child(format!("Rename {speaker} everywhere")))
                        .child(Input::new(&name).small())
                        .child(h_flex().justify_end().child(
                            Button::new("rename").primary().small().label("Rename").on_click(move |_, _, cx| {
                                list.update(cx, Self::finish_renaming);
                            }),
                        ))
                })
            })
    }
}

impl Render for TranscriptList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let typical = self.typical_height;
        let heights = self.heights.element(&self.list, move || typical);
        div()
            .id("transcript")
            .role(Role::List)
            .aria_label("Transcript")
            .size_full()
            .child(list(self.list.clone(), cx.processor(Self::render_line)).size_full().pl_2().pr(SCROLL_BAR_GUTTER))
            .child(heights)
            .child(self.into_view.element(&self.list))
            .child(edge_fades(&self.list, cx.theme().sidebar))
            .vertical_scrollbar(&self.list)
    }
}

/// About how tall a line of this transcript is, in a panel of the usual width.
fn typical_height(content: &Content) -> Pixels {
    const BYTES_PER_ROW: usize = 48;
    let rows = content.lines().iter().map(|line| match &line.kind {
        LineKind::Speech { text, .. } => text.len().div_ceil(BYTES_PER_ROW),
        LineKind::Silence | LineKind::Session { .. } => 0,
    });
    px(30. + 20. * rows.sum::<usize>() as f32 / content.lines().len().max(1) as f32)
}

/// The moment on the user's clock, such as `30 Dec, 10:04`.
fn day_and_time(at: WallClock) -> String {
    TimeZone::system().to_datetime(at.timestamp()).strftime("%-d %b, %H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::fs;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, size};
    use simbi_core::NoteFolder;

    use super::*;
    use crate::disk::Disk;
    use crate::transcript::TranscriptFile;

    #[gpui_kit::test]
    fn a_citation_far_into_a_long_transcript_brings_its_line_into_view(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let folder = tempfile::tempdir().unwrap();
        let note = NoteFolder::new(folder.path());
        let mut text = String::from("WEBVTT\n");
        for line in 0..600 {
            // The line before 300 is taller than the window.
            let (minutes, words) = (line / 60, "word ".repeat(if line == 299 { 900 } else { line % 40 + 1 }));
            let start = format!("00:{minutes:02}:{:02}", line % 60);
            write!(text, "\n{}\n{start}.000 --> {start}.900\n<v Speaker 1>{words}\n", line + 1).unwrap();
        }
        fs::write(note.transcript_file(), text).unwrap();
        let file = TranscriptFile::read(&note);
        let disk = cx.new(|_| Disk::default());
        let transcript = cx.new(|cx| Transcript::new(note, file, &disk, cx));
        let window = cx.open_window(size(px(340.), px(600.)), |_, cx| TranscriptList::new(transcript, cx));
        let list = window.root(cx).unwrap();
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| window.render_frame(cx)).unwrap();
            cx.run_until_parked();
        };

        draw(cx);
        for line in [500, 503, 3, 599, 300, 250, 249, 256] {
            // Every line starts a second after the one before.
            list.update(cx, |list, cx| list.reveal(Duration::from_secs(line as u64), cx));
            for _ in 0..3 {
                draw(cx);
            }
            list.read_with(cx, |list, _| {
                let page = list.list.viewport_bounds();
                let shown = list.list.bounds_for_item(line).expect("the line was drawn");
                let reach = px(32.);
                assert!(shown.top() >= page.top() + reach, "line {line} is under the upper fade: {shown:?}");
                let end = if line == 599 { page.bottom() } else { page.bottom() - reach };
                assert!(shown.bottom() <= end, "line {line} is under the lower fade: {shown:?}");
            });
        }
    }
}
