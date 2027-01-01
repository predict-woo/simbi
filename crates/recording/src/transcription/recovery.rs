//! Finishing what an earlier run of the app, or a job that failed, left behind.

use std::collections::{HashMap, HashSet};
use std::time::Duration;
use std::{fs, io};

use simbi_audio::webm::{self, AudioFile};
use simbi_audio::{duration_of, first_sample_at};
use simbi_core::note::{ActiveImport, ActiveSession, ImportPhase, ImportStatus, MediaImport, RecordingState};
use simbi_core::transcript::{Entry, SessionMark};
use simbi_core::{FileError, FileName, NoteFolder, NoteState, Transcript, WallClock};

use super::segment::{Segment, Segments};
use super::{INAUDIBLE, Item, edits};
use crate::grid::SAMPLES_PER_MS;

/// What recovery found.
pub(super) struct Leftovers {
    /// For the end of the transcript, in order.
    pub items: Vec<Item>,
    /// See [`inaudible`].
    pub failed: Vec<u32>,
    /// The import whose cues are among `items`.
    pub import: Option<FileName>,
    /// An import that didn't get far enough and was undone.
    pub undone_import: Option<FileName>,
    pub state: RecordingState,
}

/// What will be in the transcript but isn't yet.
#[derive(Default)]
pub(super) struct Queued {
    pub cues: HashSet<u32>,
    pub marks: HashSet<Mark>,
}

/// The start or the end of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Mark {
    Start(u32),
    End(u32),
}

