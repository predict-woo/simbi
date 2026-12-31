//! The task that owns a note's transcript.

use std::collections::{HashSet, VecDeque};
use std::ops::ControlFlow;
use std::sync::Arc;

use simbi_codex::FixerPass;
use simbi_core::note::{ImportStatus, MediaImport, RecordingState};
use simbi_core::transcript::speaker;
use simbi_core::{FileError, FileName, NoteFolder, NoteState};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::spawn_blocking;

use super::edits::{self, Change, CueEdit, CueEdits};
use super::fixer::Fixer;
use super::outbox::Outbox;
use super::recovery::{self, Leftovers, Queued};
use super::segment::Segments;
use super::timeline::Timeline;
use super::uploads::{Event, Uploads};
use super::{Busy, Command, CueEvent, Hold, INAUDIBLE, Item, Transcriber, TranscriptionStatus};

/// Uploads at once. A recording trickles in and shares the line with a meeting; a file
/// arrives as a whole.
const WHILE_RECORDING: usize = 2;
const FOR_AN_IMPORT: usize = 5;

/// File access here is synchronous where it is a small write or two: their order
/// matters more than the microseconds.
pub(super) struct Task<T> {
    note: NoteFolder,
    /// For the timelines given out. Weak, so that this task ends with its handles.
    commands: mpsc::WeakUnboundedSender<Command>,
    received: mpsc::UnboundedReceiver<Command>,
    status: watch::Sender<TranscriptionStatus>,
    retired: watch::Sender<bool>,

    uploads: Uploads<T>,
    outbox: Outbox,
    /// Every cue that went through here.
    cues: HashSet<u32>,
    /// Cues that will say [`INAUDIBLE`] and don't yet.
    given_up: HashSet<u32>,

    /// The note's records, or `None` while its files can't be put in order.
    recovered: Option<RecordingState>,
    adding: Option<Adding>,
    waiting_imports: VecDeque<oneshot::Sender<Timeline>>,
    /// Its cues are on their way.
    import: Option<FileName>,
    interrupted_import: Option<FileName>,

    followers: Vec<mpsc::UnboundedSender<CueEvent>>,
    waiting_for_completion: Vec<oneshot::Sender<()>>,
    fixer: Fixer,
}

/// Who has the [`Timeline`].
#[derive(Clone, Copy)]
enum Adding {
    Recording,
    Import,
}

impl<T: Transcriber> Task<T> {
    pub fn new(
        note: NoteFolder,
        transcriber: Arc<T>,
        commands: mpsc::WeakUnboundedSender<Command>,
        received: mpsc::UnboundedReceiver<Command>,
        status: watch::Sender<TranscriptionStatus>,
    ) -> Self {
        Self {
            uploads: Uploads::new(&note, transcriber, WHILE_RECORDING),
            outbox: Outbox::new(&note),
            note,
            commands,
            received,
            status,
            retired: watch::Sender::default(),
            cues: HashSet::new(),
            given_up: HashSet::new(),
            recovered: None,
            adding: None,
            waiting_imports: VecDeque::new(),
            import: None,
            interrupted_import: None,
            followers: Vec::new(),
            waiting_for_completion: Vec::new(),
            fixer: Fixer::default(),
        }
    }

    pub async fn run(mut self) {
        self.interrupted_import = self.recover().await;
        loop {
            self.start_next_import().await;
            self.uploads.start();
            self.publish();
            tokio::select! {
                command = self.received.recv() => {
                    let Some(command) = command else { return };
                    if let ControlFlow::Break(done) = self.handle(command).await {
                        return self.retire(done).await;
                    }
                }
                event = self.uploads.next_event() => match event {
                    Event::Transcribed { cue, text } => self.finish_cue(cue, text),
                    Event::GivenUp { cue } => {
                        self.given_up.insert(cue);
                        self.finish_cue(cue, INAUDIBLE.into());
                    }
                    Event::Recovered { cue, text } => self.fill_in_later(cue, text),
                    Event::Failed => {}
                    Event::Rested => self.try_again().await,
                },
                pass = self.fixer.next_pass() => self.merge(pass),
            }
        }
    }

