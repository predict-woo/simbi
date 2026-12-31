//! How the text in an editor relates to its file. No files are touched here.

/// What was found at a document's path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileText {
    Missing,
    Text(String),
    /// Something that can't be shown, and so must not be written over.
    Unreadable,
}

impl FileText {
    fn as_str(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Missing | Self::Unreadable => "",
        }
    }
}

#[derive(Debug)]
pub(super) struct Sync {
    /// The file as it was last read or written.
    file: FileText,
    /// The editor holds something the file does not.
    is_edited: bool,
    /// What the file changed to while there were edits.
    conflict: Option<FileText>,
}

impl Sync {
    pub fn new(file: FileText) -> Self {
        Self { file, is_edited: false, conflict: None }
    }

    /// The text to show while there are no edits.
    pub fn shown(&self) -> &str {
        self.file.as_str()
    }

    pub fn is_missing(&self) -> bool {
        self.file == FileText::Missing
    }

    pub fn is_unreadable(&self) -> bool {
        self.file == FileText::Unreadable
    }

    pub fn has_conflict(&self) -> bool {
        self.conflict.is_some()
    }

    pub fn is_edited(&self) -> bool {
        self.is_edited
    }

    pub fn wants_saving(&self) -> bool {
        self.is_edited && self.conflict.is_none() && !self.is_unreadable()
    }

    pub fn edited(&mut self) {
        self.is_edited = true;
    }

    /// Takes in what the file holds now, while the editor holds `text`. Returns whether the
    /// editor has to show it.
    pub fn file_changed(&mut self, latest: FileText, text: &str) -> bool {
        if latest == self.file {
            return false;
        }
        if self.is_edited && latest.as_str() != text {
            self.conflict = Some(latest);
            return false;
        }
        let must_show = !self.is_edited;
        self.settle(latest);
        must_show
    }

    /// Whether `text` may replace the file, which holds `current` right now.
    pub fn may_write(&mut self, current: &FileText, text: &str) -> bool {
        if *current != self.file && current.as_str() != text {
            self.conflict = Some(current.clone());
            return false;
        }
        // An empty file for text that isn't there would be a change nobody made. AI notes, for
        // one, count as written once their file exists.
        if current.as_str() == text {
            self.settle(current.clone());
            return false;
        }
        true
    }

    pub fn saved(&mut self, text: String) {
        self.settle(FileText::Text(text));
    }

    /// The file counts, and not what the editor holds.
    pub fn drop_edits(&mut self) {
        let latest = self.conflict.take().unwrap_or_else(|| self.file.clone());
        self.settle(latest);
    }

    pub fn keep_edits(&mut self) {
        if let Some(latest) = self.conflict.take() {
            self.file = latest;
        }
    }

    fn settle(&mut self, file: FileText) {
        *self = Self::new(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> FileText {
        FileText::Text(text.into())
    }

    fn edited(file: FileText) -> Sync {
        let mut sync = Sync::new(file);
        sync.edited();
        sync
    }

    #[test]
    fn a_change_from_outside_shows_while_there_are_no_edits() {
        let mut sync = Sync::new(text("old"));
        assert!(sync.file_changed(text("new"), "old"));
        assert_eq!(sync.shown(), "new");
        assert!(!sync.file_changed(text("new"), "new"), "nothing changed");
    }

    #[test]
    fn a_change_under_edits_is_a_conflict_until_the_user_decides() {
        let mut sync = edited(text("old"));
        assert!(!sync.file_changed(text("theirs"), "mine"));
        assert!(sync.has_conflict() && !sync.wants_saving());

        sync.drop_edits();
        assert_eq!((sync.shown(), sync.has_conflict(), sync.wants_saving()), ("theirs", false, false));
    }

    #[test]
    fn keeping_the_edits_replaces_only_the_version_the_user_was_asked_about() {
        let mut sync = edited(text("old"));
        sync.file_changed(text("theirs"), "mine");
        sync.keep_edits();
        assert!(sync.wants_saving() && sync.may_write(&text("theirs"), "mine"));
        assert!(!sync.may_write(&text("theirs again"), "mine"));
        assert!(sync.has_conflict());
    }

    #[test]
    fn the_same_change_on_both_sides_is_no_conflict() {
        let mut sync = edited(text("old"));
        assert!(!sync.file_changed(text("same"), "same"), "the editor shows it already");
        assert!(!sync.has_conflict() && !sync.wants_saving());
    }

    #[test]
    fn a_file_that_changed_unnoticed_is_not_written_over() {
        let mut sync = edited(text("old"));
        assert!(!sync.may_write(&text("theirs"), "mine"));
        assert!(sync.has_conflict());
    }

    #[test]
    fn a_missing_file_is_not_created_for_no_text() {
        let mut sync = edited(FileText::Missing);
        assert!(!sync.may_write(&FileText::Missing, ""));
        assert!(sync.is_missing() && !sync.wants_saving());
        sync.edited();
        assert!(sync.may_write(&FileText::Missing, "words"));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_saved_over() {
        assert!(!edited(FileText::Unreadable).wants_saving());
    }
}
