//! A Markdown file as the engine's document, and the document as the file.
//!
//! The engine writes a block that has not changed exactly as the file has it,
//! so opening and saving a note never reflows what its author wrote.

use std::path::{Path, PathBuf};

use fdl_core::{
    markdown::{Options, front_matter, parse_file, write_file_with},
    model::Document,
};

/// The text a document was read from, which it is written back against.
pub(crate) struct Source {
    text: String,
    /// The folder relative image paths start from.
    folder: PathBuf,
    has_variables: bool,
}

impl Source {
    pub fn new(folder: impl Into<PathBuf>, has_variables: bool) -> Self {
        Self { text: String::new(), folder: folder.into(), has_variables }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_folder(&mut self, folder: PathBuf) {
        self.folder = folder;
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn read(&mut self, text: &str) -> Document {
        self.text = text.to_owned();
        // The engine shows a title above the body, which a note does not have:
        // it needs one only so that the caret never starts there.
        parse_file(text, "note", Some(&self.folder))
    }

    /// The document as Markdown, which later writes are then made against.
    pub fn write(&mut self, document: &Document) -> &str {
        let (front, _) = front_matter(&self.text);
        let options = Options {
            in_place: true,
            file: true,
            base: Some(&self.folder),
            original: Some(&self.text),
            ..Options::default()
        };
        let mut text = write_file_with(document, front, &options).text;
        if self.has_variables {
            text = unescape_variables(&text);
        }
        self.text = text;
        &self.text
    }
}

/// Takes back the escapes the engine put inside `{{ note_path }}`, where they
/// would change the variable's name.
fn unescape_variables(text: &str) -> String {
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

/// Where the `{{ … }}` of one block's text are.
pub(crate) fn variable_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut at = 0;
    while let Some((before, inside, _)) = next_variable(&text[at..]) {
        let start = at + before.len();
        at = start + inside.len();
        ranges.push(start..at);
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use fdl_core::editor::core::{Core, Pos, Selection};

    const NOTE: &str = "# Weekly sync\n\nSome *text* with $x^2$ and [[12:34]].\n\n* star list\n    * nested\n\
                        - [ ] todo\n\n<!-- a comment -->\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n";

    fn round_trip(text: &str) -> String {
        let mut source = Source::new("/notes", false);
        let document = source.read(text);
        source.write(&document).to_owned()
    }

    #[test]
    fn an_untouched_note_is_written_back_byte_for_byte() {
        for text in [
            NOTE,
            "",
            "one line, no newline",
            "\n\nblank lines first\n\n\n\nand between\n",
            "---\ntags: [a]\n---\n\n# Body\n",
        ] {
            assert_eq!(round_trip(text), text);
        }
    }

    #[test]
    fn an_edit_leaves_the_other_lines_as_they_were() {
        let mut source = Source::new("/notes", false);
        let mut core = Core::new(source.read(NOTE));
        let heading = core.doc.blocks[0].id;
        core.sel = Selection::caret(Pos::new(heading, "Weekly".len()));
        core.insert_text(" team");
        assert_eq!(source.write(&core.doc), NOTE.replace("Weekly sync", "Weekly team sync"));
    }

    #[test]
    fn a_variable_keeps_its_name_when_its_line_is_edited() {
        let mut source = Source::new("/notes", true);
        let mut core = Core::new(source.read("Read {{ note_path }} and {{ my_notes }}.\n"));
        core.sel = Selection::caret(Pos::new(core.doc.blocks[0].id, 0));
        core.insert_text("Please. ");
        assert_eq!(source.write(&core.doc), "Please. Read {{ note_path }} and {{ my_notes }}.\n");
    }

    #[test]
    fn variables_are_found_within_a_line() {
        assert_eq!(variable_ranges("a {{ b }} c {{d}}"), vec![2..9, 12..17]);
        assert!(variable_ranges("{{ open\nclose }}").is_empty());
    }
}
