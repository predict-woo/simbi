//! A Markdown file on its own: what an attached file was converted to, or the instructions
//! for an agent.

use std::path::PathBuf;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px, size,
};
use simbi_editor::EditorOptions;

use super::{Shape, Subject, frame, sheet, show, title_bar};
use crate::app::Simbi;
use crate::documents::{Document, read_text, trouble_banner};
use crate::library::LibraryEvent;

#[derive(Clone)]
pub struct ShownText {
    pub path: PathBuf,
    pub title: SharedString,
    /// Something to know while editing, shown below the text.
    pub hint: Option<SharedString>,
}

/// Brings the window for a file to the front, or opens one.
pub fn show_text(text: ShownText, cx: &mut App) {
    let shape = Shape::new(text.title.clone(), size(px(680.), px(640.)), size(px(440.), px(320.)));
    show(Subject::Text(text.path.clone()), shape, cx, |window, cx| cx.new(|cx| TextFile::new(text, window, cx)));
}

struct TextFile {
    title: SharedString,
    hint: Option<SharedString>,
    document: Entity<Document>,
    _subscriptions: [Subscription; 2],
}

impl TextFile {
    fn new(shown: ShownText, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Simbi { disk, settings, library, .. } = Simbi::global(cx).clone();
        let ShownText { path, title, hint } = shown;
        let options = EditorOptions {
            folder: path.parent().map(Into::into).unwrap_or_default(),
            label: title.clone(),
            placeholder: "Write anything".into(),
            ..EditorOptions::default()
        };
        let document = cx.new(|cx| {
            let text = read_text(&path);
            Document::new(path, text, options, &disk, &settings, window, cx)
        });
        window.focus(&document.read(cx).editor().focus_handle(cx), cx);
        let subscriptions = [
            cx.observe(&document, |_, _, cx| cx.notify()),
            cx.subscribe(&library, |this, _, event, cx| {
                if let LibraryEvent::Moved(moved) = event {
                    this.document.update(cx, |document, cx| {
                        if let Some(path) = moved.apply(document.path()) {
                            document.moved(path, cx);
                        }
                    });
                }
            }),
        ];
        Self { title, hint, document, _subscriptions: subscriptions }
    }
}

impl Render for TextFile {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = trouble_banner(&self.document, cx).map(|banner| div().p_3().child(banner));
        let hint = self
            .hint
            .clone()
            .map(|hint| div().px_3().py_2().text_xs().text_color(cx.theme().muted_foreground).child(hint));
        let editor = div().flex_1().min_h_0().child(self.document.read(cx).editor().clone());
        frame("text", window, cx)
            .child(title_bar(self.title.clone(), cx))
            .child(sheet(div().size_full().flex().flex_col().children(trouble).child(editor).children(hint), cx))
    }
}
