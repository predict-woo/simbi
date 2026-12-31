use std::time::Duration;

use simbi_core::{AgentRole, NoteFolder};

use super::{JobError, Jobs, OneOff};
use crate::thread::Access;

const LIMIT: Duration = Duration::from_secs(180);

/// In characters.
const MAX_LENGTH: usize = 64;

impl Jobs {
    /// Thinks of a title for a note, which can be used as the name of its folder. The
    /// agent only reads.
    pub async fn suggest_title(&self, note: &NoteFolder) -> Result<String, JobError> {
        let job = OneOff {
            role: AgentRole::Title,
            name: format!("[simbi] title: {}", note.name()),
            folder: note.path(),
            access: Access::ReadOnly,
            instructions: &AgentRole::Title.instructions().text(&self.home),
            limit: LIMIT,
        };
        let reply = self.run(job, |_| {}).await?;
        reply.as_deref().and_then(title_in).ok_or(JobError::NoResult)
    }
}

/// The title in the agent's reply, made safe for a folder name. `None` when nothing
/// usable is left of it.
fn title_in(reply: &str) -> Option<String> {
    let line = without_code_fence(reply.trim()).trim().lines().next()?;
    let title = without_quotes(line).replace('/', "-").replace(':', " ");
    // A leading dot would hide the folder.
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = shortened(title.trim_start_matches('.').trim());
    title.contains(char::is_alphanumeric).then(|| title.to_owned())
}

fn without_code_fence(reply: &str) -> &str {
    let Some(fenced) = reply.strip_prefix("```") else { return reply };
    let code = fenced.split_once("```").map_or(fenced, |(code, _)| code);
    // The rest of the opening line names a language, unless it is all there is.
    match code.split_once('\n') {
        Some((_, code)) if !code.trim().is_empty() => code,
        _ => code,
    }
}

fn without_quotes(line: &str) -> &str {
    const QUOTES: [(char, char); 5] = [('"', '"'), ('\'', '\''), ('“', '”'), ('‘', '’'), ('`', '`')];

    let mut line = line.trim();
    while let Some(quoted) = QUOTES.iter().find_map(|&(open, close)| line.strip_prefix(open)?.strip_suffix(close)) {
        line = quoted.trim();
    }
    line
}

/// At most [`MAX_LENGTH`] characters, cut between two words if there are any.
fn shortened(title: &str) -> &str {
    let Some((end, next)) = title.char_indices().nth(MAX_LENGTH) else { return title };
    let start = &title[..end];
    match start.rsplit_once(' ') {
        Some((words, _)) if next != ' ' => words,
        _ => start,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Fixture;
    use super::*;

    fn title(reply: &str) -> String {
        title_in(reply).unwrap()
    }

    #[tokio::test]
    async fn the_reply_is_the_title_and_the_agent_cannot_write() {
        let Fixture { jobs, server, note, .. } = &Fixture::new();
        server.end_next_turn(Some("\"Q3 Budget: Review\""));
        assert_eq!(jobs.suggest_title(note).await.unwrap(), "Q3 Budget Review");
        assert_eq!(server.requests("thread/start")[0]["sandbox"], "read-only");
        assert_eq!(server.requests("turn/start")[0].get("sandboxPolicy"), None);
    }

    #[tokio::test]
    async fn without_a_usable_reply_there_is_no_title() {
        let Fixture { jobs, server, note, .. } = &Fixture::new();
        for reply in [None, Some("...")] {
            server.end_next_turn(reply);
            assert!(matches!(jobs.suggest_title(note).await, Err(JobError::NoResult)));
        }
        server.end_next_turn(Some("FAILED: transcript too thin"));
        assert!(matches!(jobs.suggest_title(note).await, Err(JobError::GaveUp(_))));
    }

    #[test]
    fn only_the_first_line_counts() {
        assert_eq!(title("  Q3 Budget Review \n"), "Q3 Budget Review");
        assert_eq!(title("Design Sync\nI chose this because…"), "Design Sync");
    }

    #[test]
    fn quotes_and_code_fences_around_it_are_removed() {
        for reply in [
            "\"Design Sync\"",
            "'Design Sync'",
            "“Design Sync”",
            "‘Design Sync’",
            "`Design Sync`",
            "\"` Design Sync `\"",
            "```\nDesign Sync\n```",
            "```text\nDesign Sync\n```",
            "```Design Sync```",
            "```Design Sync\n```",
        ] {
            assert_eq!(title(reply), "Design Sync", "{reply}");
        }
        assert_eq!(title("The \"new\" plan"), "The \"new\" plan");
    }

    #[test]
    fn it_is_made_safe_for_a_folder_name() {
        assert_eq!(title("A/B Testing Results"), "A-B Testing Results");
        assert_eq!(title("Budget: Q3 Review"), "Budget Q3 Review");
        assert_eq!(title(".hidden name"), "hidden name");
    }

    #[test]
    fn replies_without_a_letter_or_digit_are_no_title() {
        for reply in ["", "   \n\n", "\"\"", "...", "\"", "```\n```"] {
            assert_eq!(title_in(reply), None, "{reply}");
        }
    }

    #[test]
    fn a_long_title_is_cut_between_words() {
        assert_eq!(title(&"word ".repeat(40)), "word ".repeat(12) + "word");
        assert_eq!(title(&"longer ".repeat(40)), "longer ".repeat(8) + "longer");
        assert_eq!(title(&"회".repeat(80)), "회".repeat(64), "or anywhere if there is only one");
    }
}
