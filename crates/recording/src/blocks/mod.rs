//! How an imported file is divided into pieces to transcribe.
//!
//! Unlike a live recording the whole file is known, so the pieces can be long, and
//! long ones are split at the best pause. The same frames always give the same blocks.

use std::cmp::Reverse;
use std::ops::Range;

use crate::cut::{LONG_SILENCE, PRE_ROLL, SPEAKER_STABLE};
use crate::speech::Frame;

/// 5 minutes. ChatGPT silently drops the end of what is much longer than 6 minutes
/// (measured on 2026-08-21).
const LONGEST: usize = 3_750;

/// Which pauses a long block may be split at: at least so many frames, and at least
/// so many percent of the block away from its ends. The second is for when the first
/// finds nothing.
const SPLITS: [(usize, usize); 2] = [(4, 25), (2, 10)];

/// A part of a file's timeline. Silence at its start and end isn't listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Span {
    Block(Block),
    /// A long silence. It stays in the recording but is never transcribed.
    Gap(Range<usize>),
}

/// What one speaker says without a long silence: one upload and one cue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub frames: Range<usize>,
    pub speaker: usize,
}

/// Divides a file into blocks of at most 5 minutes, and the gaps between them.
pub fn divide(frames: &[Frame]) -> Vec<Span> {
    let silences = silences(frames);
    let mut spans = Vec::new();
    let mut end_of_last = None;
    for region in regions(frames, &silences) {
        if let Some(end) = end_of_last.filter(|end| *end < region.start) {
            spans.push(Span::Gap(end..region.start));
        }
        end_of_last = Some(region.end);
        for turn in turns(frames, region) {
            split(turn, &silences, &mut |block| spans.push(Span::Block(block)));
        }
    }
    spans
}

/// Every run of frames without a voice, as long as possible.
fn silences(frames: &[Frame]) -> Vec<Range<usize>> {
    runs(frames, 0, |frame| frame.voice).filter_map(|(voice, run)| (!voice).then_some(run)).collect()
}

/// Neighboring frames with the same `key`, together. Frames count from `start`.
fn runs<K: PartialEq>(
    frames: &[Frame],
    start: usize,
    key: impl Fn(&Frame) -> K + Copy,
) -> impl Iterator<Item = (K, Range<usize>)> {
    let runs = frames.chunk_by(move |a, b| key(a) == key(b));
    runs.scan(start, move |at, run| {
        let start = *at;
        *at += run.len();
        Some((key(&run[0]), start..*at))
    })
}

/// The stretches between long silences, each with a second of the silence around it.
fn regions(frames: &[Frame], silences: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut regions = Vec::new();
    let mut start = 0;
    let end = frames.len()..frames.len();
    for silence in silences.iter().filter(|silence| silence.len() >= LONG_SILENCE).chain([&end]) {
        let region = start..silence.start;
        start = silence.end;
        if frames[region.clone()].iter().any(|frame| frame.voice) {
            let before = if region.start > 0 { PRE_ROLL } else { 0 };
            let after = if region.end < frames.len() { PRE_ROLL } else { 0 };
            regions.push(region.start - before..region.end + after);
        }
    }
    regions
}

/// One block for each turn of a speaker. Someone new has to be heard as long as in a
/// live recording to take over. Until anyone is heard, the first speaker has the turn.
fn turns(frames: &[Frame], region: Range<usize>) -> Vec<Block> {
    let mut turns = Vec::new();
    let mut start = region.start;
    let mut current = None;
    for (dominant, run) in runs(&frames[region.clone()], region.start, Frame::dominant) {
        let Some(speaker) = dominant else { continue };
        match current {
            None => current = Some(speaker),
            Some(before) if before != speaker && run.len() >= SPEAKER_STABLE => {
                turns.push(Block { frames: start..run.start, speaker: before });
                start = run.start;
                current = Some(speaker);
            }
            Some(_) => {}
        }
    }
    turns.push(Block { frames: start..region.end, speaker: current.unwrap_or(0) });
    turns
}

/// Splits a block that is too long at its longest pause near the middle, again and
/// again. Without any pause it is chopped into equal parts.
fn split(block: Block, silences: &[Range<usize>], done: &mut impl FnMut(Block)) {
    let Block { frames, speaker } = block;
    let length = frames.len();
    if length <= LONGEST {
        return done(Block { frames, speaker });
    }
    let best = SPLITS.iter().find_map(|&(shortest, margin)| {
        let near_middle = frames.start + (length * margin).div_ceil(100)..=frames.start + length * (100 - margin) / 100;
        silences
            .iter()
            .filter(|silence| silence.start >= frames.start && silence.end <= frames.end)
            .filter(|silence| silence.len() >= shortest && near_middle.contains(&middle(silence)))
            .max_by_key(|silence| {
                (silence.len(), Reverse(middle(silence).abs_diff(middle(&frames))), Reverse(silence.start))
            })
    });
    match best.map(middle) {
        Some(cut) => {
            split(Block { frames: frames.start..cut, speaker }, silences, done);
            split(Block { frames: cut..frames.end, speaker }, silences, done);
        }
        None => {
            let part = length.div_ceil(length.div_ceil(LONGEST));
            for start in frames.clone().step_by(part) {
                done(Block { frames: start..frames.end.min(start + part), speaker });
            }
        }
    }
}

fn middle(frames: &Range<usize>) -> usize {
    usize::midpoint(frames.start, frames.end)
}

#[cfg(test)]
mod tests;
