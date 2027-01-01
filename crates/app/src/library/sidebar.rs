//! The list of notes at the window's left side.

mod drag_and_drop;
mod drawing;
mod editing;
mod menu;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui_kit::component::input::SelectAll;
use gpui_kit::{
    App, ClickEvent, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseDownEvent, ScrollStrategy, Subscription,
    UniformListScrollHandle, Window, actions,
};
use simbi_core::tree::FileId;

use editing::Renaming;

use super::dragging::DropTarget;
use super::rows::{Row, RowKind, folders_around, rows};
use super::selection::Selection;
use super::{Library, LibraryEvent};

actions!(
    sidebar,
    [
        /// Goes to the item above.
        SelectPrevious,
        /// Goes to the item below.
        SelectNext,
        /// Selects the item above too, or lets go of the last one.
        ExtendPrevious,
        /// Selects the item below too, or lets go of the last one.
        ExtendNext,
        /// Folds the folders, or goes to the folder around the item.
        Fold,
        /// Unfolds the folders.
        Unfold,
        /// Edits the item's name in place.
        Rename,
        /// Moves the items to the Trash.
        Trash,
        /// Leaves the items that are being dragged where they are.
        CancelDragging,
    ]
);

pub const KEY_CONTEXT: &str = "Sidebar";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-up", ExtendPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-down", ExtendNext, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-a", SelectAll, Some(KEY_CONTEXT)),
        KeyBinding::new("left", Fold, Some(KEY_CONTEXT)),
        KeyBinding::new("right", Unfold, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Rename, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-backspace", Trash, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", CancelDragging, Some(KEY_CONTEXT)),
    ]);
}

pub struct Sidebar {
    library: Entity<Library>,
    focus: FocusHandle,
    rows: Vec<Row>,
    unfolded: HashSet<FileId>,
    /// It follows the open item, until the user selects something else.
    selection: Selection,
    renaming: Option<Renaming>,
    /// What the user is dragging.
    dragged: Vec<PathBuf>,
    drop: Option<DropTarget>,
    scroll: UniformListScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl Focusable for Sidebar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Sidebar {
    pub fn new(library: Entity<Library>, cx: &mut Context<Self>) -> Self {
        let subscriptions = [
            cx.observe(&library, |this, _, cx| this.update_rows(cx)),
            cx.subscribe(&library, |this, library, event, cx| match event {
                LibraryEvent::Opened => {
                    let path = library.read(cx).open_path().map(Path::to_owned);
                    this.show(path.as_deref(), cx);
                }
                // The item that is open may be in a folded folder now.
                LibraryEvent::Moved(moved) => {
                    let path = library.read(cx).open_path().filter(|path| path.starts_with(&moved.to));
                    if let Some(path) = path.map(Path::to_owned) {
                        this.reveal(&path, cx);
                    }
                }
                LibraryEvent::Failed(_) => {}
            }),
        ];
        let mut sidebar = Self {
            library,
            focus: cx.focus_handle(),
            rows: Vec::new(),
            unfolded: HashSet::new(),
            selection: Selection::default(),
            renaming: None,
            dragged: Vec::new(),
            drop: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        sidebar.update_rows(cx);
        sidebar
    }

    fn update_rows(&mut self, cx: &mut Context<Self>) {
        let library = self.library.read(cx);
        self.rows = rows(library.tree(), library.home().root(), &self.unfolded);
        if self.selection.keep_only(&self.rows) {
            let open = library.open_path().and_then(|path| self.row_of(path)).map(|row| self.rows[row].id);
            self.selection.set(open);
        }
        cx.notify();
    }

    fn row_of(&self, path: &Path) -> Option<usize> {
        self.rows.iter().position(|row| row.path == path)
    }

    /// Selects the item at `path` and brings it into view.
    fn show(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        let row = path.and_then(|path| self.reveal(path, cx));
        self.selection.set(row.map(|row| self.rows[row].id));
        cx.notify();
    }

    /// Unfolds the folders around the item at `path` and scrolls to it. Returns its row.
    fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) -> Option<usize> {
        self.unfolded.extend(folders_around(self.library.read(cx).tree(), path));
        self.update_rows(cx);
        let row = self.row_of(path)?;
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        Some(row)
    }

    /// Selects a row and opens what it stands for.
    fn go_to(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else { return };
        let (path, kind) = (row.path.clone(), row.kind);
        self.selection.set(Some(row.id));
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        if !matches!(kind, RowKind::Folder { .. }) {
            self.library.update(cx, |library, cx| library.open(&path, cx));
        }
        cx.notify();
    }

    /// The row an arrow key leads to, and no further than the ends of the list.
    fn next_row(&self, direction: Direction) -> Option<usize> {
        let last = self.rows.len().checked_sub(1)?;
        Some(match (direction, self.selection.cursor(&self.rows)) {
            (Direction::Up, None) => last,
            (Direction::Up, Some(row)) => row.saturating_sub(1),
            (Direction::Down, None) => 0,
            (Direction::Down, Some(row)) => (row + 1).min(last),
        })
    }

    fn step(&mut self, direction: Direction, cx: &mut Context<Self>) {
        if let Some(row) = self.next_row(direction) {
            self.go_to(row, cx);
        }
    }

    fn extend(&mut self, direction: Direction, cx: &mut Context<Self>) {
        if let Some(row) = self.next_row(direction) {
            self.selection.extend_to(self.rows[row].id, &self.rows);
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selection.set_all(&self.rows);
        cx.notify();
    }

    /// Folds what is unfolded of the selected folders, or else goes to the folder around.
    fn fold(&mut self, _: &Fold, _: &mut Window, cx: &mut Context<Self>) {
        let folders = self.selected_folders(true);
        if !folders.is_empty() {
            self.unfolded.retain(|folder| !folders.contains(folder));
            self.update_rows(cx);
        } else if let Some(row) = self.selection.cursor(&self.rows)
            && let Some(folder) = self.row_of(&self.rows[row].parent)
        {
            self.go_to(folder, cx);
        }
    }

    fn unfold(&mut self, _: &Unfold, _: &mut Window, cx: &mut Context<Self>) {
        self.unfolded.extend(self.selected_folders(false));
        self.update_rows(cx);
    }

    fn selected_folders(&self, is_unfolded: bool) -> Vec<FileId> {
        let selected = self.selection.rows(&self.rows);
        selected.filter(|row| row.kind == RowKind::Folder { is_unfolded }).map(|row| row.id).collect()
    }

    /// Selects as the Finder does. A click without a modifier key also opens the item, or folds
    /// or unfolds the folder.
    fn click(&mut self, index: usize, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else { return };
        window.focus(&self.focus, cx);
        let modifiers = event.modifiers();
        if modifiers.shift {
            self.selection.extend_to(row.id, &self.rows);
        } else if modifiers.platform {
            self.selection.toggle(row.id);
        } else {
            match row.kind {
                RowKind::Folder { is_unfolded } => {
                    let folder = row.id;
                    self.selection.set(Some(folder));
                    if is_unfolded {
                        self.unfolded.remove(&folder);
                    } else {
                        self.unfolded.insert(folder);
                    }
                    self.update_rows(cx);
                }
                RowKind::File if event.click_count() == 2 => cx.open_with_system(&row.path),
                RowKind::Note | RowKind::File => self.go_to(index, cx),
            }
        }
        cx.notify();
    }

    /// A click below the last item lets go of everything.
    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.row_at(event.position).is_none() {
            window.focus(&self.focus, cx);
            self.selection.set(None);
            cx.notify();
        }
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
}

#[cfg(test)]
mod tests;
