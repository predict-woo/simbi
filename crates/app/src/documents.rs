//! Markdown files that are open in an editor, kept in step with the disk.
//!
//! A change from outside shows at once, edits are saved by themselves, and when both happen
//! the user decides. An edit is never dropped or written over a newer file without asking.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io, mem};

use gpui_kit::{App, AppContext as _, Context, Entity, Global, Subscription, Task, WeakEntity, Window};
use simbi_core::{Changes, FileName, NoteFolder, operations, write_atomically};
use simbi_editor::{Editor, EditorEvent, EditorOptions};

use crate::disk::{self, Disk};
use crate::settings::SettingsStore;

mod banner;
mod sync;

pub use banner::trouble_banner;
pub use sync::FileText;
use sync::Sync;

/// How long after the last keystroke an edit is saved.
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// How long someone who is writing may stop to think.
const THINKING_TIME: Duration = Duration::from_secs(10);

/// One file and its editor.
pub struct Document {
    path: PathBuf,
    editor: Entity<Editor>,
    sync: Sync,
    /// The last save did not work. The next edit tries again.
    has_save_failed: bool,
    /// The user can only read for now.
    is_locked: bool,
    last_edit: Option<Instant>,
    save: Option<Task<()>>,
    read: Option<Task<()>>,
    _subscriptions: [Subscription; 4],
}

/// What the user has to know about a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The file changed on disk while there were unsaved edits.
    Conflict,
    /// The edits could not be written.
    SaveFailed,
    /// The file is not text, or may not be read.
    Unreadable,
}

/// Every open document, for the moments when all edits have to be on disk.
#[derive(Default)]
pub struct Documents(Vec<WeakEntity<Document>>);

impl Global for Documents {}

impl Documents {
    /// Saves all pending edits: before notes are moved and before an agent reads them.
    pub fn save_all(cx: &mut App) {
        Self::update_all(cx, Document::save);
    }

    /// Brings all edits to disk, because the app is quitting.
    pub fn close_all(cx: &mut App) {
        Self::update_all(cx, |document, cx| document.close(cx));
    }

    fn update_all(cx: &mut App, update: impl Fn(&mut Document, &mut Context<Document>)) {
        let documents = mem::take(&mut cx.default_global::<Self>().0);
        let open = documents.into_iter().filter(|document| document.update(cx, &update).is_ok()).collect();
        cx.default_global::<Self>().0 = open;
    }
}