    async fn handle(&mut self, command: Command) -> ControlFlow<oneshot::Sender<()>> {
        match command {
            Command::Record(answer) => {
                let timeline = self.claim_for_recording().await;
                // A timeline nobody waits for any more gives itself back.
                _ = answer.send(timeline);
            }
            Command::Import(answer) => self.waiting_imports.push_back(answer),
            Command::Release => {
                self.adding = None;
                self.recover().await;
            }
            Command::Add(items) => self.add(items),
            Command::Imported(file) => {
                self.set_import(file);
                self.save();
            }
            Command::Follow(follower) => self.followers.push(follower),
            Command::Fix { fixer, written } => self.fixer.replace(fixer, written),
            Command::Rename { from, to, done } => _ = done.send(speaker::rename_in_note(&self.note, &from, &to)),
            Command::RetryFailed => {
                let failed = recovery::inaudible(&self.note);
                self.uploads.add_second_chances(failed);
            }
            Command::WhenComplete(done) => self.waiting_for_completion.push(done),
            Command::Retire(done) => return ControlFlow::Break(done),
        }
        ControlFlow::Continue(())
    }

    // Who may add to the note

    async fn claim_for_recording(&mut self) -> Result<Timeline, Busy> {
        match self.adding {
            Some(Adding::Recording) => return Err(Busy::Recording),
            Some(Adding::Import) => return Err(Busy::Import),
            None => {}
        }
        self.recover().await;
        self.claim(Adding::Recording).ok_or(Busy::CannotSave)
    }

    /// An import waits for a recording to end and for the import before it.
    async fn start_next_import(&mut self) {
        while self.adding.is_none() && self.import.is_none() {
            // Those that were cancelled meanwhile.
            self.waiting_imports.retain(|import| !import.is_closed());
            if self.waiting_imports.is_empty() {
                return;
            }
            self.recover().await;
            let Some(timeline) = self.claim(Adding::Import) else { return };
            if let Some(import) = self.waiting_imports.pop_front() {
                _ = import.send(timeline);
            }
        }
    }

    fn claim(&mut self, adding: Adding) -> Option<Timeline> {
        let timeline = Timeline {
            note: self.note.clone(),
            state: self.recovered.clone()?,
            commands: self.commands.upgrade()?,
            retired: self.retired.subscribe(),
        };
        self.adding = Some(adding);
        self.interrupted_import = None;
        Some(timeline)
    }

    /// Puts the note's files in order and takes over what waits there. Returns the
    /// import this had to undo.
    async fn recover(&mut self) -> Option<FileName> {
        let queued = Queued { cues: self.cues.clone(), marks: self.outbox.marks() };
        let note = self.note.clone();
        let recovered = spawn_blocking(move || recovery::recover(&note, &queued)).await;
        let error = match recovered {
            Ok(Ok(Leftovers { items, failed, import, undone_import, state })) => {
                self.recovered = Some(state);
                if let Some(file) = import {
                    self.set_import(file);
                }
                self.add(items);
                self.uploads.add_second_chances(failed);
                return undone_import;
            }
            Ok(Err(error)) => error.to_string(),
            Err(panic) => panic.to_string(),
        };
        tracing::error!("putting a note's files in order failed: {error}");
        self.recovered = None;
        self.uploads.rest(Hold::CannotSave);
        None
    }

    fn set_import(&mut self, file: FileName) {
        self.import = Some(file);
        self.uploads.set_at_once(FOR_AN_IMPORT);
    }

    // From the queue to the file

    fn add(&mut self, items: Vec<Item>) {
        for item in items {
            match item {
                Item::Entry(entry) => self.outbox.append(entry),
                Item::Segment(segment) => {
                    self.cues.insert(segment.cue);
                    self.uploads.add(segment.cue);
                    self.outbox.reserve(segment);
                }
            }
        }
        self.save();
    }

    fn finish_cue(&mut self, cue: u32, text: String) {
        self.outbox.fill_in(cue, &text);
        self.tell(&CueEvent::Transcribed { cue, text });
        self.save();
    }

