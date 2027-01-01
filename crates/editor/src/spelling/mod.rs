//! Words that may be misspelled, and what they could be instead.

mod checker;

use std::ops::Range;

pub(crate) use checker::{Checker, Findings};

/// The marks of `old` that still make sense in `new`: the ones before and after what was
/// changed, moved along with their words. What was changed has to be checked again.
pub(crate) fn carried_over(mistakes: &[Range<usize>], old: &str, new: &str) -> Vec<Range<usize>> {
    let same_start: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
    let longest = old.len().min(new.len()) - same_start;
    let mut same_end = 0;
    for (a, b) in old.chars().rev().zip(new.chars().rev()) {
        if a != b || same_end + a.len_utf8() > longest {
            break;
        }
        same_end += a.len_utf8();
    }
    let changed = same_start..old.len() - same_end;
    let moved = |mistake: &Range<usize>| {
        if mistake.end <= changed.start {
            Some(mistake.clone())
        } else if mistake.start >= changed.end {
            Some(mistake.start + new.len() - old.len()..mistake.end + new.len() - old.len())
        } else {
            None
        }
    };
    // Letters added right before or after a word make it another one.
    let is_whole = |word: &Range<usize>| {
        !new[..word.start].ends_with(char::is_alphanumeric) && !new[word.end..].starts_with(char::is_alphanumeric)
    };
    mistakes.iter().filter_map(moved).filter(is_whole).collect()
}

/// Whether `word` belongs to the name of a file or something else that isn't prose, like
/// `note.md`, `src/main` or `user_id`.
pub(crate) fn is_part_of_name(text: &str, word: &Range<usize>) -> bool {
    let before = text[..word.start].rsplit(char::is_whitespace).next().unwrap_or_default();
    let after = text[word.end..].split(char::is_whitespace).next().unwrap_or_default();
    let whole = &text[word.start - before.len()..word.end + after.len()];
    whole.trim_matches(|c: char| !c.is_alphanumeric()).contains(['.', '/', '\\', '_', '@'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str, ranges: &[Range<usize>]) -> Vec<String> {
        ranges.iter().map(|range| text[range.clone()].to_owned()).collect()
    }

    #[test]
    fn marks_stay_with_their_words_while_someone_types_next_to_them() {
        let old = "teh cat and hte dog";
        let mistakes = [0..3, 12..15];
        for new in ["teh cat and also hte dog", "teh cat hte dog", "teh cat and hte", "teh c\u{e4}t and hte dog"] {
            assert_eq!(words(new, &carried_over(&mistakes, old, new)), ["teh", "hte"], "{new}");
        }
    }

    #[test]
    fn a_word_that_is_being_changed_loses_its_mark() {
        let (old, mistakes) = ("teh cat and hte dog", [0..3, 12..15]);
        for (new, left) in [
            ("the cat and hte dog", vec!["hte"]),
            ("tehx cat and hte dog", vec!["hte"]),
            ("teh cat andhte dog", vec!["teh"]),
            ("teh cat and h dog", vec!["teh"]),
            ("", vec![]),
        ] {
            assert_eq!(words(new, &carried_over(&mistakes, old, new)), left, "{new}");
        }
    }

    #[test]
    fn names_are_told_from_words() {
        let is_name = |text: &str, word: &str| {
            let start = text.find(word).unwrap();
            is_part_of_name(text, &(start..start + word.len()))
        };
        for name in ["see note.md, please", "(src/mdd/x)", "a\u{a0}my_mdd", "me@mdd"] {
            assert!(is_name(name, "md"), "{name}");
        }
        for prose in ["teh", "So teh.", "(teh)", "\u{201e}teh\u{201c}, he said", "well-teh", "teh\nnote.md", "teh..."] {
            assert!(!is_name(prose, "teh"), "{prose}");
        }
    }
}
