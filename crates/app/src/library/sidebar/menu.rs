//! What a right click in the sidebar offers.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, Entity, SharedString, Window, px};
use simbi_core::FileTree;
use simbi_core::tree::{FileId, NodeKind};

use super::Sidebar;
use crate::library::rows::RowKind;
use crate::ui::reveal_in_finder;

impl Sidebar {
    /// The menu for the item under the pointer, together with everything else that is selected.
    pub(super) fn menu_for_items(
        sidebar: &Entity<Self>,
        pointed_at: FileId,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let items: Rc<[PathBuf]> = sidebar.update(cx, |this, cx| {
            this.select_for(pointed_at, cx);
            this.selection.paths(&this.rows).into()
        });
        let menu = match &*items {
            [item] => Self::menu_for_one(sidebar, item, menu, window, cx),
            _ => {
                let gather = window.listener_for(sidebar, {
                    let items = items.clone();
                    move |this, _, window, cx| this.gather(&items, window, cx)
                });
                menu.item(PopupMenuItem::new(format!("New folder with {} items", items.len())).on_click(gather))
            }
        };
        let menu = Self::destinations_menu(sidebar, &items, menu, window, cx);
        let trash = match items.len() {
            1 => "Move to Trash".into(),
            several => SharedString::from(format!("Move {several} items to Trash")),
        };
        menu.item(PopupMenuItem::new("Reveal in Finder").on_click({
            let items = items.clone();
            move |_, _, _| reveal_in_finder(&items)
        }))
        .separator()
        .item(PopupMenuItem::new(trash).on_click(window.listener_for(sidebar, move |this, _, _, cx| {
            this.library.update(cx, |library, cx| library.trash(&items, cx));
        })))
    }

    /// What only makes sense for a single item.
    fn menu_for_one(
        sidebar: &Entity<Self>,
        item: &Path,
        menu: PopupMenu,
        window: &Window,
        cx: &Context<PopupMenu>,
    ) -> PopupMenu {
        let this = sidebar.read(cx);
        let kind = this.row_of(item).map(|row| this.rows[row].kind);
        let rename = window.listener_for(sidebar, {
            let item = item.to_owned();
            move |this, _, window, cx| this.start_renaming(item.clone(), window, cx)
        });
        menu.when(matches!(kind, Some(RowKind::Folder { .. })), |menu| {
            Self::creation_items(sidebar, Some(item), menu, window).separator()
        })
        .item(PopupMenuItem::new("Rename").on_click(rename))
    }

    /// The menu for the notes folder itself.
    pub(super) fn menu_for_folder(sidebar: &Entity<Self>, menu: PopupMenu, window: &Window) -> PopupMenu {
        Self::creation_items(sidebar, None, menu, window)
    }

    fn creation_items(sidebar: &Entity<Self>, folder: Option<&Path>, menu: PopupMenu, window: &Window) -> PopupMenu {
        let (for_note, for_folder) = (folder.map(Path::to_owned), folder.map(Path::to_owned));
        let note = window.listener_for(sidebar, move |this, _, _, cx| {
            this.library.update(cx, |library, cx| library.create_note(for_note.as_deref(), cx));
        });
        let folder = window.listener_for(sidebar, move |this, _, window, cx| {
            this.create_folder(for_folder.as_deref(), window, cx);
        });
        menu.item(PopupMenuItem::new("New note").on_click(note)).item(PopupMenuItem::new("New folder").on_click(folder))
    }

    /// Every folder the items can go to. Dragging them there can be a long way.
    fn destinations_menu(
        sidebar: &Entity<Self>,
        items: &Rc<[PathBuf]>,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let library = sidebar.read(cx).library.read(cx);
        let folders = destinations(library.tree(), library.home().root(), items);
        if folders.is_empty() {
            return menu.item(PopupMenuItem::new("Move to").disabled(true));
        }
        let (sidebar, items) = (sidebar.clone(), items.clone());
        menu.submenu("Move to", window, cx, move |menu, window, _| {
            let menu = menu.scrollable(true).max_h(px(360.)).max_w(px(360.));
            folders.iter().fold(menu, |menu, Destination { name, folder }| {
                let (items, folder) = (items.clone(), folder.clone());
                let go = window.listener_for(&sidebar, move |this, _, _, cx| {
                    this.library.update(cx, |library, cx| library.move_items(&items, &folder, None, cx));
                });
                menu.item(PopupMenuItem::new(name.clone()).on_click(go))
            })
        })
    }
}

#[derive(Debug)]
struct Destination {
    name: SharedString,
    folder: PathBuf,
}

/// The folders in `tree`, which was read from `root`, that would change something for `items`.
fn destinations(tree: &FileTree, root: &Path, items: &[PathBuf]) -> Vec<Destination> {
    let is_useful = |folder: &Path| {
        // A folder can't go into itself.
        !items.iter().any(|item| folder.starts_with(item)) && !items.iter().all(|item| item.parent() == Some(folder))
    };
    let name = |folder: &Path| {
        let names = folder.strip_prefix(root).unwrap_or(folder).iter().map(|name| name.to_string_lossy());
        names.collect::<Vec<_>>().join(" / ").into()
    };
    let folders = tree.walk().filter(|node| matches!(node.kind, NodeKind::Folder(_)));
    let folders = folders.map(|node| Destination { name: name(&node.path), folder: node.path.clone() });
    let home = Destination { name: "Notes folder".into(), folder: root.to_owned() };
    std::iter::once(home).chain(folders).filter(|destination| is_useful(&destination.folder)).collect()
}

#[cfg(test)]
mod tests {
    use simbi_core::operations::{create_folder, create_note};

    use super::*;

    #[test]
    fn items_can_go_to_every_folder_they_are_not_in() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let work = create_folder(root, "Work").unwrap();
        let hiring = create_folder(&work, "Hiring").unwrap();
        create_folder(root, "Personal").unwrap();
        for folder in [root, &work, &hiring] {
            create_note(folder, "Note").unwrap();
        }
        let tree = FileTree::scan(root);
        let names = |items: &[PathBuf]| {
            destinations(&tree, root, items).iter().map(|folder| folder.name.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(names(&[root.join("Note")]), ["Personal", "Work", "Work / Hiring"]);
        assert_eq!(names(&[work.join("Note")]), ["Notes folder", "Personal", "Work / Hiring"]);
        // One of them still has to go to either place.
        let both = [root.join("Note"), work.join("Note")];
        assert_eq!(names(&both), ["Notes folder", "Personal", "Work", "Work / Hiring"]);
        assert_eq!(names(&[work, root.join("Note")]), ["Personal"]);
    }
}
