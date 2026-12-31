//! Syntax colors for code blocks, from bat's collection of grammars.
//!
//! Grammars name what they match with scopes such as `keyword.control.rust`.
//! Those are turned into the names a gpui-kit theme gives colors to, so code
//! follows the theme of the app.

use std::{ops::Range, sync::LazyLock};

use gpui_kit::{App, HighlightStyle, component::ActiveTheme as _};
use syntect::{
    parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Scope prefixes and the theme's name for them. The first match counts.
const NAMES: &[(&str, &str)] = &[
    ("comment", "comment"),
    ("punctuation.definition.comment", "comment"),
    ("punctuation.definition.string", "string"),
    ("string.regexp", "string.regex"),
    ("constant.character.escape", "string.escape"),
    ("string", "string"),
    ("constant.numeric", "number"),
    ("constant.language.boolean", "boolean"),
    ("constant", "constant"),
    ("entity.name.function", "function"),
    ("support.function", "function"),
    ("variable.function", "function"),
    ("entity.name.tag", "tag"),
    ("entity.other.attribute-name", "attribute"),
    ("entity.name", "type"),
    ("support.type", "type"),
    ("support.class", "type"),
    ("storage.type", "keyword"),
    ("storage", "keyword"),
    ("keyword.operator", "operator"),
    ("keyword", "keyword"),
    ("variable.parameter", "variable"),
    ("punctuation", "punctuation"),
];

/// Named ranges of `code`, in order. Empty for a language nobody knows.
pub(crate) fn names(language: &str, code: &str) -> Vec<(Range<usize>, &'static str)> {
    let Some(syntax) = find(language) else { return Vec::new() };
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut names: Vec<(Range<usize>, &'static str)> = Vec::new();
    let mut start = 0;
    for line in LinesWithEndings::from(code) {
        // A line the grammar chokes on keeps the scopes of the one before it.
        let operations = parser.parse_line(line, &SYNTAXES).unwrap_or_default();
        let mut at = 0;
        for (end, operation) in operations.iter().map(|(end, op)| (*end, Some(op))).chain([(line.len(), None)]) {
            if let Some(name) = name(&scopes).filter(|_| end > at) {
                match names.last_mut() {
                    Some((last, same)) if last.end == start + at && *same == name => last.end = start + end,
                    _ => names.push((start + at..start + end, name)),
                }
            }
            if let Some(operation) = operation {
                let _ = scopes.apply(operation);
            }
            at = end;
        }
        start += line.len();
    }
    names
}

/// The theme's styles for [`names`].
pub(crate) fn styles(names: &[(Range<usize>, &'static str)], cx: &App) -> Vec<(Range<usize>, HighlightStyle)> {
    let theme = &cx.theme().highlight_theme;
    names.iter().filter_map(|(range, name)| Some((range.clone(), theme.style(name)?))).collect()
}

fn find(language: &str) -> Option<&'static SyntaxReference> {
    let language = language.trim();
    SYNTAXES.find_syntax_by_token(language).filter(|syntax| syntax.name != "Plain Text")
}

/// The name of the innermost scope that has one.
fn name(scopes: &ScopeStack) -> Option<&'static str> {
    scopes.scopes.iter().rev().find_map(|scope| {
        let scope = scope.build_string();
        NAMES.iter().find(|(prefix, _)| scope.starts_with(prefix)).map(|(_, name)| *name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_named_by_what_it_is() {
        let code = "fn main() { let x = \"hi\"; } // done";
        let named = names("rust", code);
        let name_of = |part: &str| {
            let at = code.find(part).expect("part of the code");
            named.iter().find(|(range, _)| range.contains(&at)).map(|(_, name)| *name)
        };
        assert_eq!(name_of("main"), Some("function"));
        assert_eq!(name_of("let"), Some("keyword"));
        assert_eq!(name_of("\"hi\""), Some("string"));
        assert_eq!(name_of("hi"), Some("string"));
        assert_eq!(name_of("// done"), Some("comment"));
    }

    #[test]
    fn an_unknown_language_is_left_plain() {
        assert!(names("no such language", "let x = 1").is_empty());
        assert!(names("", "let x = 1").is_empty());
    }
}
