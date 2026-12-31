//! Chatting with Codex about a note. Each note has a window of its own, with a tab per chat.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div, px, size,
};
use simbi_codex::TerminalLaunch;
use simbi_core::NoteFolder;

use super::terminal::{CodexTerminal, Ended};
use super::{Shape, Subject, frame, sheet, show, title_bar};
use crate::app::Simbi;
use crate::library::LibraryEvent;
use crate::menus::{CloseWindow, NewChat};
use crate::ui::{Banner, icon_button};

/// Brings the chats about `note` to the front, or starts the first one.
pub fn show_chats(note: &NoteFolder, cx: &mut App) {
    let shape = Shape {
        title: title_of(note.path()).into(),
        size: size(px(680.), px(640.)),
        min_size: size(px(480.), px(420.)),
    };
    let subject = Subject::Chats(note.path().to_owned());
    let note = note.clone();
    show(subject, shape, cx, |window, cx| cx.new(|cx| Chats::new(note, window, cx)));
}

struct Chats {
    note: NoteFolder,
    open: Vec<Chat>,
    selected: usize,
    /// How many chats this window has had. A tab keeps its number when others close.
    started: usize,
    trouble: Option<&'static str>,
    _subscription: Subscription,
}

struct Chat {
    number: usize,
    terminal: Entity<CodexTerminal>,
    _ended: Subscription,
}

impl Chats {
    fn new(note: NoteFolder, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let library = Simbi::global(cx).library.clone();
        let subscription = cx.subscribe_in(&library, window, |this, _, event, window, cx| {
            if let LibraryEvent::Moved(moved) = event
                && let Some(path) = moved.apply(this.note.path())
            {
                window.set_window_title(&title_of(&path));
                this.note = NoteFolder::new(path);
                cx.notify();
            }
        });
        let mut chats =
            Self { note, open: Vec::new(), selected: 0, started: 0, trouble: None, _subscription: subscription };
        chats.start(window, cx);
        chats
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Simbi { codex, home, .. } = Simbi::global(cx).clone();
        let Some(launch) = TerminalLaunch::chat(codex.read(cx).installation(), &home, &self.note) else {
            self.trouble = Some("ChatGPT isn't installed. Chats need the Codex that comes with it.");
            cx.notify();
            return;
        };
        let terminal = match CodexTerminal::open(launch, window, cx) {
            Ok(terminal) => terminal,
            Err(error) => {
                tracing::error!("a chat can't be opened: {error:?}");
                self.trouble = Some("Codex couldn't be started.");
                cx.notify();
                return;
            }
        };
        self.trouble = None;
        self.started += 1;
        let ended = cx.subscribe_in(&terminal, window, |this, terminal, _: &Ended, window, cx| {
            if let Some(index) = this.open.iter().position(|chat| chat.terminal == *terminal) {
                this.close(index, window, cx);
            }
        });
        self.open.push(Chat { number: self.started, terminal, _ended: ended });
        self.select(self.open.len() - 1, window, cx);
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = index;
        if let Some(chat) = self.open.get(index) {
            window.focus(&chat.terminal.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Ends a chat, and closes the window with the last one.
    fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.open.len() {
            self.open.remove(index);
        }
        if self.open.is_empty() {
            window.remove_window();
            return;
        }
        let selected = if index < self.selected { self.selected - 1 } else { self.selected };
        self.select(selected.min(self.open.len() - 1), window, cx);
    }

    fn render_tabs(&self, cx: &Context<Self>) -> impl IntoElement {
        TabBar::new("chats")
            .segmented()
            .small()
            .selected_index(self.selected)
            .children(self.open.iter().enumerate().map(|(index, chat)| {
                let close = icon_button(("close", chat.number), IconName::X, "Close this chat").xsmall();
                Tab::new().label(format!("Chat {}", chat.number)).suffix(close.on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close(index, window, cx);
                    },
                )))
            }))
            .on_click(cx.listener(|this, index: &usize, window, cx| this.select(*index, window, cx)))
    }
}

impl Render for Chats {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new_chat = icon_button("new-chat", IconName::Plus, "New chat about this note")
            .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)));
        let tabs = (self.open.len() > 1).then(|| self.render_tabs(cx));
        let bar =
            title_bar(title_of(self.note.path()), cx).child(h_flex().pr_2().gap_2().children(tabs).child(new_chat));
        let terminal = self.open.get(self.selected).map(|chat| chat.terminal.clone());
        let trouble = self.trouble.map(|trouble| div().p_4().child(Banner::new(trouble)));
        frame("chats", cx)
            .on_action(cx.listener(|this, _: &NewChat, window, cx| this.start(window, cx)))
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| this.close(this.selected, window, cx)))
            .child(bar)
            .child(sheet(div().size_full().flex().flex_col().children(trouble).children(terminal), cx))
    }
}

fn title_of(note: &Path) -> String {
    format!("Chat: {}", NoteFolder::new(note).name())
}
