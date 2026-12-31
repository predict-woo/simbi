//! The files attached to a note, and turning them into Markdown for the agents.
//!
//! Whatever is in the note's `files/` is attached, no matter who put it there. Each gets
//! converted into `context/`, once, by a Codex thread of its own.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use gpui_kit::{AppContext as _, Context, Subscription, Task};
use simbi_codex::{ConversionTurn, ServerEvent, ThreadHold, follow_conversion};
use simbi_core::note::{Conversion, ConversionStatus};
use simbi_core::{Changes, FileName, NoteFolder, NoteState, operations};

use super::JobContext;
use crate::disk;

pub struct Files {
    note: NoteFolder,
    context: JobContext,
    found: Vec<Found>,
    /// The conversions that run right now. Dropping one ends it.
    converting: HashMap<FileName, Task<()>>,
    /// Files whose thread the user went on in, from a viewer. The hold keeps the thread from
    /// being archived when they close it in the middle of a turn.
    continued: HashMap<FileName, ThreadHold>,
    /// Files that could not be converted since the app started. The note's state says so too,
    /// but when it can't be written they must not be tried over and over.
    failed: HashSet<FileName>,
    /// How many times files are being copied in.
    copying: usize,
    copy_error: Option<String>,
    read: Option<Task<()>>,
    _events: Task<()>,
    _subscriptions: [Subscription; 2],
}

/// What the disk says about one attached file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Found {
    name: FileName,
    conversion: Option<Conversion>,
    is_converted: bool,
}

/// An attached file, as the user sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachedFile {
    pub name: FileName,
    pub state: FileState,
    /// The Codex thread that converted it.
    pub thread: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    /// It gets converted once ChatGPT is connected.
    Waiting,
    Converting,
    Done,
    Failed,
}

impl Files {
    pub fn new(note: NoteFolder, context: JobContext, cx: &mut Context<Self>) -> Self {
        let JobContext { codex, disk, .. } = context.clone();
        let mut events = codex.read(cx).server().events();
        let following = cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                if this.update(cx, |this, cx| this.follow(&event, cx)).is_err() {
                    return;
                }
            }
        });
        let subscriptions = [
            cx.observe(&codex, |this, _, cx| this.convert_new(cx)),
            cx.subscribe(&disk, |this, _, changes: &Changes, cx| {
                let places = [this.note.files_dir(), this.note.context_dir(), this.note.state_file()];
                if places.iter().any(|place| changes.affect(place)) {
                    this.refresh(cx);
                }
            }),
        ];
        let mut files = Self {
            note,
            context,
            found: Vec::new(),
            converting: HashMap::new(),
            continued: HashMap::new(),
            failed: HashSet::new(),
            copying: 0,
            copy_error: None,
            read: None,
            _events: following,
            _subscriptions: subscriptions,
        };
        files.refresh(cx);
        files
    }

    pub fn list(&self) -> impl Iterator<Item = AttachedFile> {
        self.found.iter().map(|found| AttachedFile {
            name: found.name.clone(),
            state: self.state_of(found),
            thread: found.conversion.as_ref().and_then(|conversion| conversion.thread_id.clone()),
        })
    }

    fn state_of(&self, found: &Found) -> FileState {
        if self.is_working_on(&found.name) {
            return FileState::Converting;
        }
        if self.failed.contains(&found.name) {
            return FileState::Failed;
        }
        match found.conversion.as_ref().map(|conversion| conversion.status) {
            Some(ConversionStatus::Failed) => FileState::Failed,
            Some(ConversionStatus::Done) if found.is_converted => FileState::Done,
            // A new file, one whose result was deleted, or a conversion that nobody works on any
            // more because the app quit.
            _ => FileState::Waiting,
        }
    }

    /// Whether Codex is busy with the file right now.
    pub fn is_working_on(&self, name: &FileName) -> bool {
        self.converting.contains_key(name) || self.continued.contains_key(name)
    }

    pub fn is_converting(&self) -> bool {
        !self.converting.is_empty() || !self.continued.is_empty()
    }

    pub fn is_copying(&self) -> bool {
        self.copying > 0
    }

    /// Why the last files could not be added.
    pub fn copy_error(&self) -> Option<&str> {
        self.copy_error.as_deref()
    }

    pub fn dismiss_copy_error(&mut self, cx: &mut Context<Self>) {
        self.copy_error = None;
        cx.notify();
    }
}

