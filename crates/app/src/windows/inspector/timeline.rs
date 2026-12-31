//! The last seconds of a recording, one lane for each thing that is known about them.

use std::ops::Range;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Bounds, Div, Hsla, IntoElement, ParentElement as _, Pixels, Rems, SharedString, Styled as _,
    Window, canvas, div, fill, point, relative, rems, size,
};
use simbi_core::transcript::{citation, speaker};
use simbi_recording::grid::{FRAME_SAMPLES, frame_time};
use simbi_recording::inspector::{InspectorTimeline, rule_of_cut};
use simbi_recording::speech::{ACTIVE, Frame, SPEAKERS};

use super::quiet;
use crate::theme::speaker_color;

/// How many frames fit: 40 seconds.
const VISIBLE: usize = 500;

/// Seconds between two marks on the axis.
const AXIS_STEP: u64 = 5;

const THIN: Rems = rems(0.75);
/// Enough for small text.
const LINE: Rems = rems(1.125);
const TALL: Rems = rems(1.5);

/// Which frames are visible, and where.
#[derive(Clone, Copy, Debug)]
struct View {
    /// The frame that is being heard right now, at the right edge.
    now: usize,
}

impl View {
    /// From 0 at the left edge to 1 at the right one.
    fn position(self, frame: usize) -> f32 {
        1. - (self.now as f32 - frame as f32) / VISIBLE as f32
    }

    /// Where a stretch of frames is, or `None` if it isn't visible any more.
    fn stretch(self, frames: &Range<usize>) -> Option<Range<f32>> {
        let stretch = self.position(frames.start).max(0.)..self.position(frames.end).min(1.);
        (stretch.start < stretch.end).then_some(stretch)
    }
}

pub fn render(timeline: &InspectorTimeline, cx: &App) -> impl IntoElement {
    let view = View { now: timeline.latest.samples / FRAME_SAMPLES };
    let first = view.now.saturating_sub(VISIBLE).max(timeline.first_frame);
    let frames: Vec<Frame> = timeline.frames.iter().skip(first - timeline.first_frame).copied().collect();

    let voice = runs(first, frames.iter().map(|frame| frame.voice))
        .into_iter()
        .filter_map(|run| view.stretch(&run))
        .map(|place| stretch(place).rounded_xs().bg(cx.theme().muted_foreground).into_any_element());
    let speakers = (0..lanes_for_speakers(&frames)).map(|slot| {
        let levels = frames.iter().map(|frame| frame.speakers[slot]).collect();
        lane(speaker::label(slot), TALL, [levels_of(levels, first, view, speaker_color(slot, cx))], cx)
    });
    v_flex()
        .gap_1()
        .child(lane("Voice", THIN, voice, cx))
        .children(speakers)
        .child(lane("Pieces", TALL, pieces(timeline, view, cx), cx))
        .child(lane("Cuts", LINE, cuts(timeline, view, cx), cx))
        .child(lane("", LINE, axis(timeline, view, cx), cx))
}

/// A row with its name on the left and the visible time to the right of it.
fn lane(
    name: impl Into<SharedString>,
    height: Rems,
    content: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .h(height)
        .child(quiet(cx).w_20().child(name.into()))
        .child(div().relative().flex_1().h_full().overflow_hidden().children(content))
}

/// Covers a part of the lane it is put into.
fn stretch(place: Range<f32>) -> Div {
    div().absolute().h_full().left(relative(place.start)).w(relative(place.end - place.start))
}

/// Everyone who has been heard gets a lane, and the first two always do.
fn lanes_for_speakers(frames: &[Frame]) -> usize {
    let heard = |frame: &Frame| (0..SPEAKERS).rev().find(|slot| frame.speakers[*slot] >= ACTIVE);
    let last = frames.iter().filter_map(heard).max();
    last.map_or(2, |last| (last + 1).max(2))
}

/// The stretches where it is `true`.
fn runs(first: usize, values: impl Iterator<Item = bool>) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (index, _) in values.enumerate().filter(|(_, value)| *value) {
        let frame = first + index;
        match runs.last_mut().filter(|run| run.end == frame) {
            Some(run) => run.end += 1,
            None => runs.push(frame..frame + 1),
        }
    }
    runs
}

