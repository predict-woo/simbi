//! Dragging items to another place in the sidebar.

use gpui_kit::{App, AppContext as _, Context, DragMoveEvent, Entity, Pixels, Point, Window};
use simbi_core::FileName;
use simbi_core::tree::FileId;

use super::Sidebar;
use crate::library::dragging::{DragPreview, DraggedItems, Hover, drop_target};

impl Sidebar {
    /// Picks up the item that was grabbed, together with everything else that is selected. An
    /// item that isn't selected comes alone.
    pub(super) fn start_dragging(
        sidebar: &Entity<Self>,
        grabbed: FileId,
        at: Point<Pixels>,
        cx: &mut App,
    ) -> Entity<DragPreview> {
        let label = sidebar.update(cx, |this, cx| {
            this.select_for(grabbed, cx);
            this.dragged = this.selection.paths(&this.rows);
            match &*this.dragged {
                [item] => FileName::of(item).to_string(),
                several => format!("{} items", several.len()),
            }
        });
        cx.new(|_| DragPreview::new(label.into(), at))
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

    pub(super) fn drop_items(&mut self, _: &DraggedItems, _: &mut Window, cx: &mut Context<Self>) {
        let items = std::mem::take(&mut self.dragged);
        if let Some(target) = self.drop.take() {
            self.library.update(cx, |library, cx| library.move_items(&items, &target.folder, target.index, cx));
        }
        cx.notify();
    }
}
