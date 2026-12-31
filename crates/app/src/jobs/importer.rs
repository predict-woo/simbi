//! Making audio and video files part of the note's recording.

use std::path::Path;

use gpui_kit::{Context, EventEmitter, SharedString, Task};
use simbi_core::{FileName, NoteFolder};
use simbi_recording::import::{Import, ImportStage};
use simbi_recording::transcription::Transcription;

use super::JobContext;
use crate::follow::follow;

pub struct Importer {
    note: NoteFolder,
    context: JobContext,
    transcription: Transcription,
    /// The first one is running, the others wait for it.
    imports: Vec<Running>,
    failure: Option<SharedString>,
}

pub struct Running {
    pub file: FileName,
    pub stage: ImportStage,
    _following: Task<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImporterEvent {
    /// An import has started or is over, or `audio.webm` is complete. How far it is
    /// otherwise, is only worth a `notify`.
    Changed,
    /// All of a file is in the transcript.
    Imported,
}

impl EventEmitter<ImporterEvent> for Importer {}

impl Importer {
    pub fn new(note: NoteFolder, context: JobContext, transcription: Transcription) -> Self {
        Self { note, context, transcription, imports: Vec::new(), failure: None }
    }

    pub fn current(&self) -> Option<&Running> {
        self.imports.first()
    }

    pub fn is_active(&self) -> bool {
        !self.imports.is_empty()
    }

    /// Whether `audio.webm` is growing, which must not be played then.
    pub fn is_writing_audio(&self) -> bool {
        self.imports.iter().any(|import| matches!(import.stage, ImportStage::Analyzing { .. }))
    }

    /// Why the last file isn't part of the note.
    pub fn failure(&self) -> Option<&SharedString> {
        self.failure.as_ref()
    }

    /// Imports `file` as soon as nothing else is being added to the note.
    pub fn start(&mut self, file: &Path, cx: &mut Context<Self>) {
        let name = FileName::of(file);
        if self.imports.iter().any(|import| import.file == name) {
            return;
        }
        let models = self.context.sound.models.check_out();
        let fixer = self.context.agents.fixer(&self.note);
        let import = Import::start(&self.transcription, file, models, fixer);
        let following = follow(
            import.stage(),
            {
                let name = name.clone();
                move |this: &mut Self, stage, cx| this.advance(&name, stage, cx)
            },
            cx,
        );
        self.imports.push(Running { file: name, stage: ImportStage::Waiting, _following: following });
        self.failure = None;
        cx.emit(ImporterEvent::Changed);
        cx.notify();
    }

    fn advance(&mut self, file: &FileName, stage: ImportStage, cx: &mut Context<Self>) {
        let Some(index) = self.imports.iter().position(|import| import.file == *file) else { return };
        let was_writing_audio = self.is_writing_audio();
        let is_imported = matches!(stage, ImportStage::Finished);
        let is_over = is_imported || matches!(stage, ImportStage::Failed(_));
        if let ImportStage::Failed(error) = &stage {
            self.failure = Some(error.to_string().into());
        }
        if is_over {
            self.imports.remove(index);
        } else {
            self.imports[index].stage = stage;
        }
        if is_over || was_writing_audio != self.is_writing_audio() {
            cx.emit(ImporterEvent::Changed);
        }
        if is_imported {
            cx.emit(ImporterEvent::Imported);
        }
        cx.notify();
    }
}
