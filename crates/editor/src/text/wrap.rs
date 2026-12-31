//! Where a line of text breaks into rows.

use std::ops::Range;

use unicode_linebreak::linebreaks;
use unicode_segmentation::UnicodeSegmentation;

/// Breaks `text` into rows no wider than `width`, given the x of any byte
/// offset. Spaces may hang past the edge, and a word wider than a row is cut
/// between characters.
pub(crate) fn rows(text: &str, width: f32, x: impl Fn(usize) -> f32) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let mut start = 0;
    let mut last_fit = 0;
    for (end, _) in linebreaks(text) {
        let visible = text[..end].trim_end().len().max(start);
        while x(visible) - x(start) > width {
            let cut = if last_fit > start { last_fit } else { cut_word(text, start..visible, width, &x) };
            if cut >= visible {
                break;
            }
            rows.push(start..cut);
            start = cut;
        }
        last_fit = end;
    }
    rows.push(start..text.len());
    rows
}

/// The last character boundary in `word` that still fits, or the first one if
/// not even a single character does.
fn cut_word(text: &str, word: Range<usize>, width: f32, x: &impl Fn(usize) -> f32) -> usize {
    let mut ends = text[word.clone()].grapheme_indices(true).map(|(at, g)| word.start + at + g.len());
    let first = ends.next().unwrap_or(word.end);
    ends.take_while(|end| x(*end) - x(word.start) <= width).last().unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of `text` where every character is one unit wide.
    fn broken(text: &str, width: f32) -> Vec<&str> {
        rows(text, width, |at| text[..at].chars().count() as f32).into_iter().map(|row| &text[row]).collect()
    }

    #[test]
    fn words_move_to_the_next_row_whole() {
        assert_eq!(broken("the quick brown fox", 10.), ["the quick ", "brown fox"]);
    }

    #[test]
    fn a_space_at_the_edge_does_not_start_a_row() {
        assert_eq!(broken("abcde fghij", 5.), ["abcde ", "fghij"]);
    }

    #[test]
    fn a_word_wider_than_the_row_is_cut_between_characters() {
        assert_eq!(broken("a verylongword b", 6.), ["a ", "verylo", "ngword ", "b"]);
        assert_eq!(broken("👩‍👩‍👧👩‍👩‍👧", 1.), ["👩‍👩‍👧", "👩‍👩‍👧"]);
    }

    #[test]
    fn korean_and_chinese_wrap_without_spaces_between_words() {
        assert_eq!(broken("会议记录和总结", 3.), ["会议记", "录和总", "结"]);
    }

    #[test]
    fn an_empty_line_is_one_row() {
        assert_eq!(broken("", 10.), [""]);
    }
}
