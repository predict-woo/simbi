//! `{{ names }}`, which stand for something else once an agent is given the text.

use std::ops::Range;

/// Where the variables of one block's text are.
pub(crate) fn variable_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut at = 0;
    while let Some((before, inside, _)) = next_variable(&text[at..]) {
        let start = at + before.len();
        at = start + inside.len();
        ranges.push(start..at);
    }
    ranges
}

/// Takes back the escapes the engine put inside `{{ note_path }}`, where they
/// would change the variable's name.
pub(crate) fn unescape_variables(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, inside, after)) = next_variable(rest) {
        out.push_str(before);
        out.extend(inside.chars().filter(|c| *c != '\\'));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The first `{{ … }}` on one line of `text`, with what is around it.
fn next_variable(text: &str) -> Option<(&str, &str, &str)> {
    let mut from = 0;
    while let Some(open) = text[from..].find("{{").map(|at| from + at) {
        let line_end = text[open..].find('\n').map_or(text.len(), |at| open + at);
        if let Some(close) = text[open..line_end].find("}}").map(|at| open + at + 2) {
            return Some((&text[..open], &text[open..close], &text[close..]));
        }
        from = line_end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_are_found_within_a_line() {
        assert_eq!(variable_ranges("a {{ b }} c {{d}}"), vec![2..9, 12..17]);
        assert!(variable_ranges("{{ open\nclose }}").is_empty());
    }

    #[test]
    fn only_the_escapes_inside_variables_are_taken_back() {
        assert_eq!(unescape_variables(r"a\_b {{ note\_path }} c\_d"), r"a\_b {{ note_path }} c\_d");
    }
}
