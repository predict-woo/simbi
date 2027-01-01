//! The list of notes at the window's left side.

mod editing;

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Input};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DragMoveEvent, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, ParentElement as _, Render, Role, ScrollStrategy,
    StatefulInteractiveElement, Styled as _, Subscription, UniformListScrollHandle, Window, actions, div, rems,
    uniform_list,
};
use simbi_core::tree::FileId;

use editing::Renaming;

use super::dragging::{DragPreview, DraggedItem, DropTarget, Hover, Mark, drop_target};
use super::rows::{Row, RowKind, folders_around, rows};
use super::{Library, LibraryEvent};

actions!(
    sidebar,
    [
        /// Goes to the item above.
        SelectPrevious,
        /// Goes to the item below.
        SelectNext,
        /// Folds the folder, or goes to the folder around the item.
        Fold,
        /// Unfolds the folder.
        Unfold,
        /// Edits the item's name in place.
        Rename,
        /// Moves the item to the Trash.
        Trash,
    ]
);

const KEY_CONTEXT: &str = "Sidebar";

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(KEY_CONTEXT)),
        KeyBinding::new("left", Fold, Some(KEY_CONTEXT)),
        KeyBinding::new("right", Unfold, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Rename, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-backspace", Trash, Some(KEY_CONTEXT)),
    ]);
}

