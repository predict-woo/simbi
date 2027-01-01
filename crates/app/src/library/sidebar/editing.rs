//! Creating, renaming and trashing items from the list.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Focusable as _, Subscription, Window};

use super::{Rename, Sidebar, Trash};

pub(super) struct Renaming {
    pub(super) path: PathBuf,
    pub(super) name: Entity<InputState>,
    _subscription: Subscription,
}

impl Sidebar {
    /// Creates a folder in `folder`, or next to the open item, and asks for its name.
    pub fn create_folder(&mut self, folder: Option<&Path>, window: &mut Window, cx: &mut Context<Self>) {
        let created = self.library.update(cx, |library, cx| library.create_folder(folder, cx));
        self.ask_for_name(created, window, cx);
    }

    /// Moves `items` into a new folder in their midst, and asks for its name.
    pub(super) fn gather(&mut self, items: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let created = self.library.update(cx, |library, cx| library.gather(items, cx));
        self.ask_for_name(created, window, cx);
    }

    fn ask_for_name(&mut self, created: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = created {
            self.show(Some(&path), cx);
            self.start_renaming(path, window, cx);
        }
    }

    pub(super) fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        // Several can't have the same name.
        if let [path] = &*self.selection.paths(&self.rows) {
            self.start_renaming(path.clone(), window, cx);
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
        let items = self.selection.paths(&self.rows);
        self.library.update(cx, |library, cx| library.trash(&items, cx));
    }
}
