//! How close each rule of `docs/recording-algorithm.md` is to cutting or uploading.

use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, div};
use simbi_audio::duration_of;
use simbi_core::transcript::speaker;
use simbi_recording::cut::{CutState, LATENCY_LIMIT, LONG_SILENCE, SILENCE_CUT, SPEAKER_STABLE, STAGING_LIMIT};
use simbi_recording::grid::{FRAME_SAMPLES, VOICE_CHUNK_SAMPLES, frame_time};
use simbi_recording::inspector::InspectorStep;

use super::quiet;

#[derive(Debug, PartialEq)]
struct Rule {
    id: &'static str,
    title: &'static str,
    /// Frames that count towards it, and how many it takes.
    progress: (usize, usize),
    status: SharedString,
}

fn seconds(frames: usize) -> f32 {
    frame_time(frames).as_secs_f32()
}

fn rules(state: &CutState) -> [Rule; 5] {
    let rule = |id, title, count: usize, limit: usize, status: Option<String>| {
        let status = status.unwrap_or_else(|| format!("{:.1} of {:.1} s", seconds(count.min(limit)), seconds(limit)));
        Rule { id, title, progress: (count.min(limit), limit), status: status.into() }
    };
    let silence = state.silence_run;
    // Someone else is heard, and it isn't certain yet that it is their turn.
    let challenger = state.dominant.filter(|_| state.dominant != state.speaker);
    let change = challenger.map_or(0, |_| state.dominant_run);
    let is_discarding = silence >= LONG_SILENCE && state.cut == state.flushed;
    [
        rule("R1", "Cut in a pause", silence, SILENCE_CUT, None),
        rule("R2", "Upload a full piece", state.cut - state.flushed, STAGING_LIMIT, None),
        rule(
            "R3",
            "Upload after a long pause",
            silence,
            LONG_SILENCE,
            is_discarding.then(|| "Discarding silence".into()),
        ),
        rule(
            "R4",
            "Change of speaker",
            change,
            SPEAKER_STABLE,
            challenger.map(|slot| format!("Maybe {}", speaker::label(slot))),
        ),
        rule("R5", "Upload at the latest", state.frontier - state.flushed, LATENCY_LIMIT, None),
    ]
}

/// How far each model is behind what was heard, in seconds.
fn delays(step: &InspectorStep) -> [(&'static str, f32); 2] {
    let behind = |samples: usize| duration_of(step.samples.saturating_sub(samples) as u64).as_secs_f32();
    [
        ("Voice model", behind(step.voice_chunks * VOICE_CHUNK_SAMPLES)),
        ("Speaker model", behind(step.speaker_frames * FRAME_SAMPLES)),
    ]
}

pub fn render(step: &InspectorStep, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let rules = rules(&step.state).into_iter().enumerate().map(|(index, rule)| {
        let (count, limit) = rule.progress;
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                h_flex()
                    .gap_1p5()
                    .text_xs()
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme.primary).child(rule.id))
                    .child(div().truncate().child(rule.title)),
            )
            .child(Progress::new(("rule", index)).h_1().value(count as f32 / limit as f32 * 100.))
            .child(quiet(cx).child(rule.status))
    });
    let delays = delays(step).map(|(model, delay)| quiet(cx).child(format!("{model} {delay:.1} s behind")));
    v_flex().gap_3().child(h_flex().items_start().gap_4().children(rules)).child(h_flex().gap_4().children(delays))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speaker_who_may_take_over_is_named() {
        let state = CutState { dominant: Some(1), dominant_run: 3, speaker: Some(0), ..CutState::default() };
        let [.., change, _] = rules(&state);
        assert_eq!((change.progress, change.status.as_ref()), ((3, 6), "Maybe Speaker 2"));
        let [.., change, _] = rules(&CutState { speaker: Some(1), ..state });
        assert_eq!(change.progress.0, 0);
    }

    #[test]
    fn a_long_pause_is_uploaded_first_and_discarded_then() {
        let staged = CutState { flushed: 0, cut: 40, frontier: 64, silence_run: 24, ..CutState::default() };
        assert_eq!(rules(&staged)[2].status.as_ref(), "1.9 of 2.0 s");
        let flushed = CutState { flushed: 65, cut: 65, frontier: 65, silence_run: 25, ..CutState::default() };
        assert_eq!(rules(&flushed)[2].status.as_ref(), "Discarding silence");
    }
}
