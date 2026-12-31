use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};
use std::time::Duration;

use simbi_core::note::{Conversion, ConversionStatus};
use simbi_core::{AgentRole, FileName, NoteFolder, NoteState};

use super::{JobError, Jobs, OneOff, is_written};
use crate::app_server::ServerEvent;
use crate::installation::is_executable;
use crate::thread::Access;

/// Generous, because an unusual format sends the agent looking for tools.
const LIMIT: Duration = Duration::from_secs(900);

/// A turn the user took in the thread of a finished conversion, from a viewer terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConversionTurn {
    /// The file is being worked on again. Hold the thread until the turn is over, or
    /// closing the viewer would archive it in the middle.
    Started {
        file: FileName,
        thread: String,
    },
    Ended {
        file: FileName,
    },
}

impl Jobs {
    /// Turns `files/<file>` into `context/<file>.md`. The note's state says how it is
    /// going from start to end.
    pub async fn convert(&self, note: &NoteFolder, file: &FileName) -> Result<(), JobError> {
        self.convert_with(note, file, bundled_anydoc().as_deref()).await
    }

    async fn convert_with(&self, note: &NoteFolder, file: &FileName, anydoc: Option<&Path>) -> Result<(), JobError> {
        let converting = Conversion { status: ConversionStatus::Converting, thread_id: None };
        NoteState::update(note, |state| state.conversions.insert(file.clone(), converting))?;

        // Without the bundled tool the plain name fails at once, and the instructions
        // tell the agent what to do then.
        let anydoc = anydoc.map_or("anydoc".into(), |path| path.to_string_lossy());
        let variables = [("file", file.as_str()), ("anydoc", &*anydoc)];
        let job = OneOff {
            role: AgentRole::Converter,
            name: format!("[simbi] convert: {file}"),
            folder: note.path(),
            access: Access::Write(note.path()),
            instructions: &AgentRole::Converter.instructions().resolve(&self.home, &variables),
            limit: LIMIT,
        };
        let remember = |thread: &str| record(note, file, |conversion| conversion.thread_id = Some(thread.to_owned()));
        let result = self
            .run(job, remember)
            .await
            .and_then(|_| if is_written(&note.context_file(file.as_str())) { Ok(()) } else { Err(JobError::NoResult) });
        record(note, file, |conversion| {
            conversion.status = if result.is_ok() { ConversionStatus::Done } else { ConversionStatus::Failed };
        });
        result
    }
}

/// The converter that comes with Simbi, `Contents/Helpers/anydoc` in the app that is
/// running. `None` outside of an app, as in tests.
fn bundled_anydoc() -> Option<PathBuf> {
    // Contents/MacOS/simbi
    let contents = env::current_exe().ok()?.parent()?.parent()?.to_owned();
    Some(contents.join("Helpers/anydoc")).filter(|path| is_executable(path))
}

/// Keeps the state of `note` right when the user goes on in a conversion's thread. What
/// counts afterwards is whether the converted file is there.
///
/// Files that [`Jobs::convert`] is working on belong in `converting`: their turns are
/// its own.
pub fn follow_conversion(
    event: &ServerEvent,
    note: &NoteFolder,
    converting: &HashSet<FileName>,
) -> Option<ConversionTurn> {
    let (ServerEvent::TurnStarted { thread, .. } | ServerEvent::TurnEnded { thread, .. }) = event else { return None };
    let conversions = NoteState::current(note).conversions;
    let (file, _) = conversions.into_iter().find(|(_, conversion)| conversion.thread_id.as_ref() == Some(thread))?;
    if converting.contains(&file) {
        return None;
    }
    let (status, turn) = match event {
        ServerEvent::TurnStarted { .. } => {
            (ConversionStatus::Converting, ConversionTurn::Started { file: file.clone(), thread: thread.clone() })
        }
        _ if is_written(&note.context_file(file.as_str())) => {
            (ConversionStatus::Done, ConversionTurn::Ended { file: file.clone() })
        }
        _ => (ConversionStatus::Failed, ConversionTurn::Ended { file: file.clone() }),
    };
    record(note, &file, |conversion| conversion.status = status);
    Some(turn)
}

