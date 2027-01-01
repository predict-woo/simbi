//! Dragging items to another place in the sidebar.

use std::path::PathBuf;

use gpui_kit::{App, AppContext as _, Context, DragMoveEvent, Entity, Pixels, Point, Window};
use simbi_core::FileName;
use simbi_core::tree::FileId;

use super::{CancelDragging, Sidebar};
use crate::library::drag_preview::DragPreview;
use crate::library::dragging::{DraggedItems, Hover, drop_target};

impl Sidebar {
    pub(super) fn start_dragging(
        sidebar: &Entity<Self>,
        grabbed: FileId,
        at: Point<Pixels>,
        cx: &mut App,
    ) -> Entity<DragPreview> {
        let (name, count) = sidebar.update(cx, |this, cx| this.pick_up(grabbed, cx));
        cx.new(|_| DragPreview::new(name.into(), count, at))
    }

    /// Takes the item that was grabbed, together with everything else that is selected. An item
    /// that isn't selected comes alone. Returns its name, and how many items there are.
    pub(super) fn pick_up(&mut self, grabbed: FileId, cx: &mut Context<Self>) -> (String, usize) {
        self.select_for(grabbed, cx);
        self.dragged = self.selection.paths(&self.rows);
        let row = self.rows.iter().find(|row| row.id == grabbed);
        // What is in a selected folder comes along inside of it.
        let holds_row = |item: &&PathBuf| row.is_some_and(|row| row.path.starts_with(item));
        let item = self.dragged.iter().find(holds_row);
        (item.map(|item| FileName::of(item).to_string()).unwrap_or_default(), self.dragged.len())
    }

    /// Selects an item that something is about to happen to, unless it is part of the selection.
    pub(super) fn select_for(&mut self, item: FileId, cx: &mut Context<Self>) {
        if !self.selection.contains(item) {
            self.selection.set(Some(item));
            cx.notify();
        }
    }

    pub(super) fn drag_moved(&mut self, event: &DragMoveEvent<DraggedItems>, cx: &mut Context<Self>) {
        let position = event.event.position;
        let target = event.bounds.contains(&position).then(|| {
            let root = self.library.read(cx).home().root();
            drop_target(&self.rows, root, self.row_at(position), &self.dragged)
        });
        let target = target.flatten();
        if self.drop != target {
            self.drop = target;
            cx.notify();
        }
    }

    /// The row at a place in the window.
    pub(super) fn row_at(&self, position: Point<Pixels>) -> Option<Hover> {
        let state = self.scroll.0.borrow();
        let list = &state.base_handle;
        let height = state.last_item_size?.contents.height / self.rows.len().max(1) as f32;
        let rows = ((position.y - list.bounds().top() - list.offset().y) / height).max(0.);
        ((rows as usize) < self.rows.len()).then_some(Hover { row: rows as usize, height: rows.fract() })
    }

    pub(super) fn cancel_dragging(&mut self, _: &CancelDragging, window: &mut Window, cx: &mut Context<Self>) {
        if cx.stop_active_drag(window) {
            self.dragged.clear();
            self.drop = None;
            cx.notify();
        } else {
            // Escape may mean something to what is around the sidebar.
            cx.propagate();
        }
    }

    pub(super) fn drop_items(&mut self, _: &DraggedItems, _: &mut Window, cx: &mut Context<Self>) {
        let items = std::mem::take(&mut self.dragged);
        if let Some(target) = self.drop.take() {
            self.library.update(cx, |library, cx| library.move_items(&items, &target.folder, target.index, cx));
        }
        cx.notify();
    }
}
