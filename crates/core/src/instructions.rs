//! What each Codex thread is told to do, in files the user can edit.
//!
//! They are Markdown files at the top of the notes folder, written once with
//! Simbi's own text and the user's from then on. The parts that change are
//! `{{ variables }}`, which can be moved around freely.

use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use crate::Home;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Instructions {
    /// Corrects a transcript while it is being recorded.
    Fixer,
    /// Turns an attached file into Markdown. Variables: `file`, its name in
    /// `files/`, and `anydoc`, the path of the bundled converter.
    Ingest,
    /// Opens the chat about a note. Variables: `note_path`, the note's path in the
    /// notes folder, and `files`, a sentence about what the note holds.
    Chat,
    /// Writes the AI notes.
    Summary,
    /// Names a note.
    Title,
    /// Ground rules for any agent in the notes folder. Codex reads them by itself.
    Agents,
}

impl Instructions {
    /// In the order Settings lists them.
    pub const ALL: [Self; 6] = [Self::Fixer, Self::Ingest, Self::Chat, Self::Summary, Self::Title, Self::Agents];

    pub fn file_name(self) -> &'static str {
        match self {
            Self::Fixer => "FIXER.md",
            Self::Ingest => "INGEST.md",
            Self::Chat => "CHAT.md",
            Self::Summary => "SUMMARY.md",
            Self::Title => "TITLE.md",
            Self::Agents => "AGENTS.md",
        }
    }

    /// What Settings calls them.
    pub fn title(self) -> &'static str {
        match self {
            Self::Fixer => "Transcript fixer",
            Self::Ingest => "File converter",
            Self::Chat => "Note chat",
            Self::Summary => "AI notes",
            Self::Title => "Note title",
            Self::Agents => "All agents",
        }
    }

    /// The variables that are filled in. Others are left as they are.
    pub fn variables(self) -> &'static [&'static str] {
        match self {
            Self::Ingest => &["file", "anydoc"],
            Self::Chat => &["note_path", "files"],
            Self::Fixer | Self::Summary | Self::Title | Self::Agents => &[],
        }
    }

    /// Simbi's own text.
    pub fn default_text(self) -> &'static str {
        match self {
            Self::Fixer => include_str!("../instructions/fixer.md"),
            Self::Ingest => include_str!("../instructions/ingest.md"),
            Self::Chat => include_str!("../instructions/chat.md"),
            Self::Summary => include_str!("../instructions/summary.md"),
            Self::Title => include_str!("../instructions/title.md"),
            // Not called agents.md: tools would take it for instructions about this code.
            Self::Agents => include_str!("../instructions/all-agents.md"),
        }
    }

    pub fn path(self, home: &Home) -> PathBuf {
        home.root().join(self.file_name())
    }

    /// The current text. A missing or blank file counts as Simbi's own text, so
    /// deleting it is a reset and no agent ever runs without instructions.
    pub fn text(self, home: &Home) -> String {
        fs::read_to_string(self.path(home))
            .ok()
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| self.default_text().to_owned())
    }

    /// The current text with its variables filled in.
    pub fn resolve(self, home: &Home, variables: &[(&str, &str)]) -> String {
        render(&self.text(home), variables)
    }
}

/// Fills in every `{{ name }}`, with or without the spaces. Unknown names stay
/// visible rather than vanish, and values are inserted exactly as they are.
pub fn render(template: &str, variables: &[(&str, &str)]) -> String {
    let mut rendered = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once("{{") {
        rendered.push_str(before);
        let filled = after.split_once("}}").and_then(|(name, after)| {
            let (_, value) = variables.iter().find(|(variable, _)| *variable == name.trim())?;
            Some((value, after))
        });
        if let Some((value, after)) = filled {
            rendered.push_str(value);
            rest = after;
        } else {
            // Move on by one brace only, for the sake of "{{{ name }}".
            rendered.push('{');
            rest = &rest[before.len() + 1..];
        }
    }
    rendered + rest
}

