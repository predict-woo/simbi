//! What undo takes a field back to.

use std::ops::Range;

/// The text and selection a field had before (or after) one step.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Snapshot {
    pub(super) text: String,
    pub(super) sel: Range<usize>,
    pub(super) reversed: bool,
}

/// Steps a field remembers.
const UNDO_DEPTH: usize = 100;

/// A field's steps: the state before each, and those undone.
#[derive(Default)]
pub(super) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Where the caret was left by typing: the next character typed there joins that step.
    pub(super) typing_at: Option<usize>,
}

impl History {
    /// `now` is about to change at `at` (an insertion when `insert`): a new step, unless it carries on
    /// the typing just before it.
    pub(super) fn remember(&mut self, now: Snapshot, at: usize, insert: bool) {
        if insert && self.typing_at == Some(at) {
            return;
        }
        self.undo.push(now);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// ⌘Z (`back`) or ⌘⇧Z from `now`: the state to show, none with nothing to go to.
    pub(super) fn step(&mut self, back: bool, now: Snapshot) -> Option<Snapshot> {
        let to = if back { self.undo.pop() } else { self.redo.pop() }?;
        if back {
            self.redo.push(now)
        } else {
            self.undo.push(now)
        }
        self.typing_at = None;
        Some(to)
    }
}

#[cfg(test)]
mod tests {
    use super::{History, Snapshot};

    fn at(text: &str) -> Snapshot {
        Snapshot { text: text.into(), sel: text.len()..text.len(), reversed: false }
    }

    /// Typing is one step until the caret moves or something else changes the text; undo and redo
    /// go back and forth through the steps; a new step drops what was undone.
    #[test]
    fn typing_joins_one_step() {
        let mut h = History::default();
        // 「三体」 typed over with 「改过」, then 「了」 typed on: one step, back to 「三体」
        h.remember(at("三体"), 0, false);
        h.typing_at = Some(6);
        h.remember(at("改过"), 6, true);
        h.typing_at = Some(9);
        assert_eq!(h.undo.len(), 1);
        // the caret moved, then typed: a step of its own
        h.typing_at = None;
        h.remember(at("改过了"), 3, true);
        assert_eq!(h.undo.len(), 2);
        assert_eq!(h.step(true, at("改x过了")), Some(at("改过了")));
        assert_eq!(h.step(true, at("改过了")), Some(at("三体")));
        assert_eq!(h.step(true, at("三体")), None);
        assert_eq!(h.step(false, at("三体")), Some(at("改过了")));
        // a new step: the redo is gone
        h.remember(at("改过了"), 0, false);
        assert_eq!(h.step(false, at("")), None);
    }
}
