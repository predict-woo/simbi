//! A terminal for gpui, on Ghostty's terminal engine.
//!
//! [`TerminalView::open`] starts a program described by a [`Launch`] and returns the view that shows it, drawn with a
//! [`TerminalTheme`]. The view tells its host what it cannot handle alone through [`TerminalEvent`]s. Call [`init`] once
//! so the copy, paste and select-all keys work.
//!
//! The engine (`libghostty-vt`) parses output, encodes input and keeps the scrollback. Its types cannot leave the thread
//! they were made on, so they live inside the view, behind `screen::Screen`. Two threads per terminal carry bytes to and
//! from the program; see `pty`.
//!
//! The key names, the wheel handling and the box-drawing shapes are adapted from herdr-app
//! (<https://github.com/herdrdev/herdr-app>, Apache-2.0). The files concerned say so.

use std::path::PathBuf;

mod composition;
mod glyphs;
mod keys;
mod launch;
mod links;
mod metrics;
mod mouse;
mod paint;
mod pty;
mod screen;
mod scrollbar;
mod sprites;
mod theme;
mod view;

pub use launch::Launch;
pub use pty::ExitStatus;
pub use theme::{Appearance, TerminalColors, TerminalTheme};
pub use view::{Copy, Paste, SelectAll, TerminalEvent, TerminalView, init};

/// Why a terminal could not be opened.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("the folder {} does not exist", .0.display())]
    DirectoryMissing(PathBuf),
    #[error("{program} could not be started")]
    Spawn { program: String, source: Box<dyn std::error::Error + Send + Sync> },
    #[error("the system did not provide a pseudo-terminal")]
    Pty(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("the terminal engine could not be created")]
    Engine(#[from] libghostty_vt::Error),
}
