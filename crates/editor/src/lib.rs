//! A block editor for Markdown files.
//!
//! The document engine is quiet.md's (`fdl_core`): it reads and writes the
//! file, and knows what Enter, Backspace or a paste do to a document. This
//! crate draws the document with gpui and turns keys and clicks into edits.
//!
//! [`Editor`] is a view for one file. Its owner creates it with the file's
//! text, saves [`Editor::markdown`] after [`EditorEvent::Changed`], and hands
//! it new text with [`Editor::set_markdown`] when the file changes on disk.

mod actions;
mod editor;
mod equations;
mod fade;
mod heights;
mod highlight;
mod links;
mod outline;
mod source;
mod spelling;
mod style;
mod text;

pub use actions::{EditLink, KEY_CONTEXT, ToggleFormat, TurnInto, init};
pub use editor::{CurrentMoment, Editor, EditorEvent, EditorOptions};
pub use fade::{FADE_REACH, edge_fades};
pub use heights::AssumedHeights;
pub use style::{COLUMN_WIDTH, PAGE_INSET};