pub struct Sidebar {
    library: Entity<Library>,
    focus: FocusHandle,
    rows: Vec<Row>,
    unfolded: HashSet<FileId>,
    /// The row the arrow keys start from. It follows the open item, and can also be a folder.
    cursor: Option<PathBuf>,
    renaming: Option<Renaming>,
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
                LibraryEvent::Opened | LibraryEvent::Moved(_) => {
                    let path = library.read(cx).open_path().map(Path::to_owned);
                    this.show(path, cx);
                }
                LibraryEvent::Failed(_) => {}
            }),
        ];
        let mut sidebar = Self {
            library,
            focus: cx.focus_handle(),
            rows: Vec::new(),
            unfolded: HashSet::new(),
            cursor: None,
            renaming: None,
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
        cx.notify();
    }

    /// Puts the cursor on the item at `path` and brings it into view.
    fn show(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.cursor = path;
        if let Some(path) = &self.cursor {
            self.unfolded.extend(folders_around(self.library.read(cx).tree(), path));
        }
        self.update_rows(cx);
        if let Some(row) = self.cursor_row() {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    fn cursor_row(&self) -> Option<usize> {
        let cursor = self.cursor.as_ref()?;
        self.rows.iter().position(|row| row.path == *cursor)
    }

    /// Moves the cursor to a row and opens what it stands for.
    fn go_to(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else { return };
        let (path, kind) = (row.path.clone(), row.kind);
        self.cursor = Some(path.clone());
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        if !matches!(kind, RowKind::Folder { .. }) {
            self.library.update(cx, |library, cx| library.open(&path, cx));
        }
        cx.notify();
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        let last = self.rows.len().saturating_sub(1);
        self.go_to(self.cursor_row().map_or(last, |row| row.saturating_sub(1)), cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to(self.cursor_row().map_or(0, |row| (row + 1).min(self.rows.len().saturating_sub(1))), cx);
    }

    fn fold(&mut self, _: &Fold, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.cursor_row().map(|index| &self.rows[index]) else { return };
        if row.kind == (RowKind::Folder { is_unfolded: true }) {
            self.set_unfolded(row.id, false, cx);
        } else if let Some(folder) = self.rows.iter().position(|other| *other.path == *row.parent) {
            self.go_to(folder, cx);
        }
    }

    fn unfold(&mut self, _: &Unfold, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.cursor_row().map(|index| &self.rows[index]) else { return };
        if matches!(row.kind, RowKind::Folder { .. }) {
            self.set_unfolded(row.id, true, cx);
        }
    }

    fn set_unfolded(&mut self, folder: FileId, is_unfolded: bool, cx: &mut Context<Self>) {
        if is_unfolded {
            self.unfolded.insert(folder);
        } else {
            self.unfolded.remove(&folder);
        }
        self.update_rows(cx);
    }

    fn click(&mut self, index: usize, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else { return };
        window.focus(&self.focus, cx);
        match row.kind {
            RowKind::Folder { is_unfolded } => {
                self.cursor = Some(row.path.clone());
                self.set_unfolded(row.id, !is_unfolded, cx);
            }
            RowKind::File if event.click_count() == 2 => cx.open_with_system(&row.path),
            RowKind::Note | RowKind::File => self.go_to(index, cx),
        }
    }
}

/// Dragging.
impl Sidebar {
    fn drag_moved(&mut self, event: &DragMoveEvent<DraggedItem>, cx: &mut Context<Self>) {
        let dragged = event.drag(cx).path.clone();
        let target = event.bounds.contains(&event.event.position).then(|| {
            let hover = self.hovered_row(event);
            drop_target(&self.rows, self.library.read(cx).home().root(), hover, &dragged)
        });
        let target = target.flatten();
        if self.drop != target {
            self.drop = target;
            cx.notify();
        }
    }

    fn hovered_row(&self, event: &DragMoveEvent<DraggedItem>) -> Option<Hover> {
        let state = self.scroll.0.borrow();
        let height = state.last_item_size?.contents.height / self.rows.len().max(1) as f32;
        let distance = event.event.position.y - event.bounds.top() - state.base_handle.offset().y;
        let rows = (distance / height).max(0.);
        ((rows as usize) < self.rows.len()).then_some(Hover { row: rows as usize, height: rows.fract() })
    }

    fn drop_item(&mut self, item: &DraggedItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.drop.take() {
            self.library.update(cx, |library, cx| library.move_item(&item.path, &target.folder, target.index, cx));
        }
        cx.notify();
    }
}

/// Drawing.
impl Sidebar {
    fn render_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // The target stays behind when a drag ends elsewhere.
        let mark = self.drop.as_ref().filter(|_| cx.has_active_drag()).map(|target| target.mark);
        range.map(|index| self.render_row(index, mark, window, cx)).collect()
    }

    fn render_row(&self, index: usize, mark: Option<Mark>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let row = &self.rows[index];
        let is_open = self.library.read(cx).open_path() == Some(row.path.as_path());
        let has_cursor = self.cursor.as_deref() == Some(row.path.as_path()) && self.focus.is_focused(window);
        let (icon, is_unfolded) = match row.kind {
            RowKind::Folder { is_unfolded: true } => (Some(IconName::ChevronDown), Some(true)),
            RowKind::Folder { is_unfolded: false } => (Some(IconName::ChevronRight), Some(false)),
            RowKind::Note => (None, None),
            RowKind::File => (Some(IconName::Paperclip), None),
        };
        let name = match &self.renaming {
            Some(renaming) if renaming.path == row.path => div()
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel_renaming(window, cx)))
                .child(Input::new(&renaming.name).xsmall())
                .into_any_element(),
            _ => div().truncate().child(row.name.clone()).into_any_element(),
        };
        let line = |is_above: bool| {
            div()
                .absolute()
                .left(rems(0.5 + row.depth as f32))
                .right_2()
                .map(|line| if is_above { line.top_0() } else { line.bottom_0() })
                .h_0p5()
                .rounded_full()
                .bg(theme.drag_border)
        };
        let dragged = DraggedItem { path: row.path.clone(), name: row.name.clone() };
        let hover = theme.accent;

        h_flex()
            .id(("row", index))
            .role(Role::TreeItem)
            .aria_label(row.name.clone())
            .aria_level(row.depth + 1)
            .aria_selected(is_open)
            .when(has_cursor, StatefulInteractiveElement::aria_active_descendant)
            .when_some(is_unfolded, StatefulInteractiveElement::aria_expanded)
            .relative()
            .w_full()
            .h_7()
            .px_2()
            .child(
                h_flex()
                    .id("item")
                    .size_full()
                    .gap_1()
                    .pl(rems(0.25 + row.depth as f32))
                    .pr_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.transparent)
                    .text_sm()
                    .text_color(if row.kind == RowKind::File {
                        theme.muted_foreground
                    } else {
                        theme.sidebar_foreground
                    })
                    .when(is_unfolded.is_some(), |item| item.font_weight(FontWeight::MEDIUM))
                    .when(!is_open, |item| item.hover(|item| item.bg(hover)))
                    .when(is_open, |item| item.bg(theme.sidebar_accent).text_color(theme.sidebar_accent_foreground))
                    .when(has_cursor && !is_open, |item| item.border_color(theme.ring))
                    .when(mark == Some(Mark::Into(index)), |item| item.bg(theme.drop_target))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size_4()
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(icon.map(|icon| Icon::new(icon).xsmall().text_color(theme.muted_foreground))),
                    )
                    .child(div().flex_1().min_w_0().child(name)),
            )
            .when(mark == Some(Mark::Above(index)), |item| item.child(line(true)))
            .when(mark == Some(Mark::Below(index)), |item| item.child(line(false)))
            .on_click(cx.listener(move |this, event, window, cx| this.click(index, event, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.cursor = this.rows.get(index).map(|row| row.path.clone());
                    cx.notify();
                }),
            )
            .on_drag(dragged, |item, position, _, cx| cx.new(|_| DragPreview::new(item.name.clone(), position)))
            .context_menu({
                let (sidebar, row) = (cx.entity(), row.clone());
                move |menu, window, _| Self::menu(&sidebar, Some(&row), menu, window)
            })
            .into_any_element()
    }
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_root_target = cx.has_active_drag() && self.drop.as_ref().is_some_and(|drop| drop.mark == Mark::Root);
        let list = uniform_list("notes", self.rows.len(), cx.processor(Self::render_rows))
            .track_scroll(&self.scroll)
            .size_full()
            .pb_4();
        v_flex()
            .id("sidebar-list")
            .role(Role::Tree)
            .aria_label("Notes")
            .size_full()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::fold))
            .on_action(cx.listener(Self::unfold))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::trash))
            .on_drag_move(cx.listener(|this, event, _, cx| this.drag_moved(event, cx)))
            .on_drop(cx.listener(Self::drop_item))
            .when(is_root_target, |list| list.bg(cx.theme().drop_target))
            .child(list)
            .vertical_scrollbar(&self.scroll)
            .context_menu({
                let sidebar = cx.entity();
                move |menu, window, _| Self::menu(&sidebar, None, menu, window)
            })
    }
}
