//! How the editor behaves: what the app lets the user choose. Read on every key and frame, so it
//! lives in one place for the whole process.

use std::sync::{LazyLock, RwLock};

/// The choices, with the defaults of a new user.
#[derive(Clone, Debug, PartialEq)]
pub struct Preferences {
    /// Misspelled words are underlined.
    pub spell_check: bool,
    /// Grammar mistakes are underlined too.
    pub grammar_check: bool,
    /// Vim's keys.
    pub vim: bool,
    /// The line being written stays in the middle of the page.
    pub typewriter: bool,
    /// The paragraph being written stays clear while the others fade.
    pub paragraph_focus: bool,
    /// The caret glides to its next place.
    pub smooth_caret: bool,
    /// `# `, `- `, `> ` and the like turn into blocks and marks as they are typed.
    pub markdown_shortcuts: bool,
    /// An opening bracket or quotation mark brings its closing one.
    pub auto_pair: bool,
    /// Straight quotation marks and dashes become typographic ones.
    pub smart_punctuation: bool,
    /// `=` after a sum brings its answer.
    pub calculate: bool,
    /// A web address pasted over selected words makes them a link instead of taking their place.
    pub paste_url_as_link: bool,
    /// What a file says about itself in its front matter shows above the text.
    pub properties: bool,
    /// Pictures on the web are fetched and shown.
    pub remote_pictures: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            spell_check: false,
            grammar_check: false,
            vim: false,
            typewriter: false,
            paragraph_focus: false,
            smooth_caret: false,
            markdown_shortcuts: true,
            auto_pair: false,
            smart_punctuation: false,
            calculate: false,
            paste_url_as_link: false,
            properties: true,
            remote_pictures: true,
        }
    }
}

static CURRENT: LazyLock<RwLock<Preferences>> = LazyLock::new(RwLock::default);

/// Every page reads the new choices from its next key and frame on.
pub fn set_preferences(chosen: Preferences) {
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = chosen;
}

/// What is chosen now.
pub(crate) fn prefs() -> Preferences {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn get(choice: impl FnOnce(&Preferences) -> bool) -> bool {
    choice(&CURRENT.read().unwrap_or_else(|e| e.into_inner()))
}

pub(crate) fn spell_check() -> bool {
    get(|p| p.spell_check)
}

pub(crate) fn grammar_check() -> bool {
    get(|p| p.grammar_check)
}

pub(crate) fn vim() -> bool {
    get(|p| p.vim)
}

pub(crate) fn typewriter() -> bool {
    get(|p| p.typewriter)
}

pub(crate) fn paragraph_focus() -> bool {
    get(|p| p.paragraph_focus)
}

/// The system asking for less motion wins.
pub(crate) fn smooth_caret() -> bool {
    get(|p| p.smooth_caret) && !crate::reduce_motion::on()
}

pub(crate) fn paste_url_as_link() -> bool {
    get(|p| p.paste_url_as_link)
}

pub(crate) fn properties() -> bool {
    get(|p| p.properties)
}

pub(crate) fn remote_pictures() -> bool {
    get(|p| p.remote_pictures)
}
