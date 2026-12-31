use super::*;
use crate::speech::scripted::only;

/// Divides a file made of `(frames, speaker)`. Without a speaker there is no voice.
fn divided(runs: &[(usize, Option<usize>)]) -> Vec<Span> {
    let runs: Vec<_> = runs.iter().map(|&(count, speaker)| (count, speaker.is_some(), speaker)).collect();
    divided_with_voices(&runs)
}

fn divided_with_voices(runs: &[(usize, bool, Option<usize>)]) -> Vec<Span> {
    let run = |&(count, voice, speaker)| std::iter::repeat_n(Frame { voice, speakers: only(speaker) }, count);
    divide(&runs.iter().flat_map(run).collect::<Vec<_>>())
}

fn block(frames: Range<usize>, speaker: usize) -> Span {
    Span::Block(Block { frames, speaker })
}

fn lengths(spans: &[Span]) -> Vec<usize> {
    let length = |span: &Span| match span {
        Span::Block(block) => block.frames.len(),
        Span::Gap(gap) => panic!("unexpected gap {gap:?}"),
    };
    spans.iter().map(length).collect()
}

/// Blocks follow each other without a hole.
#[track_caller]
fn assert_seamless(spans: &[Span], end: usize) {
    let mut at = 0;
    for span in spans {
        let (Span::Block(Block { frames, .. }) | Span::Gap(frames)) = span;
        assert_eq!(frames.start, at);
        at = frames.end;
    }
    assert_eq!(at, end);
}

#[test]
fn every_speaker_gets_a_block() {
    assert_eq!(divided(&[(100, Some(0)), (100, Some(1))]), [block(0..100, 0), block(100..200, 1)]);
}

#[test]
fn a_long_silence_is_a_gap_except_for_the_second_next_to_speech() {
    assert_eq!(
        divided(&[(50, Some(0)), (50, None), (50, Some(0))]),
        [block(0..62, 0), Span::Gap(62..88), block(88..150, 0)]
    );
}

#[test]
fn the_shortest_long_silence_still_leaves_a_gap() {
    assert_eq!(
        divided(&[(50, Some(0)), (25, None), (50, Some(0))]),
        [block(0..62, 0), Span::Gap(62..63), block(63..125, 0)]
    );
}

#[test]
fn silence_at_the_start_and_end_is_left_out() {
    assert_eq!(divided(&[(100, None), (50, Some(0)), (100, None)]), [block(88..162, 0)]);
}

#[test]
fn a_short_silence_stays_in_its_block() {
    assert_eq!(divided(&[(50, Some(0)), (10, None), (50, Some(0))]), [block(0..110, 0)]);
}

#[test]
fn a_flicker_of_another_speaker_is_ignored() {
    assert_eq!(divided(&[(100, Some(0)), (5, Some(1)), (100, Some(0))]), [block(0..205, 0)]);
    assert_eq!(divided(&[(100, Some(0)), (6, Some(1)), (100, Some(0))]).len(), 3);
}

#[test]
fn a_voice_that_is_nobodys_belongs_to_the_speaker_before() {
    assert_eq!(
        divided_with_voices(&[(100, true, Some(0)), (20, true, None), (100, true, Some(1))]),
        [block(0..120, 0), block(120..220, 1)]
    );
    assert_eq!(divided_with_voices(&[(50, true, None)]), [block(0..50, 0)]);
}

#[test]
fn a_block_that_is_too_long_is_split_at_its_longest_pause_near_the_middle() {
    let spans = divided(&[(1200, Some(0)), (5, None), (795, Some(0)), (6, None), (2494, Some(0))]);
    assert_eq!(spans, [block(0..2003, 0), block(2003..4500, 0)]);
}

#[test]
fn of_two_equal_pauses_the_one_nearer_the_middle_wins() {
    let spans = divided(&[(1500, Some(0)), (6, None), (600, Some(0)), (6, None), (2388, Some(0))]);
    assert_eq!(spans, [block(0..2109, 0), block(2109..4500, 0)]);
}

#[test]
fn a_very_short_pause_will_do_if_there_is_no_better_one() {
    let spans = divided(&[(2700, Some(0)), (2, None), (1798, Some(0))]);
    assert_eq!(spans, [block(0..2701, 0), block(2701..4500, 0)]);
}

#[test]
fn speech_without_a_pause_is_chopped_into_equal_parts() {
    let spans = divided(&[(16_000, Some(0))]);
    assert_eq!(lengths(&spans), [3200; 5]);
    assert_seamless(&spans, 16_000);
}

#[test]
fn many_pauses_still_give_blocks_of_at_most_5_minutes() {
    let spans = divided(&[(2995, Some(0)), (5, None)].repeat(13));
    assert!(lengths(&spans).iter().all(|length| *length <= LONGEST));
    assert_seamless(&spans, 39_000);
}

#[test]
fn a_file_without_a_voice_has_no_blocks() {
    assert_eq!(divided(&[]), []);
    assert_eq!(divided(&[(500, None)]), []);
    assert_eq!(divided(&[(10, None)]), []);
}
