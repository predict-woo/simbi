//! A Markdown page that is written in place: quiet.md's editor and the controls it draws, cut to
//! what Markdown can hold.
//!
//! The app around it puts a [`MarkdownPage`] in its window, gives it the text of a file and hears about
//! changes through [`PageEvent`].

#![recursion_limit = "512"]

mod assets;
mod bidi;
mod clipboard;
mod design;
mod editor;
mod fonts;
mod highlight;
mod input;
mod layout;
mod links;
mod mermaid;
mod options;
mod page;
mod pictures;
mod prefs;
mod reduce_motion;
mod rich_text;
mod source;
mod spelling;
mod theme;
mod variables;

use fdl_core::{docxml, lang, markdown, model, palette, paste};

pub use assets::Assets;
pub use editor::mention::LinkTarget;
pub use layout::Layout;
pub use options::{CurrentMoment, LinkTargets, PageOptions};
pub use page::{MarkdownPage, PageEvent};
pub use prefs::{Preferences, set_preferences};

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gpui::{App, Hsla, Pixels, px};

/// Where the editor keeps what it can get again: pictures from the web, the emoji used last.
static CACHE: OnceLock<PathBuf> = OnceLock::new();

fn cache() -> &'static Path {
    CACHE.get_or_init(|| std::env::temp_dir().join("quiet-editor"))
}

/// Gives the editor its keys, fonts and pictures. Call once, after `gpui_kit::init`. It keeps what it
/// can get again in `cache`.
pub fn init(cache: PathBuf, cx: &mut App) {
    _ = CACHE.set(cache);
    design::kit::init(cx);
    rich_text::math::load_fonts(cx);
    pictures::init_pictures(cx);
    crate::input::keys::bind_keys(cx);
    editor::keymap::bind_keys(cx);
    crate::editor::picture::viewer::bind_keys(cx);
}

/// Draws every page in the light or the dark look from the next frame on, on `paper`, the color of
/// what is around it.
pub fn set_look(is_dark: bool, paper: Hsla) {
    theme::set_look(is_dark, paper);
}

/// The widest the text of a page gets.
pub const PAGE_WIDTH: Pixels = px(theme::PAGE_WIDTH);
/// The space at both sides of the text, where its handles are.
pub const PAGE_INSET: Pixels = px(editor::outline::PAGE_INSET);

/// The commands that an app's menus may have. A page with the keyboard follows them.
pub mod actions {
    pub use crate::editor::keymap::{
        Bold, CopyMarkdown, Find, FindAndReplace, FindNext, FindPrevious, InlineCode, InsertDivider, InsertTable,
        Italic, Link, PastePlain, SpaceCjk, Strike, TurnBullet, TurnCode, TurnH1, TurnH2, TurnH3, TurnOrdered,
        TurnQuote, TurnText, TurnTodo, Underline,
    };
}
