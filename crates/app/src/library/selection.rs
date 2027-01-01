//! Which items of the sidebar are selected. Clicks and arrow keys change that as in the Finder.

use std::collections::HashSet;
use std::path::PathBuf;

use simbi_core::tree::FileId;

use super::rows::Row;

/// Only what shows can be selected: nobody should delete what they don't see.
#[derive(Debug, Default)]
pub struct Selection {
    items: HashSet<FileId>,
    /// Where a range starts: the item that was clicked last without Shift.
    anchor: Option<FileId>,
    /// Where the arrow keys go on from: the item that was clicked last.
    cursor: Option<FileId>,
}

impl Selection {
    /// Selects `item` and nothing else.
    pub fn set(&mut self, item: Option<FileId>) {
        self.items = item.into_iter().collect();
        (self.anchor, self.cursor) = (item, item);
    }

    /// Adds `item`, or takes it out again.
    pub fn toggle(&mut self, item: FileId) {
        if !self.items.remove(&item) {
            self.items.insert(item);
        }
        (self.anchor, self.cursor) = (Some(item), Some(item));
    }

    /// Selects everything from the item that was clicked before to `item`. That replaces the
    /// range that was selected like this before, and keeps everything else.
    pub fn extend_to(&mut self, item: FileId, rows: &[Row]) {
        let (Some(anchor), Some(end)) = (place(self.anchor, rows), place(Some(item), rows)) else {
            return self.set(Some(item));
        };
        let range = |end: usize| rows[anchor.min(end)..=anchor.max(end)].iter().map(|row| row.id);
        if let Some(old_end) = place(self.cursor, rows) {
            range(old_end).for_each(|item| _ = self.items.remove(&item));
        }
        self.items.extend(range(end));
        self.cursor = Some(item);
    }

    pub fn set_all(&mut self, rows: &[Row]) {
        self.items = rows.iter().map(|row| row.id).collect();
        self.anchor = rows.first().map(|row| row.id);
        self.cursor = rows.last().map(|row| row.id);
    }

    /// Lets go of what doesn't show any more. Returns whether that was all there was.
    pub fn keep_only(&mut self, rows: &[Row]) -> bool {
        let shown: HashSet<_> = rows.iter().map(|row| row.id).collect();
        let had_items = !self.items.is_empty();
        self.items.retain(|item| shown.contains(item));
        let last = self.rows(rows).last().map(|row| row.id);
        for end in [&mut self.anchor, &mut self.cursor] {
            *end = end.filter(|item| shown.contains(item)).or(last);
        }
        had_items && self.items.is_empty()
    }

    pub fn contains(&self, item: FileId) -> bool {
        self.items.contains(&item)
    }

    /// The selected rows, from top to bottom.
    pub fn rows<'a>(&self, rows: &'a [Row]) -> impl Iterator<Item = &'a Row> {
        rows.iter().filter(|row| self.contains(row.id))
    }

    /// The row the arrow keys go on from.
    pub fn cursor(&self, rows: &[Row]) -> Option<usize> {
        place(self.cursor, rows)
    }

    /// What to move or delete. Whatever is in a selected folder goes along with it.
    pub fn paths(&self, rows: &[Row]) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = Vec::new();
        for row in self.rows(rows) {
            // What a folder holds comes right after it.
            if paths.last().is_none_or(|folder| !row.path.starts_with(folder)) {
                paths.push(row.path.clone());
            }
        }
        paths
    }
}

fn place(item: Option<FileId>, rows: &[Row]) -> Option<usize> {
    rows.iter().position(|row| Some(row.id) == item)
}

#[cfg(test)]
mod tests {
    use simbi_core::FileTree;
    use simbi_core::operations::{create_folder, create_note};
    use tempfile::TempDir;

    use super::super::rows::rows;
    use super::*;

    /// "A" to "E", and "Work", unfolded, with "X" and "Y" in it.
    fn sidebar() -> (TempDir, Vec<Row>) {
        let home = tempfile::tempdir().unwrap();
        let work = create_folder(home.path(), "Work").unwrap();
        for name in ["Y", "X"] {
            create_note(&work, name).unwrap();
        }
        for name in ["E", "D", "C", "B", "A"] {
            create_note(home.path(), name).unwrap();
        }
        let tree = FileTree::scan(home.path());
        let unfolded = HashSet::from([tree.find(&work).unwrap().id]);
        let rows = rows(&tree, home.path(), &unfolded);
        (home, rows)
    }

    fn id(name: &str, rows: &[Row]) -> FileId {
        rows.iter().find(|row| row.name == name).unwrap().id
    }

    fn names(selection: &Selection, rows: &[Row]) -> String {
        selection.rows(rows).map(|row| &*row.name).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_click_with_command_adds_one_item_or_takes_it_out() {
        let (_home, rows) = sidebar();
        let mut selection = Selection::default();
        selection.set(Some(id("A", &rows)));
        selection.toggle(id("C", &rows));
        selection.toggle(id("X", &rows));
        assert_eq!(names(&selection, &rows), "A C X");
        selection.toggle(id("A", &rows));
        selection.toggle(id("X", &rows));
        assert_eq!(names(&selection, &rows), "C");
    }

    #[test]
    fn a_click_with_shift_selects_everything_in_between() {
        let (_home, rows) = sidebar();
        let mut selection = Selection::default();
        selection.set(Some(id("C", &rows)));
        selection.extend_to(id("E", &rows), &rows);
        assert_eq!(names(&selection, &rows), "C D E");
        // The other end stays where it is.
        selection.extend_to(id("B", &rows), &rows);
        assert_eq!(names(&selection, &rows), "B C");
    }

    #[test]
    fn another_range_keeps_what_was_selected_before_it() {
        let (_home, rows) = sidebar();
        let mut selection = Selection::default();
        selection.set(Some(id("A", &rows)));
        selection.toggle(id("C", &rows));
        selection.extend_to(id("E", &rows), &rows);
        assert_eq!(names(&selection, &rows), "A C D E");
        selection.extend_to(id("D", &rows), &rows);
        assert_eq!(names(&selection, &rows), "A C D");
    }

    #[test]
    fn a_range_without_a_start_is_one_item() {
        let (_home, rows) = sidebar();
        let mut selection = Selection::default();
        selection.extend_to(id("B", &rows), &rows);
        assert_eq!(names(&selection, &rows), "B");
    }

    #[test]
    fn what_a_selected_folder_holds_goes_along_with_it() {
        let (home, rows) = sidebar();
        let mut selection = Selection::default();
        selection.set_all(&rows);
        let names = ["A", "B", "C", "D", "E", "Work"].map(|name| home.path().join(name));
        assert_eq!(selection.paths(&rows), names);
        selection.toggle(id("Work", &rows));
        assert_eq!(selection.paths(&rows).len(), 7);
    }

    #[test]
    fn what_does_not_show_is_not_selected() {
        let (_home, rows) = sidebar();
        let mut selection = Selection::default();
        selection.set(Some(id("E", &rows)));
        selection.extend_to(id("X", &rows), &rows);
        let folded: Vec<_> = rows.iter().filter(|row| row.depth == 0).cloned().collect();
        assert!(!selection.keep_only(&folded));
        assert_eq!(names(&selection, &rows), "E Work");
        assert_eq!(selection.cursor(&folded), Some(5), "the arrow keys go on from the last item that is left");
        assert!(selection.keep_only(&[]), "nothing is left");
        assert!(!selection.keep_only(&[]), "and nothing was there any more");
    }
}