impl Document {
    /// Opens the file at `path`, which held `text` when it was read in the background.
    pub fn new(
        path: PathBuf,
        text: FileText,
        options: EditorOptions,
        disk: &Entity<Disk>,
        settings: &Entity<SettingsStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sync = Sync::new(text);
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(sync.shown(), options, window, cx);
            editor.set_read_only(sync.is_unreadable(), cx);
            editor.set_spell_check(settings.read(cx).current().spell_check_enabled, cx);
            editor
        });
        let subscriptions = [
            cx.subscribe(&editor, |this, _, event, cx| {
                if *event == EditorEvent::Changed {
                    this.edited(cx);
                }
            }),
            cx.subscribe(disk, |this, _, changes: &Changes, cx| {
                if changes.affect(&this.path) {
                    this.read(cx);
                }
            }),
            cx.observe(settings, |this, settings, cx| {
                let is_on = settings.read(cx).current().spell_check_enabled;
                this.editor.update(cx, |editor, cx| editor.set_spell_check(is_on, cx));
            }),
            // The user can type until the very moment it is closed.
            cx.on_release(Self::close),
        ];
        let this = cx.weak_entity();
        cx.default_global::<Documents>().0.push(this);
        let mut document = Self {
            path,
            editor,
            sync,
            has_save_failed: false,
            is_locked: false,
            last_edit: None,
            save: None,
            read: None,
            _subscriptions: subscriptions,
        };
        // It may have changed between being read and being watched.
        document.read(cx);
        document
    }

    pub fn editor(&self) -> &Entity<Editor> {
        &self.editor
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file is at `path` now.
    pub fn moved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let folder = path.parent().map(Path::to_owned).unwrap_or_default();
        self.editor.update(cx, |editor, cx| editor.set_folder(folder, cx));
        self.path = path;
        // What was read or written at the old path says nothing any more.
        self.read(cx);
        self.save(cx);
    }

    /// Whether the file is there. A note has AI notes once it has the file for them.
    pub fn exists(&self) -> bool {
        !self.sync.is_missing()
    }

    pub fn trouble(&self) -> Option<Trouble> {
        if self.sync.is_unreadable() {
            Some(Trouble::Unreadable)
        } else if self.sync.has_conflict() {
            Some(Trouble::Conflict)
        } else {
            self.has_save_failed.then_some(Trouble::SaveFailed)
        }
    }

    pub fn is_being_read(&self) -> bool {
        self.read.is_some()
    }

    /// Whether the user is in the middle of writing.
    pub fn is_being_edited(&self, cx: &App) -> bool {
        self.last_edit.is_some_and(|edit| cx.background_executor().now() - edit < THINKING_TIME)
    }

    fn text(&self, cx: &mut App) -> String {
        self.editor.update(cx, |editor, _| editor.markdown().to_owned())
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.sync.edited();
        self.last_edit = Some(cx.background_executor().now());
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            // It was saved already if it is closed by now.
            _ = this.update(cx, Self::save);
        }));
    }

    /// Writes pending edits now.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.write(cx);
        if self.read.is_some() {
            // It may show the file as it was before.
            self.read(cx);
        }
        cx.notify();
    }

    /// Saves for the last time. Nobody will be there to settle a conflict or to try again, so
    /// edits that can't be saved go into a file of their own.
    fn close(&mut self, cx: &mut App) {
        self.write(cx);
        if !self.sync.is_edited() {
            return;
        }
        match keep_aside(&self.path, &self.text(cx)) {
            Ok(()) => self.sync.drop_edits(),
            Err(error) => tracing::error!("the edits of {} are lost: {error}", self.path.display()),
        }
    }

    fn write(&mut self, cx: &mut App) {
        self.save = None;
        if !self.sync.wants_saving() {
            return;
        }
        let text = self.text(cx);
        let result = read_file(&self.path).and_then(|current| {
            if self.sync.may_write(&current, &text) {
                write_atomically(&self.path, &text)?;
                self.sync.saved(text);
            }
            Ok(())
        });
        if let Err(error) = &result {
            tracing::error!("saving {} failed: {error}", self.path.display());
        }
        self.has_save_failed = result.is_err();
    }

    /// Shows what the file holds now. A change is noticed by itself, but a little later.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let read = disk::read(&cx.entity(), move || read_file(&path), Self::file_read, cx);
        self.read = Some(read);
    }

    fn file_read(&mut self, file: io::Result<FileText>, cx: &mut Context<Self>) {
        self.read = None;
        let latest = match file {
            Ok(latest) => latest,
            Err(error) => {
                tracing::error!("reading {} after a change failed: {error}", self.path.display());
                return;
            }
        };
        let text = self.text(cx);
        if self.sync.file_changed(latest, &text) {
            self.show_file(cx);
        }
        cx.notify();
    }

    fn show_file(&mut self, cx: &mut Context<Self>) {
        self.save = None;
        let (text, is_unreadable) = (self.sync.shown().to_owned(), self.sync.is_unreadable());
        self.editor.update(cx, |editor, cx| {
            editor.set_markdown(&text, cx);
            editor.set_read_only(is_unreadable || self.is_locked, cx);
        });
    }

    /// Keeps the user from typing while someone else is about to write the file.
    pub fn set_locked(&mut self, is_locked: bool, cx: &mut Context<Self>) {
        self.is_locked = is_locked;
        let is_read_only = is_locked || self.sync.is_unreadable();
        self.editor.update(cx, |editor, cx| editor.set_read_only(is_read_only, cx));
    }

    pub fn is_locked(&self) -> bool {
        self.is_locked
    }

    /// Settles a conflict: shows the file and drops the edits.
    pub fn take_file(&mut self, cx: &mut Context<Self>) {
        self.sync.drop_edits();
        self.show_file(cx);
        cx.notify();
    }

    /// Settles a conflict: keeps the edits and replaces the file, unless it changed yet again.
    pub fn keep_edits(&mut self, cx: &mut Context<Self>) {
        self.sync.keep_edits();
        self.save(cx);
    }
}

/// Reads a file to show it. One that can't be read is left alone.
pub fn read_text(path: &Path) -> FileText {
    read_file(path).unwrap_or_else(|error| {
        tracing::error!("reading {} failed: {error}", path.display());
        FileText::Unreadable
    })
}

/// Reads a file that may be missing or may not be text. Without its folder it isn't missing: the
/// folder was moved, and we will hear where to.
fn read_file(path: &Path) -> io::Result<FileText> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(FileText::Text(text)),
        Err(error) => match error.kind() {
            io::ErrorKind::NotFound if path.parent().is_some_and(Path::exists) => Ok(FileText::Missing),
            io::ErrorKind::InvalidData | io::ErrorKind::PermissionDenied => Ok(FileText::Unreadable),
            _ => Err(error),
        },
    }
}

/// Writes edits of the file at `path` into a new file: among the attached files of a note, where
/// the user sees it, and otherwise next to the original.
fn keep_aside(path: &Path, edits: &str) -> io::Result<()> {
    let folder = path.parent().filter(|folder| folder.exists()).ok_or(io::ErrorKind::NotFound)?;
    let folder = if NoteFolder::exists_at(folder) { NoteFolder::new(folder).files_dir() } else { folder.to_owned() };
    fs::create_dir_all(&folder)?;
    let name = format!("Unsaved edits of {}", FileName::of(path));
    write_atomically(&folder.join(operations::available_file_name(&folder, &name)), edits)
}

#[cfg(test)]
mod tests;
