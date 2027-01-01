//! Creating, renaming and trashing items from the list, and the menu that offers it.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AppContext as _, Context, Entity, Focusable as _, Subscription, Window};

use super::{Rename, Sidebar, Trash};
use crate::library::rows::{Row, RowKind};

pub(super) struct Renaming {
    pub(super) path: PathBuf,
    pub(super) name: Entity<InputState>,
    _subscription: Subscription,
}

impl Sidebar {
    pub(super) fn create_note(&mut self, folder: Option<&Path>, cx: &mut Context<Self>) {
        self.library.update(cx, |library, cx| library.create_note(folder, cx));
    }

    /// Creates a folder in `folder`, or next to the open item, and asks for its name.
    pub fn create_folder(&mut self, folder: Option<&Path>, window: &mut Window, cx: &mut Context<Self>) {
        let created = self.library.update(cx, |library, cx| library.create_folder(folder, cx));
        if let Some(path) = created {
            self.show(Some(path.clone()), cx);
            self.start_renaming(path, window, cx);
        }
    }

    pub(super) fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.cursor.clone() {
            self.start_renaming(path, window, cx);
        }
    }

    pub(super) fn start_renaming(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.iter().find(|row| row.path == path) else { return };
        let name = row.name.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.finish_renaming(cx);
                window.focus(&this.focus, cx);
            }
            // The name keeps the focus when another app is brought to the front.
            InputEvent::Blur if !input.focus_handle(cx).is_focused(window) => this.finish_renaming(cx),
            InputEvent::Blur | InputEvent::Change | InputEvent::Focus => {}
        });
        self.renaming = Some(Renaming { path, name: input, _subscription: subscription });
        cx.notify();
    }

    pub(super) fn finish_renaming(&mut self, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else { return };
        let name = renaming.name.read(cx).value();
        self.library.update(cx, |library, cx| library.rename(&renaming.path, &name, cx));
        cx.notify();
    }

    pub(super) fn cancel_renaming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.renaming = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn trash(&mut self, _: &Trash, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.cursor.clone() {
            self.library.update(cx, |library, cx| library.trash(&path, cx));
        }
    }

    /// The menu for the item under the pointer, or for the notes folder itself.
    pub(super) fn menu(sidebar: &Entity<Self>, row: Option<&Row>, menu: PopupMenu, window: &Window) -> PopupMenu {
        let path = row.map(|row| row.path.clone());
        let item = |label: &'static str, action: fn(&mut Self, Option<&Path>, &mut Window, &mut Context<Self>)| {
            let path = path.clone();
            PopupMenuItem::new(label).on_click(
                window.listener_for(sidebar, move |this, _, window, cx| action(this, path.as_deref(), window, cx)),
            )
        };
        let holds_items = row.is_none_or(|row| matches!(row.kind, RowKind::Folder { .. }));
        menu.when(holds_items, |menu| {
            menu.item(item("New note", |this, path, _, cx| this.create_note(path, cx)))
                .item(item("New folder", Self::create_folder))
        })
        .when(holds_items && row.is_some(), PopupMenu::separator)
        .when(row.is_some(), |menu| {
            menu.item(item("Rename", |this, path, window, cx| {
                if let Some(path) = path {
                    this.start_renaming(path.to_owned(), window, cx);
                }
            }))
            .item(item("Reveal in Finder", |_, path, _, cx| {
                if let Some(path) = path {
                    cx.reveal_path(path);
                }
            }))
            .separator()
            .item(item("Move to Trash", |this, path, _, cx| {
                if let Some(path) = path {
                    this.library.update(cx, |library, cx| library.trash(path, cx));
                }
            }))
        })
    }
}
