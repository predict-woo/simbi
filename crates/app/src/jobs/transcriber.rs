//! Everything that writes the note's transcript, and how far it is.

use gpui_kit::{Context, EventEmitter, SharedString, Task};
use simbi_core::NoteFolder;
use simbi_core::transcript::speaker::RenameError;
use simbi_recording::transcription::{Transcription, TranscriptionStatus};

use crate::follow::follow;
use crate::sound::Sound;

pub struct Transcriber {
    transcription: Transcription,
    status: TranscriptionStatus,
    end: Option<Task<()>>,
    _following: Task<()>,
}

/// Everything that was said until now is in the transcript.
pub struct Transcribed;

impl EventEmitter<Transcribed> for Transcriber {}

impl Transcriber {
    /// Goes on with what an earlier run left.
    pub fn new(note: NoteFolder, sound: &Sound, cx: &mut Context<Self>) -> Self {
        let transcription = sound.open_transcription(note);
        let following = follow(
            transcription.status(),
            |this: &mut Self, status, cx| {
                if status.waiting + status.uploading > 0 && this.end.is_none() {
                    this.wait_for_end(cx);
                }
                if this.status != status {
                    this.status = status;
                    cx.notify();
                }
            },
            cx,
        );
        Self { transcription, status: TranscriptionStatus::default(), end: None, _following: following }
    }

    pub fn transcription(&self) -> &Transcription {
        &self.transcription
    }

    pub fn status(&self) -> &TranscriptionStatus {
        &self.status
    }

    /// Whether the transcript is about to be complete, and nothing holds it up.
    pub fn is_working(&self) -> bool {
        self.end.is_some() && self.status.hold.is_none()
    }

    /// Emits [`Transcribed`] once everything recorded until now is in the transcript. Without
    /// a connection that may take days.
    pub fn wait_for_end(&mut self, cx: &mut Context<Self>) {
        let transcription = self.transcription.clone();
        self.end = Some(cx.spawn(async move |this, cx| {
            let is_transcribed = transcription.complete().await.is_ok();
            // Nobody has to know once the note is gone.
            _ = this.update(cx, |this, cx| {
                this.end = None;
                if is_transcribed {
                    cx.emit(Transcribed);
                }
                cx.notify();
            });
        }));
    }

    /// Renames a speaker everywhere in the transcript.
    pub fn rename_speaker(
        &self,
        from: SharedString,
        to: SharedString,
    ) -> impl Future<Output = Result<(), RenameError>> + use<> {
        let transcription = self.transcription.clone();
        async move { transcription.rename_speaker(&from, &to).await }
    }
}