/// How sure the model is that a speaker is talking: a column for each frame, pale below the
/// level where it counts.
fn levels_of(levels: Vec<f32>, first: usize, view: View, color: Hsla) -> AnyElement {
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        for (index, level) in levels.iter().enumerate().filter(|(_, level)| **level > 0.02) {
            let Some(place) = view.stretch(&(first + index..first + index + 1)) else { continue };
            let height = bounds.size.height * *level;
            let origin = point(bounds.left() + bounds.size.width * place.start, bounds.bottom() - height);
            let column = size(bounds.size.width * (place.end - place.start), height);
            let color = if *level >= ACTIVE { color } else { color.opacity(0.35) };
            window.paint_quad(fill(Bounds::new(origin, column), color));
        }
    };
    canvas(|_, _, _| (), paint).size_full().into_any_element()
}

/// What is uploaded together, what waits for that, and what never is.
fn pieces(timeline: &InspectorTimeline, view: View, cx: &App) -> Vec<AnyElement> {
    let theme = cx.theme();
    let state = &timeline.latest.state;
    let discarded = timeline
        .discarded
        .iter()
        .filter_map(|frames| view.stretch(frames))
        .map(|place| stretch(place).bg(theme.muted).into_any_element());
    let uploads = timeline.cues.iter().filter_map(|cue| {
        let color = cue.flush.speaker.map_or(theme.muted_foreground, |slot| speaker_color(slot, cx));
        let piece = stretch(view.stretch(&cue.flush.frames)?)
            .px_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(color)
            .bg(color.opacity(if cue.text.is_some() { 0.3 } else { 0.1 }))
            .child(div().text_xs().truncate().child(format!("#{}", cue.cue)));
        Some(piece.into_any_element())
    });
    let staged = view.stretch(&(state.flushed..state.cut)).map(|place| {
        let piece =
            stretch(place).rounded(theme.radius).border_1().border_dashed().border_color(theme.muted_foreground);
        piece.into_any_element()
    });
    discarded.chain(uploads).chain(staged).collect()
}

fn cuts(timeline: &InspectorTimeline, view: View, cx: &App) -> Vec<AnyElement> {
    let color = cx.theme().primary;
    let visible = timeline.cuts.iter().filter(|(at, _)| view.stretch(&(*at..at + 1)).is_some());
    visible
        .map(|(at, rule)| {
            let mark = div().absolute().h_full().left(relative(view.position(*at))).border_l_1().border_color(color);
            mark.child(div().pl_1().text_xs().text_color(color).child(rule_of_cut(*rule))).into_any_element()
        })
        .collect()
}

/// Positions on the note's timeline.
fn axis(timeline: &InspectorTimeline, view: View, cx: &App) -> Vec<AnyElement> {
    let start = timeline.latest.session_start;
    let mark = |frame: usize| (start + frame_time(frame)).as_secs() / AXIS_STEP;
    (view.now.saturating_sub(VISIBLE) + 1..view.now)
        .filter(|frame| mark(*frame) != mark(frame - 1))
        .map(|frame| {
            let position = citation::render(start + frame_time(frame));
            quiet(cx).absolute().left(relative(view.position(frame))).child(position).into_any_element()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_heard_long_ago_is_off_the_left_edge() {
        let view = View { now: 1_000 };
        assert_eq!(view.stretch(&(0..500)), None);
        assert_eq!(view.stretch(&(0..750)), Some(0.0..0.5));
        assert_eq!(view.stretch(&(750..1_000)), Some(0.5..1.0));
    }

    #[test]
    fn neighbouring_frames_make_one_run() {
        let voice = [true, true, false, true];
        assert_eq!(runs(10, voice.into_iter()), [10..12, 13..14]);
    }

    #[test]
    fn a_speaker_gets_a_lane_once_they_are_heard() {
        assert_eq!(lanes_for_speakers(&[]), 2);
        let mut frame = Frame::default();
        frame.speakers[4] = 0.4;
        assert_eq!(lanes_for_speakers(&[frame]), 2);
        frame.speakers[4] = 0.6;
        assert_eq!(lanes_for_speakers(&[frame, Frame::default()]), 5);
    }
}