    /// A cue that was given up on has a text after all.
    fn fill_in_later(&self, cue: u32, text: String) {
        // Nothing happens if someone has filled it in by hand.
        let change = Change { from: INAUDIBLE.into(), to: text };
        let edits = CueEdits::from([(cue, CueEdit { text: Some(change), speaker: None })]);
        match self.outbox.edit(&edits) {
            Ok(()) => Segments::failed(&self.note).remove(cue),
            // Its audio stays for another chance.
            Err(error) => tracing::error!("writing recovered cue {cue} failed: {error}"),
        }
    }

    /// Writes what is ready. A cue's audio goes only once its text is in the file.
    fn save(&mut self) {
        let mut written = Vec::new();
        let result = self.outbox.flush(|cue| written.push(cue));
        for cue in written {
            self.clear_up_after(cue);
            self.tell(&CueEvent::Written { cue });
            self.fixer.cue_written(cue);
        }
        if let Err(error) = result {
            tracing::error!("writing the transcript failed: {error}");
            return self.uploads.rest(Hold::CannotSave);
        }
        if self.outbox.is_empty()
            && let Some(file) = &self.import
        {
            if let Err(error) = finish_import(&self.note, file) {
                tracing::error!("saving that an import is done failed: {error}");
                return self.uploads.rest(Hold::CannotSave);
            }
            self.import = None;
            self.uploads.set_at_once(WHILE_RECORDING);
        }
        if self.uploads.hold() == Some(Hold::CannotSave) && self.recovered.is_some() {
            self.uploads.go_on();
        }
    }

    fn clear_up_after(&mut self, cue: u32) {
        let pending = Segments::pending(&self.note);
        if !self.given_up.remove(&cue) {
            pending.remove(cue);
        } else if let Err(error) = pending.hand_over(cue, &Segments::failed(&self.note), &self.note) {
            tracing::error!("keeping the audio of cue {cue} failed: {error}");
        }
    }

    /// Whatever the files refused. An upload follows by itself.
    async fn try_again(&mut self) {
        if self.recovered.is_none() && self.adding.is_none() {
            self.recover().await;
        }
        if self.uploads.hold() == Some(Hold::CannotSave) {
            self.save();
        }
    }

    fn merge(&self, pass: Option<FixerPass>) {
        if let Some(pass) = pass
            && let Err(error) = self.outbox.edit(&edits::between(&pass.before, &pass.after))
        {
            tracing::error!("a pass of the fixer is lost: {error}");
        }
    }

    // Telling others

    fn tell(&mut self, event: &CueEvent) {
        self.followers.retain(|follower| follower.send(event.clone()).is_ok());
    }

    fn publish(&mut self) {
        let status = TranscriptionStatus {
            hold: self.uploads.hold(),
            waiting: self.uploads.waiting(),
            uploading: self.uploads.uploading(),
            complete: self.recovered.is_some() && self.outbox.is_empty() && self.import.is_none(),
            importing: self.import.clone(),
            interrupted_import: self.interrupted_import.clone(),
        };
        let complete = status.complete;
        self.status.send_if_modified(|current| {
            let modified = *current != status;
            *current = status;
            modified
        });
        if complete {
            for waiting in self.waiting_for_completion.drain(..) {
                _ = waiting.send(());
            }
            if self.adding.is_none() {
                self.followers.clear();
                self.fixer.finish();
            }
        }
    }

    /// Stops everything that touches the note's folder.
    async fn retire(mut self, done: oneshot::Sender<()>) {
        self.retired.send_replace(true);
        self.waiting_imports.clear();
        self.followers.clear();
        self.waiting_for_completion.clear();
        self.uploads.stop().await;
        while self.adding.is_some() {
            // Whatever is still added is on disk, for whoever opens the note next.
            if let Some(Command::Release) | None = self.received.recv().await {
                self.adding = None;
            }
        }
        self.fixer.cancel().await;
        _ = done.send(());
    }
}

/// All cues of an import are in the transcript.
fn finish_import(note: &NoteFolder, file: &FileName) -> Result<(), FileError> {
    NoteState::update(note, |state| {
        state.imports.insert(file.clone(), MediaImport { status: ImportStatus::Done });
        state.active_import = None;
    })
}

#[cfg(test)]
mod tests;
