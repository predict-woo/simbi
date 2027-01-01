//! A page: one file's text in the editor, and the notices that editing brings up.

use std::path::PathBuf;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div,
};

use crate::editor::view::{Editor, EditorEvent};
use crate::layout::Layout;
use crate::links::{app_scheme, linked_file, note_target};
use crate::options::PageOptions;
use crate::source::Source;
use crate::{design, theme};

/// What a page tells the app around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageEvent {
    /// The text is no longer what it was given.
    Changed,
    /// The user asked for the file to be written now.
    Save,
    /// A `[[target]]` was clicked.
    TargetClicked(SharedString),
    /// A link to a file or folder was clicked. Nobody has looked yet whether it is there.
    FileClicked(PathBuf),
    /// A link into another app was clicked. It may come from anyone, so ask before following it.
    AppLinkClicked(String),
}

pub struct MarkdownPage {
    editor: Entity<Editor>,
    source: Source,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<PageEvent> for MarkdownPage {}

impl MarkdownPage {
    /// A page for the Markdown file in `folder` that says `text`.
    pub fn new(text: &str, folder: PathBuf, options: PageOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut source = Source::new(folder.clone(), options.has_variables);
        let mut doc = source.read(text);
        options.layout.apply(&mut doc);
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(doc, folder, window, cx);
            editor.options = options;
            editor
        });
        let heard = cx.subscribe(&editor, |page, editor, event, cx| page.hear(&editor, event, cx));
        let menu_closed = cx.on_focus_lost(window, |_, window, cx| design::focus::restore(window, cx));
        Self { editor, source, _subscriptions: [heard, menu_closed] }
    }

    fn hear(&mut self, editor: &Entity<Editor>, event: &EditorEvent, cx: &mut Context<Self>) {
        match event {
            EditorEvent::Changed => {
                if !editor.update(cx, |editor, cx| editor.take_back_change(cx)) {
                    cx.emit(PageEvent::Changed);
                }
            }
            EditorEvent::Save => cx.emit(PageEvent::Save),
            EditorEvent::FollowLink(link) => cx.emit(match note_target(link) {
                Some(target) => PageEvent::TargetClicked(target.to_owned().into()),
                None if app_scheme(link).is_some() => PageEvent::AppLinkClicked(link.clone()),
                None => PageEvent::FileClicked(linked_file(link, &editor.read(cx).folder)),
            }),
        }
    }

    /// The file as it should be written. What nobody touched is as it was.
    pub fn markdown(&mut self, cx: &App) -> &str {
        self.source.write(&self.editor.read(cx).core.doc)
    }

    /// How the page looks beyond what [`markdown`](Self::markdown) says.
    pub fn layout(&self, cx: &App) -> Layout {
        Layout::of(&self.editor.read(cx).core.doc)
    }

    /// The file is in another folder now, with the pictures beside it.
    pub fn set_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.source.set_folder(folder.clone());
        self.editor.update(cx, |editor, cx| editor.set_folder(folder, cx));
    }

    /// Takes text written outside as one undo step, with the caret and the scrolling kept where they
    /// were in it.
    pub fn set_markdown(&mut self, text: &str, cx: &mut Context<Self>) {
        if text != self.source.text() {
            let layout = self.layout(cx);
            let mut doc = self.source.read(text);
            layout.apply(&mut doc);
            self.editor.update(cx, |editor, cx| editor.receive(doc, cx));
        }
    }

    /// A page that may not be changed can still be read, searched and copied from.
    pub fn set_read_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.set_read_only(on, cx));
    }

    /// The outline's first line, which leads back to the top.
    pub fn set_name(&mut self, name: impl Into<SharedString>, cx: &mut Context<Self>) {
        let name = name.into();
        self.editor.update(cx, |editor, cx| editor.set_name(name, cx));
    }
}

impl Focusable for MarkdownPage {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Render for MarkdownPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notices = design::toast::toaster(window, cx);
        div().size_full().bg(theme::Theme::bg_body()).child(self.editor.clone()).children(notices)
    }
}

#[cfg(test)]
mod tests;
