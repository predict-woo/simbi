//! The transcript of the open note.

mod content;
mod deck;
mod into_view;
mod list;
mod panel;
mod player;
mod recording;
mod trouble;

use gpui_kit::{App, Context, Entity, Subscription, Task, Window};
use simbi_core::{Changes, NoteFolder};

pub use content::TranscriptFile;
use content::{Content, Line, LineKind};
pub use list::{ListEvent, TranscriptList};
pub use panel::{TranscriptPanel, rename_speaker};
pub use player::Player;
pub use recording::{LevelMeter, mute_button, preparation, stop_button, talking, time, working};
pub use trouble::banners;

use crate::disk::{self, Disk};

/// The key context of the controls that play the recording.
pub const PLAYER: &str = "Player";

/// Hands the keys to the recording, as soon as someone plays it: the space key pauses instead of
/// typing, the arrow keys skip, and nothing scrolls back to a cursor in the text.
pub fn turn_to_recording(window: &mut Window, cx: &mut App) {
    window.blur(cx);
}

/// `transcript.vtt` as it is right now.
///
/// Someone may be in the middle of writing it. While it makes no sense, the last version that
/// did stays.
pub struct Transcript {
    note: NoteFolder,
    content: Content,
    is_damaged: bool,
    read: Option<Task<()>>,
    /// The file changed while it was being read.
    is_stale: bool,
    _changes: Subscription,
}

impl Transcript {
    /// Shows `file`, which was read in the background, and follows it from there.
    pub fn new(note: NoteFolder, file: TranscriptFile, disk: &Entity<Disk>, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(disk, |this, _, changes: &Changes, cx| {
            if changes.affect(&this.note.transcript_file()) {
                this.read(cx);
            }
        });
        let mut transcript = Self {
            note,
            content: Content::default(),
            is_damaged: false,
            read: None,
            is_stale: false,
            _changes: changes,
        };
        transcript.adopt(file);
        // It may have changed between being read and being watched.
        transcript.read(cx);
        transcript
    }

    pub fn content(&self) -> &Content {
        &self.content
    }

    /// Whether the file can't be understood right now.
    pub fn is_damaged(&self) -> bool {
        self.is_damaged
    }

    /// The note is at another path now.
    pub fn moved(&mut self, note: NoteFolder, cx: &mut Context<Self>) {
        self.note = note;
        // What was read at the old path says nothing any more.
        (self.read, self.is_stale) = (None, false);
        self.read(cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if self.read.is_some() {
            self.is_stale = true;
            return;
        }
        let note = self.note.clone();
        let read = disk::read(
            &cx.entity(),
            move || TranscriptFile::read(&note),
            |this, file, cx| {
                this.read = None;
                if this.adopt(file) {
                    cx.notify();
                }
                if std::mem::take(&mut this.is_stale) {
                    this.read(cx);
                }
            },
            cx,
        );
        self.read = Some(read);
    }

    /// Returns whether anything is different now.
    fn adopt(&mut self, file: TranscriptFile) -> bool {
        let (content, is_damaged) = match file {
            TranscriptFile::Missing => (Some(Content::default()), false),
            TranscriptFile::Damaged => (None, true),
            TranscriptFile::Read(content) => (Some(content), false),
        };
        let has_new_content = content.is_some_and(|content| {
            let is_new = content != self.content;
            self.content = content;
            is_new
        });
        std::mem::replace(&mut self.is_damaged, is_damaged) != is_damaged || has_new_content
    }
}
