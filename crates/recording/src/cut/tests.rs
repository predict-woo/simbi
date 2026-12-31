use super::*;
use crate::speech::scripted::only;

/// Pushes the same frame `count` times and returns what was decided.
fn push(engine: &mut CutEngine, count: usize, voice: bool, speaker: Option<usize>) -> Vec<Decision> {
    let frame = Frame { voice, speakers: only(speaker) };
    (0..count).flat_map(|_| engine.push(&frame)).collect()
}

fn speech(engine: &mut CutEngine, count: usize, speaker: usize) -> Vec<Decision> {
    push(engine, count, true, Some(speaker))
}

fn silence(engine: &mut CutEngine, count: usize) -> Vec<Decision> {
    push(engine, count, false, None)
}

fn flushes(decisions: impl IntoIterator<Item = Decision>) -> Vec<Flush> {
    let flush = |decision| if let Decision::Flush(flush) = decision { Some(flush) } else { None };
    decisions.into_iter().filter_map(flush).collect()
}

fn flush(frames: Range<usize>, speaker: usize, reason: FlushReason) -> Flush {
    Flush { frames, speaker: Some(speaker), reason }
}

#[test]
fn speech_is_cut_after_a_short_silence_and_uploaded_after_a_long_one() {
    let mut engine = CutEngine::default();
    assert_eq!(speech(&mut engine, 40, 0), [Decision::FirstSpeaker { at: 5, speaker: 0 }]);
    assert_eq!(silence(&mut engine, 24), [Decision::Cut { at: 43, rule: CutRule::Silence }]);
    // The 25th silent frame uploads. From there on only the newest silence is kept.
    assert_eq!(
        silence(&mut engine, 1),
        [Decision::Flush(flush(0..43, 0, FlushReason::LongSilence)), Decision::Discard(43..53)]
    );
    assert_eq!(flushes(silence(&mut engine, 50)), [], "once per silence");
    assert_eq!(engine.state().flushed, 115 - PRE_ROLL);
}

#[test]
fn silence_at_the_start_is_discarded_except_for_the_last_second() {
    let mut engine = CutEngine::default();
    assert_eq!(flushes(silence(&mut engine, 60)), []);
    assert_eq!((engine.state().flushed, engine.state().cut), (48, 48));
    assert_eq!(flushes(speech(&mut engine, 20, 1)), []);
    assert_eq!(flushes(silence(&mut engine, 25)), [flush(48..83, 1, FlushReason::LongSilence)]);
}

#[test]
fn a_cut_that_stages_more_than_10_s_uploads_them() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 60, 0);
    silence(&mut engine, 3);
    assert_eq!(engine.state().cut, 63);
    assert_eq!(flushes(speech(&mut engine, 65, 0)), []);
    assert_eq!(flushes(silence(&mut engine, 3)), [flush(0..131, 0, FlushReason::SizeLimit)]);
}

#[test]
fn speech_without_a_pause_is_uploaded_every_30_s() {
    let mut engine = CutEngine::default();
    assert_eq!(flushes(speech(&mut engine, 374, 0)), []);
    assert_eq!(
        speech(&mut engine, 1, 0),
        [
            Decision::Cut { at: 375, rule: CutRule::MaxLatency },
            Decision::Flush(flush(0..375, 0, FlushReason::MaxLatency))
        ]
    );
    assert_eq!(flushes(speech(&mut engine, 375, 0)), [flush(375..750, 0, FlushReason::MaxLatency)]);
}

#[test]
fn speech_after_a_long_silence_starts_with_the_second_before_it() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 40, 0);
    silence(&mut engine, 150);
    assert_eq!(engine.state().flushed, 190 - PRE_ROLL);
    speech(&mut engine, 40, 0);
    assert_eq!(flushes(silence(&mut engine, 25)), [flush(178..233, 0, FlushReason::LongSilence)]);
}

#[test]
fn a_forced_cut_in_a_silence_does_not_upload_the_rest_of_it() {
    let mut engine = CutEngine::default();
    // The limit falls on the first silent frame, so the silence starts behind the cut.
    speech(&mut engine, 374, 0);
    assert_eq!(flushes(silence(&mut engine, 1)), [flush(0..375, 0, FlushReason::MaxLatency)]);
    let after = silence(&mut engine, 60);
    assert!(after.iter().all(|decision| matches!(decision, Decision::Discard(_))), "{after:?}");
}

#[test]
fn a_speaker_who_only_seems_to_talk_in_a_silence_uploads_nothing() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 40, 0);
    silence(&mut engine, 99);
    // One flicker of the old speaker, then the new one, all without a voice.
    push(&mut engine, 1, false, Some(0));
    assert_eq!(flushes(push(&mut engine, 6, false, Some(1))), []);
    assert_eq!(engine.state().speaker, Some(1));
}