/// Changes what the note's state says about `file`. Does nothing when the user has
/// removed the file in the meantime.
fn record(note: &NoteFolder, file: &FileName, change: impl FnOnce(&mut Conversion)) {
    let updated = NoteState::update(note, |state| {
        if let Some(conversion) = state.conversions.get_mut(file) {
            change(conversion);
        }
    });
    if let Err(error) = updated {
        tracing::error!("updating the conversion of {file} failed: {error}");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use simbi_core::Instructions;

    use super::super::tests::Fixture;
    use super::*;

    const FILE: &str = "report.docx";

    fn write_result(note: &NoteFolder) {
        fs::create_dir_all(note.context_dir()).unwrap();
        fs::write(note.context_file(FILE), "# Report").unwrap();
    }

    fn conversion(note: &NoteFolder) -> Option<(ConversionStatus, Option<String>)> {
        NoteState::load(note).unwrap().conversions.remove(&FILE.into()).map(|found| (found.status, found.thread_id))
    }

    #[tokio::test]
    async fn the_notes_state_follows_a_conversion() {
        let Fixture { jobs, server, note, .. } = &Fixture::new();
        let thread = Some("thread-1".to_owned());
        let file = FILE.into();
        let (result, ()) = tokio::join!(jobs.convert(note, &file), async {
            server.asked("turn/start", 1).await;
            assert_eq!(conversion(note), Some((ConversionStatus::Converting, thread.clone())));
            write_result(note);
            server.end_turn();
        });
        result.unwrap();
        assert_eq!(conversion(note), Some((ConversionStatus::Done, thread)));
        assert_eq!(server.requests("thread/name/set")[0]["name"], "[simbi] convert: report.docx");
    }

    #[tokio::test]
    async fn a_conversion_without_a_result_has_failed() {
        let Fixture { jobs, server, note, .. } = &Fixture::new();
        server.end_next_turn(Some("DONE"));
        assert!(matches!(jobs.convert(note, &FILE.into()).await, Err(JobError::NoResult)));
        assert_eq!(conversion(note), Some((ConversionStatus::Failed, Some("thread-1".into()))));

        server.refuse("thread/start", 1);
        assert!(matches!(jobs.convert(note, &FILE.into()).await, Err(JobError::Server(_))));
        assert_eq!(conversion(note), Some((ConversionStatus::Failed, None)));
    }

    #[tokio::test]
    async fn a_file_that_was_removed_meanwhile_leaves_no_trace() {
        let Fixture { jobs, server, note, .. } = &Fixture::new();
        let file = FILE.into();
        let (result, ()) = tokio::join!(jobs.convert(note, &file), async {
            server.asked("turn/start", 1).await;
            NoteState::update(note, |state| state.conversions.clear()).unwrap();
            server.end_turn();
        });
        assert!(result.is_err());
        assert_eq!(conversion(note), None);
    }

    #[tokio::test]
    async fn the_instructions_name_the_file_and_the_bundled_tool() {
        let Fixture { jobs, server, note, home, .. } = &Fixture::new();
        let template = r#"Run "{{ anydoc }}" "files/{{ file }}" -o "context/{{ file }}.md"."#;
        fs::write(Instructions::Ingest.path(home), template).unwrap();
        for anydoc in [Some(Path::new("/Applications/Simbi.app/Contents/Helpers/anydoc")), None] {
            server.end_next_turn(None);
            _ = jobs.convert_with(note, &FILE.into(), anydoc).await;
        }
        assert_eq!(
            server.prompts(),
            [
                r#"Run "/Applications/Simbi.app/Contents/Helpers/anydoc" "files/report.docx" -o "context/report.docx.md"."#,
                r#"Run "anydoc" "files/report.docx" -o "context/report.docx.md"."#,
            ]
        );
    }

    #[test]
    fn there_is_no_bundled_tool_outside_of_the_app() {
        assert_eq!(bundled_anydoc(), None);
    }

    fn started(thread: &str) -> ServerEvent {
        ServerEvent::TurnStarted { thread: thread.into(), turn: Some("t".into()) }
    }

    fn ended(thread: &str) -> ServerEvent {
        ServerEvent::TurnEnded { thread: thread.into(), turn: Some("t".into()), failure: None }
    }

    /// A note with a finished conversion in `thread-1`.
    fn converted() -> Fixture {
        let fixture = Fixture::new();
        let done = Conversion { status: ConversionStatus::Done, thread_id: Some("thread-1".into()) };
        NoteState::update(&fixture.note, |state| state.conversions.insert(FILE.into(), done)).unwrap();
        fixture
    }

    #[tokio::test]
    async fn going_on_in_a_conversions_thread_shows_in_the_notes_state() {
        let Fixture { note, .. } = &converted();
        let status = || conversion(note).unwrap().0;
        let none = HashSet::new();

        let turn = follow_conversion(&started("thread-1"), note, &none);
        assert_eq!(turn, Some(ConversionTurn::Started { file: FILE.into(), thread: "thread-1".into() }));
        assert_eq!(status(), ConversionStatus::Converting);

        let turn = follow_conversion(&ended("thread-1"), note, &none);
        assert_eq!(turn, Some(ConversionTurn::Ended { file: FILE.into() }));
        assert_eq!(status(), ConversionStatus::Failed, "there is no converted file");

        write_result(note);
        follow_conversion(&ended("thread-1"), note, &none);
        assert_eq!(status(), ConversionStatus::Done);
    }

    #[tokio::test]
    async fn turns_that_are_not_the_users_are_ignored() {
        let Fixture { note, .. } = &converted();
        let none = HashSet::new();
        assert_eq!(follow_conversion(&started("thread-1"), note, &HashSet::from([FILE.into()])), None);
        assert_eq!(follow_conversion(&started("thread-9"), note, &none), None);
        let message = ServerEvent::AgentMessage { thread: "thread-1".into(), text: "hi".into() };
        assert_eq!(follow_conversion(&message, note, &none), None);
        assert_eq!(conversion(note).unwrap().0, ConversionStatus::Done);
    }
}