impl Mark {
    pub fn of(entry: &Entry) -> Option<Self> {
        match entry {
            Entry::SessionStart(mark) => Some(Self::Start(mark.session)),
            Entry::SessionEnd(mark) => Some(Self::End(mark.session)),
            Entry::Cue(_) | Entry::Gap { .. } => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum RecoveryError {
    #[error("{0}")]
    File(#[from] FileError),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Audio(#[from] webm::Error),
}

/// Brings a note's files in order. Must only run while nobody records or imports, and
/// may run any number of times: with nothing to do it changes nothing.
pub(super) fn recover(note: &NoteFolder, queued: &Queued) -> Result<Leftovers, RecoveryError> {
    let stored = NoteState::current(note);
    let mut state = stored.recording.clone();
    let mut import = stored.active_import;
    let undone = import.take_if(|import| matches!(import.phase, ImportPhase::Preparing { .. }));
    if let Some(import) = &undone {
        undo(note, import, state.next_cue_index)?;
    }

    let transcript = read_transcript(note);
    let texts = edits::texts(&transcript);
    let segments = unfinished_segments(note, &texts, queued)?;
    let mut marks = marks(&transcript);
    marks.extend(&queued.marks);

    let crashed = state.active_session.take();
    let before = (state.session_count, state.last_session_end);
    if let Some(session) = &crashed {
        close(note, &mut state, session, &transcript, &segments);
    } else if import.is_none() && state.session_count == 0 && state.total_samples == 0 {
        rebuild(note, &mut state, &transcript, &marks);
    }
    // The app can die between using a number and writing that down. The next cue would
    // then replace the audio of one that still waits.
    let (pending, failed) = (Segments::pending(note), Segments::failed(note));
    let used = texts.keys().chain(&queued.cues).copied().chain(pending.last_cue()).chain(failed.last_cue());
    state.next_cue_index = used.map(|cue| cue + 1).fold(state.next_cue_index, u32::max);
    if state != stored.recording {
        state.save(note)?;
    }

    let missing = match &crashed {
        Some(session) => missing_around_crash(&state, session, before, &segments, &marks),
        None => missing_after_quit(&state, import.as_ref(), &segments, &marks),
    };
    Ok(Leftovers {
        items: in_order(segments, missing),
        failed: inaudible_among(&failed, &texts),
        import: import.map(|import| import.file_name),
        undone_import: undone.map(|import| import.file_name),
        state,
    })
}

/// Cues that say [`INAUDIBLE`] and whose audio is still there. Others have been filled
/// in by hand.
pub(super) fn inaudible(note: &NoteFolder) -> Vec<u32> {
    let transcript = read_transcript(note);
    inaudible_among(&Segments::failed(note), &edits::texts(&transcript))
}

fn inaudible_among(failed: &Segments, texts: &HashMap<u32, &str>) -> Vec<u32> {
    let cues = failed.all().into_iter().map(|segment| segment.cue);
    cues.filter(|cue| texts.get(cue) == Some(&INAUDIBLE)).collect()
}

/// Removes everything an unfinished import wrote.
fn undo(note: &NoteFolder, import: &ActiveImport, first_cue: u32) -> Result<(), RecoveryError> {
    let audio = note.audio_file();
    match import.phase {
        // Whatever the file holds is someone else's.
        ImportPhase::Preparing { audio_touched: false } | ImportPhase::Transcribing => {}
        ImportPhase::Preparing { audio_touched: true } if import.base_samples == 0 => match fs::remove_file(audio) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        },
        ImportPhase::Preparing { audio_touched: true } => match AudioFile::open(&audio) {
            // The file counts in milliseconds.
            Ok(mut audio) => audio.cut_from(import.base_samples - import.base_samples % SAMPLES_PER_MS)?,
            Err(webm::Error::Damaged) => {}
            Err(webm::Error::Read(error)) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        },
    }
    // The numbers of its cues are used up only once the import is complete.
    let pending = Segments::pending(note);
    for segment in pending.all().iter().filter(|segment| segment.cue >= first_cue) {
        pending.remove(segment.cue);
    }
    NoteState::update(note, |state| {
        state.imports.insert(import.file_name.clone(), MediaImport { status: ImportStatus::Failed });
        state.active_import = None;
    })?;
    tracing::warn!("undid an import that was interrupted");
    Ok(())
}

/// An unreadable transcript counts as an empty one: it must not stand in the way of a
/// recording, and new cues wait until they can be written.
fn read_transcript(note: &NoteFolder) -> String {
    fs::read_to_string(note.transcript_file()).unwrap_or_else(|error| {
        if error.kind() != io::ErrorKind::NotFound {
            tracing::warn!("the transcript can't be read: {error}");
        }
        String::new()
    })
}

/// Segments that still need their text. The app can also die after it wrote a cue and
/// before it cleared the cue's files; that is done here.
fn unfinished_segments(
    note: &NoteFolder,
    texts: &HashMap<u32, &str>,
    queued: &Queued,
) -> Result<Vec<Segment>, RecoveryError> {
    let pending = Segments::pending(note);
    let mut unfinished = Vec::new();
    for segment in pending.all().into_iter().filter(|segment| !queued.cues.contains(&segment.cue)) {
        match texts.get(&segment.cue) {
            None => unfinished.push(segment),
            Some(&INAUDIBLE) => pending.hand_over(segment.cue, &Segments::failed(note), note)?,
            Some(_) => pending.remove(segment.cue),
        }
    }
    Ok(unfinished)
}

/// Every session mark, even if other parts of the transcript aren't valid.
fn marks(transcript: &str) -> HashSet<Mark> {
    let mark = |block: &str| {
        let mut words = block.trim_start_matches('\n').strip_prefix("NOTE session ")?.split(' ');
        let session = words.next()?.parse().ok()?;
        match words.next()?.split_once('=')?.0 {
            "start" => Some(Mark::Start(session)),
            "end" => Some(Mark::End(session)),
            _ => None,
        }
    };
    transcript.split("\n\n").filter_map(mark).collect()
}

/// Ends a session that nobody stopped, where its audio ends.
fn close(
    note: &NoteFolder,
    state: &mut RecordingState,
    session: &ActiveSession,
    transcript: &str,
    segments: &[Segment],
) {
    let recorded = AudioFile::open(&note.audio_file()).map(|audio| audio.end()).unwrap_or_else(|error| {
        tracing::warn!("an interrupted recording is as long as its cues, not its audio: {error}");
        0
    });
    // Later sessions must not overlap what is in the transcript.
    let waiting = segments.iter().map(|segment| segment.end).max().unwrap_or_default();
    let written = first_sample_at(end_of(transcript).max(waiting));
    state.total_samples = recorded.max(written).max(session.base_samples);
    state.session_count = session.number;
    // When it really ended is unknown.
    let length = duration_of(state.total_samples - session.base_samples);
    state.last_session_end = Some((session.started.timestamp() + length).into());
    tracing::warn!("closed session {}, which was interrupted", session.number);
}

/// The note's records are gone. The next session goes on behind its audio, or behind its transcript if the audio is
/// gone too.
fn rebuild(note: &NoteFolder, state: &mut RecordingState, transcript: &str, marks: &HashSet<Mark>) {
    state.total_samples = match AudioFile::open(&note.audio_file()) {
        Ok(audio) => audio.end(),
        Err(webm::Error::Read(error)) if error.kind() == io::ErrorKind::NotFound => first_sample_at(end_of(transcript)),
        Err(error) => {
            // Recording into it says what is wrong.
            tracing::warn!("a note's audio can't be read: {error}");
            return;
        }
    };
    if state.total_samples > 0 {
        let sessions = marks.iter().map(|(Mark::Start(session) | Mark::End(session))| *session);
        state.session_count = sessions.max().unwrap_or(1);
    }
}

/// Where the last thing in a transcript ends. One that isn't valid counts as empty.
fn end_of(transcript: &str) -> Duration {
    let transcript = transcript.parse::<Transcript>().unwrap_or_default();
    let ends = transcript.entries.iter().map(|entry| match entry {
        Entry::Cue(cue) => cue.end,
        Entry::Gap { end, .. } => *end,
        Entry::SessionStart(mark) | Entry::SessionEnd(mark) => mark.offset,
    });
    ends.max().unwrap_or_default()
}

type SessionEnd = (u32, Option<WallClock>);

/// Marks that belong around the segments and are neither written nor queued: they were
/// only in the memory of the app, behind cues that waited.
fn missing_around_crash(
    state: &RecordingState,
    session: &ActiveSession,
    (last, last_end): SessionEnd,
    segments: &[Segment],
    marks: &HashSet<Mark>,
) -> Vec<Entry> {
    let base = duration_of(session.base_samples);
    let mark = |session, at, offset| SessionMark { session, at, offset };
    let mut missing = Vec::new();
    if !marks.contains(&Mark::Start(session.number)) {
        let has_cues = segments.iter().any(|segment| segment.start < base);
        if last > 0 && !marks.contains(&Mark::End(last)) && (has_cues || marks.contains(&Mark::Start(last))) {
            missing.push(Entry::SessionEnd(mark(last, last_end.unwrap_or(session.started), base)));
        }
        missing.push(Entry::SessionStart(mark(session.number, session.started, base)));
    }
    if !marks.contains(&Mark::End(session.number)) {
        missing.push(last_end_mark(state));
    }
    missing
}

fn missing_after_quit(
    state: &RecordingState,
    import: Option<&ActiveImport>,
    segments: &[Segment],
    marks: &HashSet<Mark>,
) -> Vec<Entry> {
    let last = state.session_count;
    if last == 0 || marks.contains(&Mark::End(last)) {
        return Vec::new();
    }
    let mut missing = Vec::new();
    if let Some(import) = import.filter(|import| !marks.contains(&Mark::Start(import.session))) {
        missing.push(Entry::SessionStart(SessionMark {
            session: import.session,
            at: state.last_session_end.unwrap_or_else(WallClock::now),
            offset: duration_of(import.base_samples),
        }));
    }
    if !missing.is_empty() || !segments.is_empty() || marks.contains(&Mark::Start(last)) {
        missing.push(last_end_mark(state));
    }
    missing
}

fn last_end_mark(state: &RecordingState) -> Entry {
    Entry::SessionEnd(SessionMark {
        session: state.session_count,
        at: state.last_session_end.unwrap_or_else(WallClock::now),
        offset: duration_of(state.total_samples),
    })
}

/// Puts each mark between the segments of the two sessions it separates.
fn in_order(segments: Vec<Segment>, marks: Vec<Entry>) -> Vec<Item> {
    let mut segments = segments.into_iter().peekable();
    let mut items = Vec::new();
    for mark in marks {
        let offset = match &mark {
            Entry::SessionStart(mark) | Entry::SessionEnd(mark) => mark.offset,
            Entry::Cue(_) | Entry::Gap { .. } => Duration::ZERO,
        };
        while let Some(segment) = segments.next_if(|segment| segment.start < offset) {
            items.push(Item::Segment(segment));
        }
        items.push(Item::Entry(mark));
    }
    items.extend(segments.map(Item::Segment));
    items
}

#[cfg(test)]
mod tests;
