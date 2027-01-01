//! Keeps `[[targets]]` and the links they stand for in step while someone is writing.

use std::ops::Range;

use fdl_core::{
    editor::core::{Core, Pos, Selection},
    model::{Marks, RichText},
};

use crate::links::{NOTE_SCHEME, target_and_shown};

/// A piece of text that should be a link, or another one than it is.
struct Correction {
    /// What the link takes the place of.
    replaced: Range<usize>,
    /// The part of it that the link shows.
    shown: Range<usize>,
    marks: Marks,
}

/// Follows up on a change to the line with the caret. It doesn't matter which key completed a
/// target: the brackets may be there before what is between them, and a link leads to another
/// target once its text says so.
pub(crate) fn link_targets(core: &mut Core, is_known: fn(&str) -> bool) {
    let Pos { block, offset: mut caret } = core.sel.head;
    // Code is literal.
    if core.is_code(block) || !core.sel.is_collapsed() {
        return;
    }
    while let Some(text) = core.text_of(block)
        && let Some(correction) = unlinked(text, is_known).or_else(|| changed(text, caret, is_known))
    {
        let Correction { replaced, shown, marks } = correction;
        let content = text.text[shown.clone()].to_owned();
        if caret > replaced.start {
            let behind = caret.saturating_sub(replaced.end);
            caret = replaced.start + (caret.clamp(shown.start, shown.end) - shown.start) + behind;
        }
        // As the format of what comes next, so that it is one step to undo.
        core.pending_marks = Some(marks);
        core.replace_in_block(block, replaced, &content);
        core.sel = Selection::caret(Pos::new(block, caret));
    }
}

/// The first known `[[target]]` that is only text.
fn unlinked(text: &RichText, is_known: fn(&str) -> bool) -> Option<Correction> {
    text.text.match_indices("]]").find_map(|(end, _)| {
        let start = text.text[..end].rfind("[[")?;
        let inside = &text.text[start + 2..end];
        let (target, shown) = target_and_shown(inside);
        let replaced = start..end + 2;
        let is_plain = text
            .spans()
            .filter(|(run, _)| run.start < replaced.end && replaced.start < run.end)
            .all(|(_, marks)| marks.link.is_none() && !marks.code);
        (is_plain && is_known(target) && !shown.is_empty()).then(|| {
            let shown = end - shown.len()..end;
            Correction { marks: link(text, &shown, inside), replaced, shown }
        })
    })
}

/// The first link to a known target that says another one by now. What was typed right behind it
/// counts as well, although it doesn't belong to the link by itself.
fn changed(text: &RichText, caret: usize, is_known: fn(&str) -> bool) -> Option<Correction> {
    text.spans().find_map(|(run, marks)| {
        let target = marks.link.as_deref()?.strip_prefix(NOTE_SCHEME).filter(|target| is_known(target))?;
        let with_typed = run.start..run.end.max(caret);
        let shown = [with_typed, run].into_iter().find(|range| is_known(&text.text[range.clone()]))?;
        let says = &text.text[shown.clone()];
        (says != target).then(|| Correction { marks: link(text, &shown, says), replaced: shown.clone(), shown })
    })
}

/// The format of `range` as the link `[[inside]]`.
fn link(text: &RichText, range: &Range<usize>, inside: &str) -> Marks {
    let marks = text.spans().find(|(run, _)| run.contains(&range.start)).map(|(_, marks)| marks.clone());
    Marks { link: Some(format!("{NOTE_SCHEME}{inside}")), ..marks.unwrap_or_default() }
}