/// Following the disk and the threads.
impl Files {
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let note = self.note.clone();
        let read = disk::read(
            &cx.entity(),
            move || find(&note),
            |this, found, cx| {
                this.read = None;
                if this.found != found {
                    this.found = found;
                    cx.notify();
                }
                this.convert_new(cx);
            },
            cx,
        );
        self.read = Some(read);
    }

    /// Starts converting every file that is waiting for it, if Codex can.
    fn convert_new(&mut self, cx: &mut Context<Self>) {
        if !self.context.codex.read(cx).is_connected() {
            return;
        }
        let waiting: Vec<_> = self
            .found
            .iter()
            .filter(|found| self.state_of(found) == FileState::Waiting)
            .map(|found| found.name.clone())
            .collect();
        for name in waiting {
            self.convert(name, cx);
        }
    }

    fn convert(&mut self, name: FileName, cx: &mut Context<Self>) {
        let (agents, note, file) = (self.context.agents.clone(), self.note.clone(), name.clone());
        let conversion = cx.spawn(async move |this, cx| {
            let result = agents.convert(&note, &file).await;
            if let Err(error) = &result {
                tracing::error!("converting {file} failed: {error}");
            }
            // The result is on disk for whoever opens the note next.
            _ = this.update(cx, |this, cx| {
                if result.is_err() {
                    this.failed.insert(file.clone());
                }
                // What was found before says that the file still needs converting.
                if let Some(found) = this.found.iter_mut().find(|found| found.name == file) {
                    *found = find_one(&this.note, file.clone(), &NoteState::current(&this.note));
                }
                this.converting.remove(&file);
                cx.notify();
                this.refresh(cx);
            });
        });
        self.converting.insert(name, conversion);
        cx.notify();
    }

    fn follow(&mut self, event: &ServerEvent, cx: &mut Context<Self>) {
        if *event == ServerEvent::ConnectionLost {
            if !self.continued.is_empty() {
                self.continued.clear();
                self.refresh(cx);
            }
            return;
        }
        let converting: HashSet<FileName> = self.converting.keys().cloned().collect();
        match follow_conversion(event, &self.note, &converting) {
            Some(ConversionTurn::Started { file, thread }) => {
                let hold = self.context.codex.read(cx).server().hold(thread);
                self.failed.remove(&file);
                self.continued.insert(file, hold);
            }
            Some(ConversionTurn::Ended { file }) => _ = self.continued.remove(&file),
            None => return,
        }
        self.refresh(cx);
        cx.notify();
    }
}

/// What the user can do.
impl Files {
    /// Copies files into the note. The originals stay as they are.
    pub fn add(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.copying += 1;
        self.copy_error = None;
        cx.notify();
        let note = self.note.clone();
        let copying =
            cx.background_spawn(async move { paths.iter().try_for_each(|path| operations::attach(&note, path)) });
        cx.spawn(async move |this, cx| {
            let result = copying.await;
            _ = this.update(cx, |this, cx| {
                this.copying -= 1;
                this.copy_error = result.err().map(|error| error.to_string());
                cx.notify();
                this.refresh(cx);
            });
        })
        // A copy that was started also ends when the note is closed.
        .detach();
    }

    /// Converts a file again.
    pub fn retry(&mut self, name: &FileName, cx: &mut Context<Self>) {
        self.forget(name);
        self.refresh(cx);
    }

    /// Moves a file and what was made from it to the Trash.
    pub fn remove(&mut self, name: &FileName, cx: &mut Context<Self>) {
        self.converting.remove(name);
        for path in [self.file(name), self.note.context_file(name.as_str())] {
            if path.exists()
                && let Err(error) = operations::trash(&path)
            {
                tracing::error!("removing {name} failed: {error}");
            }
        }
        self.forget(name);
        self.found.retain(|found| found.name != *name);
        self.refresh(cx);
        cx.notify();
    }

    pub fn file(&self, name: &FileName) -> PathBuf {
        self.note.files_dir().join(name.as_str())
    }

    fn forget(&mut self, name: &FileName) {
        self.failed.remove(name);
        self.continued.remove(name);
        if let Err(error) = NoteState::update(&self.note, |state| state.conversions.remove(name)) {
            tracing::error!("forgetting the conversion of {name} failed: {error}");
        }
    }
}

/// Everything in the note's `files/`, by name.
fn find(note: &NoteFolder) -> Vec<Found> {
    // Most notes have no such folder.
    let Ok(entries) = fs::read_dir(note.files_dir()) else { return Vec::new() };
    let mut names: Vec<FileName> = entries.flatten().map(|entry| FileName::of(&entry.path())).collect();
    names.retain(|name| !name.as_str().starts_with('.'));
    names.sort();
    let state = NoteState::current(note);
    names.into_iter().map(|name| find_one(note, name, &state)).collect()
}

fn find_one(note: &NoteFolder, name: FileName, state: &NoteState) -> Found {
    Found {
        conversion: state.conversions.get(&name).cloned(),
        is_converted: note.context_file(name.as_str()).exists(),
        name,
    }
}
