//! What to run in a terminal, and where.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use portable_pty::CommandBuilder;

use crate::Error;

/// The program a terminal runs, with its working directory and environment.
///
/// The program inherits this process's environment. `TERM` and `COLORTERM` describe this terminal, and the variables
/// another terminal may have left behind to describe itself are removed.
#[derive(Clone, Debug)]
pub struct Launch {
    command: Command,
    directory: Option<PathBuf>,
    /// `None` removes the variable.
    environment: Vec<(OsString, Option<OsString>)>,
}

#[derive(Clone, Debug)]
enum Command {
    Program { program: OsString, arguments: Vec<OsString> },
    ShellLine(OsString),
    LoginShell,
}

/// Set by other terminals to describe themselves. A program that reads them would expect features of that terminal.
const FOREIGN_TERMINAL_VARIABLES: [&str; 6] =
    ["TERM_PROGRAM", "TERM_PROGRAM_VERSION", "TERM_SESSION_ID", "TERMINFO", "COLUMNS", "LINES"];

impl Launch {
    /// Runs `program` directly, looked up in `PATH` when it is a bare name.
    pub fn program<A: Into<OsString>>(program: impl Into<OsString>, arguments: impl IntoIterator<Item = A>) -> Self {
        let arguments = arguments.into_iter().map(Into::into).collect();
        Self::new(Command::Program { program: program.into(), arguments })
    }

    /// Runs a command line in the user's login shell, so it sees the `PATH` their profile sets up. An app started from
    /// the Finder does not have that `PATH` itself.
    pub fn shell_line(line: impl Into<OsString>) -> Self {
        Self::new(Command::ShellLine(line.into()))
    }

    /// Runs the user's shell, interactively.
    pub fn login_shell() -> Self {
        Self::new(Command::LoginShell)
    }

    fn new(command: Command) -> Self {
        Self { command, directory: None, environment: Vec::new() }
    }

    /// Where the program starts. The home directory, unless this is set.
    pub fn directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.environment.push((name.into(), Some(value.into())));
        self
    }

    pub fn env_remove(mut self, name: impl Into<OsString>) -> Self {
        self.environment.push((name.into(), None));
        self
    }

    pub(crate) fn command_builder(&self) -> Result<CommandBuilder, Error> {
        let mut builder = match &self.command {
            Command::Program { program, arguments } => {
                let mut builder = CommandBuilder::new(program);
                builder.args(arguments);
                builder
            }
            Command::ShellLine(line) => {
                let mut builder = CommandBuilder::new(CommandBuilder::new_default_prog().get_shell());
                builder.args([OsStr::new("-l"), OsStr::new("-c"), line]);
                builder
            }
            Command::LoginShell => CommandBuilder::new_default_prog(),
        };
        if let Some(directory) = &self.directory {
            if !directory.is_dir() {
                return Err(Error::DirectoryMissing(directory.clone()));
            }
            builder.cwd(directory);
        }
        for name in FOREIGN_TERMINAL_VARIABLES {
            builder.env_remove(name);
        }
        builder.env("TERM", "xterm-256color");
        builder.env("COLORTERM", "truecolor");
        for (name, value) in &self.environment {
            match value {
                Some(value) => builder.env(name, value),
                None => builder.env_remove(name),
            }
        }
        Ok(builder)
    }

    /// What to call the program in an error.
    pub(crate) fn name(&self) -> String {
        match &self.command {
            Command::Program { program, .. } => {
                Path::new(program).file_name().unwrap_or(program).to_string_lossy().into_owned()
            }
            Command::ShellLine(line) => line.to_string_lossy().into_owned(),
            Command::LoginShell => "the login shell".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_can_replace_and_remove_variables_the_terminal_sets() {
        let launch = Launch::shell_line("true").env("TERM", "dumb").env_remove("COLORTERM").env("EXTRA", "1");
        let builder = launch.command_builder().unwrap();
        assert_eq!(builder.get_env("TERM"), Some(OsStr::new("dumb")));
        assert_eq!(builder.get_env("COLORTERM"), None);
        assert_eq!(builder.get_env("EXTRA"), Some(OsStr::new("1")));
    }

    #[test]
    fn a_missing_directory_is_reported_instead_of_starting_somewhere_else() {
        let launch = Launch::shell_line("true").directory("/no/such/directory");
        assert!(
            matches!(launch.command_builder(), Err(Error::DirectoryMissing(path)) if path == Path::new("/no/such/directory"))
        );
    }

    #[test]
    fn a_shell_line_runs_in_a_login_shell() {
        let builder = Launch::shell_line("echo hello").command_builder().unwrap();
        assert_eq!(builder.get_argv()[1..], ["-l", "-c", "echo hello"]);
    }
}
