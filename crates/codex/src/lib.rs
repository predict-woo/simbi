//! Finding ChatGPT.app, talking to its app-server and transcribing through its backend.
//!
//! ChatGPT missing, signed out or offline is a normal state here. It shows in
//! [`SetupState`] and in the errors of single calls, and nothing stops working for good
//! because of it: every call looks at the current state again.
//!
//! - [`Installation`] is where ChatGPT.app and its sign-in are, and [`SetupState`] how
//!   far the user got with them.
//! - [`TranscriptionClient`] turns recorded audio into text.
//! - [`AppServer`] is the one Codex process that all of Simbi's jobs share. It also
//!   knows the account and the models.
//! - [`Jobs`] is what Codex does for a note: AI notes, a title, converting files.
//! - [`TranscriptFixer`] corrects a transcript while it is being recorded. It hands
//!   each [`FixerPass`] to whoever writes the transcript.
//! - [`TerminalLaunch`] is what to run to chat about a note or to watch a job.
//!
//! Everything asynchronous has to run on a tokio runtime.

mod account;
mod app_server;
mod fixer;
mod installation;
mod jobs;
mod models;
mod setup;
mod terminal;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod thread;
mod transcription;
mod trust;

pub use account::{Account, AccountStatus, UsageLimit};
pub use app_server::{AppServer, AppServerError, ServerEvent, ThreadHold};
pub use fixer::{FixerHandle, FixerPass, FixerStatus, TranscriptFixer};
pub use installation::Installation;
pub use jobs::{ConversionTurn, JobError, Jobs, follow_conversion};
pub use models::{Effort, Model, efforts_for, suggested_choice};
pub use setup::SetupState;
pub use terminal::TerminalLaunch;
pub use transcription::{TranscriptionClient, TranscriptionError};
