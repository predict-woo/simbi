//! What a page is for, and what the app around it adds to Markdown.

use std::rc::Rc;

use gpui::{AnyElement, App, ListState, SharedString};

use crate::editor::mention::LinkTarget;
use crate::layout::Layout;

/// Says which `[[target]]` stands for this moment, such as `12:34`. `None` while nothing does.
pub type CurrentMoment = Rc<dyn Fn(&App) -> Option<SharedString>>;

/// The notes that typing `@` offers a link to, in the order they are shown.
pub type LinkTargets = Rc<dyn Fn(&App) -> Vec<LinkTarget>>;

/// What a page is for.
#[derive(Clone)]
pub struct PageOptions {
    /// What VoiceOver calls the page, and the first line of its outline.
    pub label: SharedString,
    /// What [`MarkdownPage::layout`](crate::MarkdownPage::layout) returned the last time.
    pub layout: Layout,
    /// Which `[[targets]]` lead somewhere. They become links as they are typed.
    pub is_known_target: fn(&str) -> bool,
    /// Lets the insert menu offer a timestamp.
    pub current_moment: Option<CurrentMoment>,
    pub link_targets: Option<LinkTargets>,
    /// Draws how the text ends at the edges it scrolls past. It lies on the text and below everything
    /// that floats there.
    pub edges: Option<fn(&ListState, &App) -> AnyElement>,
    /// Draw `{{ names }}` as variables, for the files that instruct an agent.
    pub has_variables: bool,
}

impl Default for PageOptions {
    fn default() -> Self {
        Self {
            label: "Text".into(),
            layout: Layout::default(),
            is_known_target: |_| false,
            current_moment: None,
            link_targets: None,
            edges: None,
            has_variables: false,
        }
    }
}
