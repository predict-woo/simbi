//! What a link in a note points at.

use std::ops::Range;

use fdl_core::{
    editor::core::Core,
    model::{BlockId, Marks},
};

/// The scheme the engine gives a `[[target]]` link.
const NOTE_SCHEME: &str = "quiet-wiki:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkTarget<'a> {
    /// `[[target]]`, such as the `[[12:34]]` of a moment in the recording.
    Note(&'a str),
    Url(&'a str),
}

impl<'a> LinkTarget<'a> {
    pub fn parse(link: &'a str) -> Self {
        match link.strip_prefix(NOTE_SCHEME) {
            Some(inside) => Self::Note(target_and_shown(inside).0),
            None => Self::Url(link),
        }
    }
}

/// Where `[[inside]]` leads and what it says, which differ in `[[target|shown]]`.
pub(crate) fn target_and_shown(inside: &str) -> (&str, &str) {
    inside.split_once('|').unwrap_or((inside, inside))
}

/// Puts the link `[[inside]]` in place of `range`, with the caret behind it.
pub(crate) fn insert_note_link(core: &mut Core, block: BlockId, range: Range<usize>, inside: &str) {
    // As the format of what comes next, so that one undo takes the text back with its link.
    core.pending_marks = Some(Marks { link: Some(format!("{NOTE_SCHEME}{inside}")), ..Marks::default() });
    core.replace_in_block(block, range, target_and_shown(inside).1);
}

/// The `[[inside]]` at the end of `text`, which someone is typing.
pub(crate) fn typed_note_link(text: &str) -> Option<(Range<usize>, &str)> {
    let start = text.strip_suffix("]]")?.rfind("[[")?;
    let inside = &text[start + 2..text.len() - 2];
    (!inside.contains(['[', ']', '\n'])).then_some((start..text.len(), inside))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_complete_with_its_second_bracket() {
        assert_eq!(typed_note_link("at [[12:34]]"), Some((3..12, "12:34")));
        assert_eq!(typed_note_link("[[a]] and [[b|c]]"), Some((10..17, "b|c")));
        for text in ["[[12:34]", "12:34]]", "[[a] b]]", ""] {
            assert_eq!(typed_note_link(text), None, "{text}");
        }
    }

    #[test]
    fn a_double_bracket_link_is_told_apart_from_a_url() {
        assert_eq!(LinkTarget::parse("quiet-wiki:12:34"), LinkTarget::Note("12:34"));
        assert_eq!(LinkTarget::parse("quiet-wiki:12:34|the launch"), LinkTarget::Note("12:34"));
        assert_eq!(LinkTarget::parse("https://example.com"), LinkTarget::Url("https://example.com"));
    }
}
