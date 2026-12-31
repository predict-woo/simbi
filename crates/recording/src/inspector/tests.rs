use super::*;

fn step(first_frame: usize, frames: usize, decisions: Vec<Decision>) -> InspectorEvent {
    InspectorEvent::Step(InspectorStep {
        recording: true,
        session_start: Duration::from_secs(100),
        first_frame,
        frames: vec![Frame { voice: true, ..Frame::default() }; frames],
        decisions,
        ..InspectorStep::default()
    })
}

fn timeline(events: impl IntoIterator<Item = InspectorEvent>) -> InspectorTimeline {
    let mut timeline = InspectorTimeline::default();
    events.into_iter().for_each(|event| timeline.apply(event));
    timeline
}

fn log(timeline: &InspectorTimeline) -> Vec<(&str, &str)> {
    timeline.log.iter().map(|entry| (entry.rule, entry.message.as_str())).collect()
}

fn queued(cue: u32) -> InspectorEvent {
    let flush = Flush { frames: 10..60, speaker: Some(1), reason: FlushReason::LongSilence };
    InspectorEvent::CueQueued { cue, flush }
}

#[test]
fn a_long_silence_is_one_span_and_one_entry_of_the_log() {
    let discard = |frame| Decision::Discard(frame..frame + 1);
    let timeline = timeline([
        step(0, 1, vec![discard(30)]),
        queued(1),
        step(1, 1, vec![discard(31)]),
        step(2, 1, vec![discard(32)]),
    ]);
    assert_eq!(timeline.discarded, vec![30..33]);
    let entries = log(&timeline);
    assert_eq!(entries[0], ("R3", "flush 4.0 s → upload (cue 1) [Speaker 2]"));
    assert_eq!(entries[1], ("R6", "trimming silence: 0.2 s discarded, never uploaded"));
    assert_eq!(entries.len(), 2);
    assert_eq!(timeline.log[1].time, Duration::from_millis(102_400));
}

#[test]
fn after_a_cut_the_next_silence_is_a_new_entry() {
    let cut = Decision::Cut { at: 50, rule: CutRule::Silence };
    let timeline = timeline([step(0, 1, vec![Decision::Discard(30..40), cut, Decision::Discard(60..70)])]);
    assert_eq!(log(&timeline).iter().map(|(rule, _)| *rule).collect::<Vec<_>>(), ["R6", "R1", "R6"]);
    assert_eq!(timeline.discarded, vec![30..40, 60..70]);
    assert_eq!(timeline.cuts, [(50, CutRule::Silence)]);
}

#[test]
fn a_cue_gets_its_text_later() {
    let text = InspectorEvent::CueTranscribed { cue: 7, text: "hello".into() };
    let unknown = InspectorEvent::CueTranscribed { cue: 9, text: "from before".into() };
    let timeline = timeline([queued(7), queued(8), text, unknown]);
    let cues: Vec<_> = timeline.cues.iter().map(|cue| (cue.cue, cue.text.as_deref())).collect();
    assert_eq!(cues, [(7, Some("hello")), (8, None)]);
}

#[test]
fn speaker_decisions_are_logged() {
    let decisions =
        vec![Decision::FirstSpeaker { at: 5, speaker: 0 }, Decision::SpeakerChange { at: 60, from: 0, to: 2 }];
    assert_eq!(
        log(&timeline([step(0, 1, decisions)])),
        [
            ("R4", "speaker change: Speaker 1 → Speaker 3"),
            ("R4", "first stable speaker → Speaker 1 (no cut, no flush)")
        ]
    );
}

#[test]
fn frames_keep_their_numbers_when_some_are_missing() {
    let timeline = timeline([step(100, 10, vec![]), step(115, 5, vec![])]);
    assert_eq!((timeline.first_frame, timeline.frames.len()), (100, 20));
    let voices: Vec<_> = timeline.frames.iter().map(|frame| frame.voice).collect();
    assert_eq!(voices, [vec![true; 10], vec![false; 5], vec![true; 5]].concat());
}

#[test]
fn a_new_session_starts_over_but_keeps_the_log() {
    let before = [step(0, 50, vec![Decision::Cut { at: 40, rule: CutRule::Stop }]), queued(1)];
    let mut timeline = timeline(before);
    timeline.apply(step(0, 3, vec![Decision::Discard(1..2)]));
    assert_eq!((timeline.first_frame, timeline.frames.len()), (0, 3));
    assert!(timeline.cues.is_empty() && timeline.cuts.is_empty());
    assert_eq!(timeline.discarded, vec![1..2]);
    assert_eq!(timeline.log.iter().map(|entry| entry.id).collect::<Vec<_>>(), [2, 1, 0]);
}

#[test]
fn only_the_recent_past_is_kept() {
    let mut timeline = timeline([step(0, 100, vec![Decision::Discard(0..90)])]);
    for round in 1..100 {
        timeline.apply(step(round * 100, 100, vec![Decision::Cut { at: round * 100, rule: CutRule::Silence }; 5]));
        timeline.apply(queued(round as u32));
    }
    assert_eq!((timeline.first_frame, timeline.frames.len()), (7_500, MAX_FRAMES));
    assert_eq!((timeline.cues.len(), timeline.cuts.len(), timeline.log.len()), (MAX_CUES, MAX_CUTS, MAX_LOG));
    assert!(timeline.discarded.is_empty());
}
