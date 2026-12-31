//! Where an item that is dragged over the sidebar would land.

use std::path::{Path, PathBuf};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    Context, IntoElement, ParentElement as _, Pixels, Point, Render, SharedString, Styled as _, Window, div,
};

use super::rows::{Row, RowKind};

/// An item on its way through the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedItem {
    pub path: PathBuf,
    pub name: SharedString,
}

/// Where the pointer is within a row, from its top (0) to its bottom (1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hover {
    pub row: usize,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropTarget {
    pub folder: PathBuf,
    /// The place in `folder`; `None` for the end.
    pub index: Option<usize>,
    pub mark: Mark,
}

/// How a target shows in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// A folder that will take the item.
    Into(usize),
    /// A line above a row, indented to its depth.
    Above(usize),
    /// A line below a row.
    Below(usize),
    /// No row stands for the notes folder itself.
    Root,
}

/// Finds the target for `dragged`. Below the last row, where there is no `hover`, it goes to
/// the end of `root`. A folder can't go into itself.
pub fn drop_target(rows: &[Row], root: &Path, hover: Option<Hover>, dragged: &Path) -> Option<DropTarget> {
    let target = match hover.and_then(|hover| Some((hover, rows.get(hover.row)?))) {
        None => DropTarget { folder: root.to_owned(), index: None, mark: Mark::Root },
        Some((Hover { row, height }, at)) => match at.kind {
            RowKind::Folder { .. } if (0.25..0.75).contains(&height) => {
                DropTarget { folder: at.path.clone(), index: None, mark: Mark::Into(row) }
            }
            // The space under an unfolded folder is the start of what it holds.
            RowKind::Folder { is_unfolded: true } if height >= 0.75 => {
                DropTarget { folder: at.path.clone(), index: Some(0), mark: Mark::Into(row) }
            }
            _ => {
                let is_below = height >= 0.5;
                DropTarget {
                    folder: at.parent.to_path_buf(),
                    index: Some(at.index + usize::from(is_below)),
                    mark: if is_below { Mark::Below(row) } else { Mark::Above(row) },
                }
            }
        },
    };
    (!target.folder.starts_with(dragged)).then_some(target)
}

/// The name that follows the pointer.
pub struct DragPreview {
    name: SharedString,
    grabbed_at: Point<Pixels>,
}

impl DragPreview {
    pub fn new(name: SharedString, grabbed_at: Point<Pixels>) -> Self {
        Self { name, grabbed_at }
    }
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().pl(self.grabbed_at.x).pt(self.grabbed_at.y).child(
            div()
                .px_2()
                .py_1()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .text_sm()
                .shadow_md()
                .child(self.name.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use simbi_core::FileTree;
    use simbi_core::operations::{create_folder, create_note};
    use tempfile::TempDir;

    use super::super::rows::rows;
    use super::*;

    /// "Work", unfolded, with "Standup" in it, and then "Ideas".
    fn sidebar() -> (TempDir, Vec<Row>) {
        let home = tempfile::tempdir().unwrap();
        create_note(home.path(), "Ideas").unwrap();
        let work = create_folder(home.path(), "Work").unwrap();
        create_note(&work, "Standup").unwrap();
        simbi_core::SidebarOrder::of(home.path()).pin_first("Work".into());
        let tree = FileTree::scan(home.path());
        let unfolded = HashSet::from([tree.find(&work).unwrap().id]);
        let rows = rows(&tree, home.path(), &unfolded);
        assert_eq!(rows.iter().map(|row| &*row.name).collect::<Vec<_>>(), ["Work", "Standup", "Ideas"]);
        (home, rows)
    }

    fn at(row: usize, height: f32) -> Option<Hover> {
        Some(Hover { row, height })
    }

    #[test]
    fn a_line_between_rows_means_that_place_in_their_folder() {
        let (home, rows) = sidebar();
        let target = |hover| drop_target(&rows, home.path(), hover, Path::new("/elsewhere")).unwrap();
        assert_eq!(target(at(2, 0.2)), DropTarget { folder: home.path().into(), index: Some(1), mark: Mark::Above(2) });
        assert_eq!(
            target(at(1, 0.9)),
            DropTarget { folder: home.path().join("Work"), index: Some(1), mark: Mark::Below(1) }
        );
        assert_eq!(target(None), DropTarget { folder: home.path().into(), index: None, mark: Mark::Root });
    }

    #[test]
    fn the_middle_of_a_folder_means_into_it() {
        let (home, rows) = sidebar();
        let target = |height| drop_target(&rows, home.path(), at(0, height), Path::new("/elsewhere")).unwrap();
        let work = home.path().join("Work");
        assert_eq!(target(0.5), DropTarget { folder: work.clone(), index: None, mark: Mark::Into(0) });
        assert_eq!(target(0.9), DropTarget { folder: work, index: Some(0), mark: Mark::Into(0) });
        assert_eq!(target(0.1).folder, home.path());
    }

    #[test]
    fn a_folder_cannot_go_into_itself() {
        let (home, rows) = sidebar();
        let work = home.path().join("Work");
        assert_eq!(drop_target(&rows, home.path(), at(0, 0.5), &work), None);
        assert_eq!(drop_target(&rows, home.path(), at(1, 0.5), &work), None);
        assert!(drop_target(&rows, home.path(), at(2, 0.5), &work).is_some());
    }
}
