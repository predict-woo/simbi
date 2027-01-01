//! Notes on disk: layout, transcript, state, settings, the notes tree.
//!
//! The files are the only source of truth. Everything here is synchronous and may be
//! called from any thread.

mod color_theme;
mod defaults;
mod file;
mod file_name;
mod flags;
mod home;
mod identity;
pub mod instructions;
pub mod json;
pub mod logging;
pub mod note;
pub mod onboarding;
pub mod operations;
mod relaunch;
mod settings;
#[cfg(test)]
mod testing;
pub mod transcript;
pub mod tree;
pub mod updates;
mod wall_clock;

pub use color_theme::ColorTheme;
pub use defaults::Defaults;
pub use file::{FileError, write_atomically};
pub use file_name::FileName;
pub use flags::{CodexPreview, Flags, Preview};
pub use home::{Home, cache_folder};
pub use identity::{is_released_app, running_version};
pub use instructions::Instructions;
pub use note::{NoteFolder, NoteState};
pub use relaunch::relaunch_after_quit;
pub use settings::{AgentRole, ModelChoice, ModelChoices, Settings, WritingSettings};
pub use transcript::Transcript;
pub use tree::{Changes, FileTree, SidebarOrder, TreeWatcher};
pub use wall_clock::WallClock;