#[test]
fn a_new_speaker_after_a_pause_uploads_up_to_the_pause() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 50, 0);
    silence(&mut engine, 10);
    assert_eq!(engine.state().cut, 53);
    assert_eq!(flushes(speech(&mut engine, 5, 1)), []);
    assert_eq!(
        speech(&mut engine, 1, 1),
        [
            Decision::Flush(flush(0..53, 0, FlushReason::SpeakerChange)),
            Decision::SpeakerChange { at: 65, from: 0, to: 1 }
        ]
    );
}

#[test]
fn a_new_speaker_without_a_pause_is_cut_off_at_the_change() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 50, 0);
    assert_eq!(
        speech(&mut engine, 6, 1),
        [
            Decision::Cut { at: 50, rule: CutRule::SpeakerChange },
            Decision::Flush(flush(0..50, 0, FlushReason::SpeakerChange)),
            Decision::SpeakerChange { at: 55, from: 0, to: 1 }
        ]
    );
}

#[test]
fn a_gap_between_two_speakers_is_cut_in_the_middle() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 50, 0);
    // A voice, but nobody's in particular.
    push(&mut engine, 9, true, None);
    assert_eq!(flushes(speech(&mut engine, 6, 1)), [flush(0..54, 0, FlushReason::SpeakerChange)]);
}

#[test]
fn a_short_flicker_is_not_a_speaker_change() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 30, 0);
    assert_eq!(speech(&mut engine, 5, 1), []);
    assert_eq!(speech(&mut engine, 30, 0), []);
    assert_eq!((engine.state().speaker, engine.state().cut), (Some(0), 0));
}

#[test]
fn the_first_speaker_is_certain_after_half_a_second_and_cuts_nothing() {
    let mut engine = CutEngine::default();
    assert_eq!(speech(&mut engine, 5, 2), []);
    assert_eq!(engine.state().speaker, None);
    assert_eq!(speech(&mut engine, 1, 2), [Decision::FirstSpeaker { at: 5, speaker: 2 }]);
    assert_eq!((engine.state().speaker, engine.state().cut), (Some(2), 0));
}

#[test]
fn a_speaker_change_in_the_same_frame_as_a_silence_cut_uses_that_cut() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 47, 0);
    speech(&mut engine, 3, 1);
    // The third silent frame is also the sixth of the new speaker.
    assert_eq!(flushes(push(&mut engine, 3, false, Some(1))), [flush(0..53, 0, FlushReason::SpeakerChange)]);
    assert_eq!(engine.state().speaker, Some(1));
}

#[test]
fn stopping_uploads_the_rest_and_no_speech_is_left_out() {
    let mut engine = CutEngine::default();
    let mut decisions = speech(&mut engine, 50, 0);
    decisions.extend(silence(&mut engine, 30));
    decisions.extend(speech(&mut engine, 40, 1));
    decisions.extend(engine.stop());
    assert_eq!(
        flushes(decisions),
        // 53..68 was silence.
        [flush(0..53, 0, FlushReason::LongSilence), flush(68..120, 1, FlushReason::Stop)]
    );
    assert_eq!(engine.state().flushed, 120);
}

#[test]
fn a_session_of_silence_uploads_nothing() {
    let mut engine = CutEngine::default();
    silence(&mut engine, 40);
    assert_eq!(engine.stop(), [Decision::Discard(28..40)]);
    assert_eq!(engine.state().flushed, 40);
}

#[test]
fn a_short_silence_before_the_stop_is_uploaded_with_the_speech() {
    let mut engine = CutEngine::default();
    speech(&mut engine, 20, 0);
    silence(&mut engine, 10);
    assert_eq!(
        engine.stop(),
        [Decision::Cut { at: 30, rule: CutRule::Stop }, Decision::Flush(flush(0..30, 0, FlushReason::Stop))]
    );
    assert_eq!(engine.stop(), [], "there is nothing left");
}

/// Uploads and discards share out the whole session between them, in order, and what
/// is discarded has no voice in it.
#[test]
fn any_session_is_uploaded_exactly_once_except_for_silence() {
    for seed in 1..200_u64 {
        let mut engine = CutEngine::default();
        let mut random = seed;
        let mut next = |below: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % below
        };
        let mut voices = Vec::new();
        let mut decisions = Vec::new();
        while voices.len() < 3_000 {
            let voice = next(3) > 0;
            let speaker = Some(next(4) as usize).filter(|speaker| *speaker < 3);
            let longest = [4, 30, 500][next(3) as usize];
            let frames = 1 + next(longest) as usize;
            voices.extend(vec![voice; frames]);
            decisions.extend(push(&mut engine, frames, voice, speaker));
        }
        decisions.extend(engine.stop());

        let mut covered = 0;
        for decision in decisions {
            let (frames, uploaded) = match decision {
                Decision::Flush(flush) => (flush.frames, true),
                Decision::Discard(frames) => (frames, false),
                _ => continue,
            };
            assert_eq!(frames.start, covered, "seed {seed}");
            covered = frames.end;
            assert!(frames.len() <= LATENCY_LIMIT, "seed {seed}: {frames:?}");
            assert_eq!(voices[frames].contains(&true), uploaded, "seed {seed}");
        }
        assert_eq!(covered, voices.len(), "seed {seed}");
    }
}