/// A short hash that tells one instruction text from another. A thread that was
/// started with a different text is replaced instead of resumed.
pub fn fingerprint(text: &str) -> String {
    Sha256::digest(text)[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn temporary_home() -> (TempDir, Home) {
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path());
        (folder, home)
    }

    #[test]
    fn variables_are_filled_in_with_and_without_spaces() {
        let text = render("Convert files/{{ file }} to context/{{file}}.md", &[("file", "slides.pdf")]);
        assert_eq!(text, "Convert files/slides.pdf to context/slides.pdf.md");
        assert_eq!(render("{{{ file }}} {{", &[("file", "x")]), "{x} {{");
    }

    #[test]
    fn unknown_variables_stay_as_they_are() {
        assert_eq!(render("keep {{ mystery }} as is", &[("file", "x")]), "keep {{ mystery }} as is");
    }

    #[test]
    fn values_are_inserted_literally() {
        assert_eq!(render("name: {{ file }}", &[("file", "a$0\\b (1).pdf")]), "name: a$0\\b (1).pdf");
        let variables = [("file", "{{ anydoc }}"), ("anydoc", "tool")];
        assert_eq!(render("{{ file }}", &variables), "{{ anydoc }}", "a value is not a template");
    }

    #[test]
    fn a_missing_file_means_the_default_text() {
        let (_folder, home) = temporary_home();
        assert_eq!(Instructions::Fixer.text(&home), Instructions::Fixer.default_text());
    }

    #[test]
    fn a_blank_file_means_the_default_text_too() {
        let (_folder, home) = temporary_home();
        fs::write(Instructions::Fixer.path(&home), "\n  \n").unwrap();
        assert_eq!(Instructions::Fixer.text(&home), Instructions::Fixer.default_text());
    }

    #[test]
    fn the_users_text_wins() {
        let (_folder, home) = temporary_home();
        fs::write(Instructions::Fixer.path(&home), "my custom fixer rules").unwrap();
        assert_eq!(Instructions::Fixer.text(&home), "my custom fixer rules");
    }

    #[test]
    fn the_users_text_gets_its_variables_filled_in() {
        let (_folder, home) = temporary_home();
        fs::write(Instructions::Chat.path(&home), "Note {{ note_path }}: {{ files }}").unwrap();
        let text = Instructions::Chat.resolve(&home, &[("note_path", "Work/Standup"), ("files", "No files.")]);
        assert_eq!(text, "Note Work/Standup: No files.");
    }

    #[test]
    fn a_fingerprint_is_the_start_of_the_texts_sha_256() {
        assert_eq!(fingerprint("abc"), "ba7816bf8f01cfea");
        assert_ne!(fingerprint("abc"), fingerprint("abd"));
    }

    #[test]
    fn every_variable_appears_in_its_default_text() {
        assert_eq!(Instructions::Ingest.variables(), ["file", "anydoc"]);
        assert_eq!(Instructions::Chat.variables(), ["note_path", "files"]);
        for file in Instructions::ALL {
            for variable in file.variables() {
                assert!(file.default_text().contains(&format!("{{{{ {variable} }}}}")), "{variable}");
            }
        }
    }

    #[test]
    fn title_instructions_have_no_variables() {
        assert_eq!(Instructions::Title.file_name(), "TITLE.md");
        assert_eq!(Instructions::Title.title(), "Note title");
        assert!(Instructions::Title.variables().is_empty());
        assert!(Instructions::ALL.contains(&Instructions::Title));
    }

    #[test]
    fn summary_instructions_explain_citations_and_follow_the_copy_rules() {
        assert_eq!(Instructions::Summary.file_name(), "SUMMARY.md");
        assert_eq!(Instructions::Summary.title(), "AI notes");
        assert!(Instructions::Summary.variables().is_empty());
        assert!(Instructions::ALL.contains(&Instructions::Summary));
        assert!(Instructions::Summary.default_text().contains("[["));
        assert!(!Instructions::Summary.default_text().contains('\u{2014}'));
    }

    #[test]
    fn every_default_text_tells_the_agent_to_stay_in_scope() {
        for file in Instructions::ALL {
            assert!(file.default_text().contains("unless the user explicitly asks"), "{file:?}");
        }
    }

    #[test]
    fn default_texts_end_without_a_line_break() {
        // Editors like to add one. It would change the fingerprint and with it retire
        // the saved threads of every note.
        for file in Instructions::ALL {
            assert_eq!(file.default_text().trim_end(), file.default_text(), "{file:?}");
        }
    }

    #[test]
    fn the_default_ingest_text_becomes_a_runnable_command() {
        let anydoc = "/Applications/Simbi.app/Contents/Helpers/anydoc";
        let text = render(Instructions::Ingest.default_text(), &[("file", "deck.pptx"), ("anydoc", anydoc)]);
        assert!(text.contains(&format!("\"{anydoc}\" \"files/deck.pptx\"")));
        assert!(text.contains("context/deck.pptx.md"));
        assert!(!text.contains("{{"));
    }
}
