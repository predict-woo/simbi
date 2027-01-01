use simbi_core::transcript::header;

use super::*;
use crate::testing::{add_audio, files_in, leave_pending, moment, segment, temporary_note};

/// Recovers with an empty queue, and returns what goes to the transcript as short lines.
fn recovered(note: &NoteFolder) -> (Leftovers, Vec<String>) {
    let leftovers = recover(note, &Queued::default()).unwrap();
    let line = |item: &Item| match item {
        Item::Segment(segment) => format!("cue {}", segment.cue),
        Item::Entry(entry) => match Mark::of(entry).unwrap() {
            Mark::Start(session) => format!("start {session}"),
            Mark::End(session) => format!("end {session}"),
        },
    };
    let lines = leftovers.items.iter().map(line).collect();
    (leftovers, lines)
}

fn write_transcript(note: &NoteFolder, entries: &[Entry]) {
    let text = entries.iter().fold(header("Standup"), |text, entry| text + &entry.to_string());
    fs::write(note.transcript_file(), text).unwrap();
}

fn cue(cue: u32, text: &str) -> Entry {
    Entry::Cue(segment(cue).into_cue(text.into()))
}

fn start(session: u32, seconds: u64) -> Entry {
    Entry::SessionStart(SessionMark { session, at: moment(seconds), offset: Duration::from_secs(seconds) })
}

fn end(session: u32, seconds: u64) -> Entry {
    Entry::SessionEnd(SessionMark { session, at: moment(seconds), offset: Duration::from_secs(seconds) })
}

/// A note after `sessions` sessions of 20 seconds with two cues each.
fn finished(sessions: u32) -> RecordingState {
    RecordingState {
        next_cue_index: 2 * sessions + 1,
        session_count: sessions,
        total_samples: 320_000 * u64::from(sessions),
        last_session_end: Some(moment(20 * u64::from(sessions))),
        active_session: None,
    }
}

fn interrupted(session: u32) -> RecordingState {
    let before = finished(session - 1);
    let active = ActiveSession { number: session, base_samples: before.total_samples, started: moment(1_000) };
    let last_session_end = before.last_session_end.filter(|_| session > 1);
    RecordingState { active_session: Some(active), last_session_end, ..before }
}

#[test]
fn a_tidy_note_is_left_alone() {
    let (_folder, note) = temporary_note();
    let (leftovers, lines) = recovered(&note);
    assert!(lines.is_empty());
    assert_eq!(leftovers.state, RecordingState::default());
    assert_eq!(files_in(note.path()), ["note.md"], "opening a note creates nothing");

    finished(1).save(&note).unwrap();
    write_transcript(&note, &[start(1, 0), cue(1, "a"), cue(2, "b"), end(1, 20)]);
    let before = fs::read(note.state_file()).unwrap();
    let (leftovers, lines) = recovered(&note);
    assert!(lines.is_empty());
    assert_eq!(leftovers.state, finished(1));
    assert_eq!(fs::read(note.state_file()).unwrap(), before);
}

#[test]
fn waiting_cues_come_back_with_the_end_of_their_session() {
    let (_folder, note) = temporary_note();
    finished(1).save(&note).unwrap();
    write_transcript(&note, &[start(1, 0), cue(1, "a")]);
    leave_pending(&note, &segment(2));
    let (leftovers, lines) = recovered(&note);
    assert_eq!(lines, ["cue 2", "end 1"]);
    let Some(Item::Entry(Entry::SessionEnd(end))) = leftovers.items.last() else { panic!("no end") };
    assert_eq!((end.at, end.offset), (moment(20), Duration::from_secs(20)));
}

#[test]
fn a_lost_end_of_a_session_is_put_back_and_never_doubled() {
    let (_folder, note) = temporary_note();
    finished(1).save(&note).unwrap();
    write_transcript(&note, &[start(1, 0), cue(1, "a"), cue(2, "b")]);
    assert_eq!(recovered(&note).1, ["end 1"]);

    let queued = Queued { cues: HashSet::from([1, 2]), marks: HashSet::from([Mark::End(1)]) };
    assert!(recover(&note, &queued).unwrap().items.is_empty(), "it is on its way already");
}

#[test]
fn a_transcript_the_user_deleted_stays_deleted() {
    let (_folder, note) = temporary_note();
    finished(2).save(&note).unwrap();
    assert!(recovered(&note).1.is_empty());
}

#[test]
fn cues_that_are_written_or_queued_already_are_not_repeated() {
    let (_folder, note) = temporary_note();
    finished(2).save(&note).unwrap();
    write_transcript(&note, &[start(1, 0), cue(1, "a"), cue(2, INAUDIBLE), end(1, 20), start(2, 20)]);
    for number in 1..=4 {
        leave_pending(&note, &segment(number));
    }
    let queued = Queued { cues: HashSet::from([3]), marks: HashSet::from([Mark::End(2)]) };
    let leftovers = recover(&note, &queued).unwrap();
    assert!(matches!(&leftovers.items[..], [Item::Segment(segment)] if segment.cue == 4));
    assert_eq!(files_in(&note.pending_dir()), ["3.json", "3.webm", "4.json", "4.webm"]);
    assert_eq!(files_in(&note.failed_dir()), ["2.json", "2.webm"], "given up on, but its audio wasn't moved yet");
    assert_eq!(leftovers.failed, [2]);
}

#[test]
fn a_failed_cue_that_was_filled_in_by_hand_gets_no_second_chance() {
    let (_folder, note) = temporary_note();
    finished(1).save(&note).unwrap();
    for number in 1..=2 {
        leave_pending(&note, &segment(number));
        Segments::pending(&note).hand_over(number, &Segments::failed(&note), &note).unwrap();
    }
    write_transcript(&note, &[start(1, 0), cue(1, "by hand"), cue(2, INAUDIBLE), end(1, 20)]);
    assert_eq!(recovered(&note).0.failed, [2]);
}

#[test]
fn an_interrupted_session_ends_where_its_audio_ends() {
    let (_folder, note) = temporary_note();
    add_audio(&note, 0, 320_000);
    interrupted(2).save(&note).unwrap();
    add_audio(&note, 320_000, 480_000);
    write_transcript(&note, &[start(1, 0), cue(1, "a"), cue(2, "b"), end(1, 20), start(2, 20), cue(3, "c")]);
    leave_pending(&note, &segment(4));

    let (leftovers, lines) = recovered(&note);
    assert_eq!(lines, ["cue 4", "end 2"]);
    let expected = RecordingState {
        next_cue_index: 5,
        session_count: 2,
        total_samples: 800_000,
        last_session_end: Some(moment(1_030)),
        active_session: None,
    };
    assert_eq!(leftovers.state, expected);
    assert_eq!(NoteState::load(&note).unwrap().recording, expected);
}

#[test]
fn an_interrupted_session_covers_its_cues_even_without_audio() {
    let (_folder, note) = temporary_note();
    interrupted(1).save(&note).unwrap();
    write_transcript(&note, &[start(1, 0), cue(1, "a")]);
    leave_pending(&note, &segment(2));
    let (leftovers, lines) = recovered(&note);
    assert_eq!(lines, ["cue 2", "end 1"]);
    assert_eq!(leftovers.state.total_samples, 320_000);
}

#[test]
fn marks_that_waited_behind_cues_are_put_back_between_the_right_ones() {
    let (_folder, note) = temporary_note();
    // Offline during session 1 and all of session 2, which was interrupted.
    interrupted(2).save(&note).unwrap();
    write_transcript(&note, &[start(1, 0)]);
    for number in 1..=4 {
        leave_pending(&note, &segment(number));
    }
    let (_, lines) = recovered(&note);
    assert_eq!(lines, ["cue 1", "cue 2", "end 1", "start 2", "cue 3", "cue 4", "end 2"]);
}

#[test]
fn a_number_that_is_in_use_is_not_given_out_again() {
    let (_folder, note) = temporary_note();
    // The app died after it saved cue 2 and before it wrote down the next number.
    RecordingState { next_cue_index: 2, ..interrupted(1) }.save(&note).unwrap();
    write_transcript(&note, &[start(1, 0), cue(1, "a")]);
    leave_pending(&note, &segment(2));
    assert_eq!(recovered(&note).0.state.next_cue_index, 3);

    let failed = Segments::failed(&note);
    note.create_dir(failed.folder()).unwrap();
    failed.describe(&segment(7)).unwrap();
    assert_eq!(recovered(&note).0.state.next_cue_index, 8);
    let queued = Queued { cues: HashSet::from([9]), marks: HashSet::new() };
    assert_eq!(recover(&note, &queued).unwrap().state.next_cue_index, 10);
}

#[test]
fn lost_records_do_not_cost_the_audio() {
    let (_folder, note) = temporary_note();
    add_audio(&note, 0, 320_000);
    write_transcript(&note, &[start(1, 0), cue(1, "a"), cue(2, "b"), end(1, 20)]);
    fs::create_dir(note.state_dir()).unwrap();
    fs::write(note.state_file(), "{ not json").unwrap();
    let state = recovered(&note).0.state;
    assert_eq!((state.next_cue_index, state.session_count, state.total_samples), (3, 1, 320_000));
}

#[test]
fn a_transcript_that_is_all_there_is_gets_continued() {
    let (_folder, note) = temporary_note();
    write_transcript(&note, &[start(1, 0), cue(1, "a"), end(1, 20), start(2, 20), cue(2, "b"), end(2, 40)]);
    let (leftovers, lines) = recovered(&note);
    let state = leftovers.state;
    assert_eq!((state.next_cue_index, state.session_count, state.total_samples), (3, 2, 640_000));
    assert!(lines.is_empty());
}

#[test]
fn a_broken_transcript_still_shows_which_cues_are_written() {
    let (_folder, note) = temporary_note();
    finished(1).save(&note).unwrap();
    write_transcript(&note, &[start(1, 0), cue(1, "a")]);
    let broken = fs::read_to_string(note.transcript_file()).unwrap() + "\nhalf an edit\n";
    fs::write(note.transcript_file(), broken).unwrap();
    leave_pending(&note, &segment(1));
    leave_pending(&note, &segment(2));
    assert_eq!(recovered(&note).1, ["cue 2", "end 1"]);
}

#[test]
fn a_transcript_that_cannot_be_read_does_not_stand_in_the_way() {
    let (_folder, note) = temporary_note();
    fs::create_dir(note.transcript_file()).unwrap();
    assert_eq!(recovered(&note).0.state, RecordingState::default());
}

fn importing(note: &NoteFolder, phase: ImportPhase, state: &RecordingState) {
    NoteState::update(note, |stored| {
        stored.recording = state.clone();
        let file_name = FileName::new("talk.mp3");
        stored.imports.insert(file_name.clone(), MediaImport { status: ImportStatus::Analyzing });
        // The file's session comes last in either phase.
        let session = state.session_count + u32::from(phase != ImportPhase::Transcribing);
        let base_samples = 320_000 * u64::from(session - 1);
        stored.active_import = Some(ActiveImport { file_name, session, base_samples, phase });
    })
    .unwrap();
}

#[test]
fn an_import_that_was_interrupted_early_is_undone() {
    let (_folder, note) = temporary_note();
    add_audio(&note, 0, 320_000);
    let before = fs::read(note.audio_file()).unwrap();
    importing(&note, ImportPhase::Preparing { audio_touched: true }, &finished(1));
    add_audio(&note, 320_000, 480_000);
    leave_pending(&note, &segment(3));
    leave_pending(&note, &segment(4));

    let (leftovers, lines) = recovered(&note);
    assert!(lines.is_empty());
    assert_eq!(leftovers.undone_import, Some("talk.mp3".into()));
    assert_eq!(leftovers.import, None);
    assert_eq!(fs::read(note.audio_file()).unwrap(), before);
    assert!(files_in(&note.pending_dir()).is_empty());
    let state = NoteState::load(&note).unwrap();
    assert_eq!(state.recording, finished(1));
    assert_eq!((state.active_import, state.imports[&"talk.mp3".into()].status), (None, ImportStatus::Failed));
}

#[test]
fn undoing_an_import_finds_its_audio_between_two_milliseconds() {
    let (_folder, note) = temporary_note();
    let base = 320_325;
    add_audio(&note, 0, 320_325);
    let before = fs::read(note.audio_file()).unwrap();
    importing(&note, ImportPhase::Preparing { audio_touched: true }, &finished(1));
    NoteState::update(&note, |state| state.active_import.as_mut().unwrap().base_samples = base).unwrap();
    add_audio(&note, base, 480_000);
    recovered(&note);
    assert_eq!(fs::read(note.audio_file()).unwrap(), before);
}

#[test]
fn undoing_the_first_import_leaves_no_audio_file() {
    let (_folder, note) = temporary_note();
    importing(&note, ImportPhase::Preparing { audio_touched: true }, &finished(0));
    add_audio(&note, 0, 48_000);
    recovered(&note);
    assert!(!note.audio_file().exists());
}

#[test]
fn undoing_an_import_leaves_audio_alone_that_it_never_touched() {
    let (_folder, note) = temporary_note();
    // Longer than the records say, as after a session that was interrupted.
    add_audio(&note, 0, 640_000);
    let before = fs::read(note.audio_file()).unwrap();
    importing(&note, ImportPhase::Preparing { audio_touched: false }, &finished(1));
    recovered(&note);
    assert_eq!(fs::read(note.audio_file()).unwrap(), before);
}

#[test]
fn an_import_that_was_transcribing_goes_on() {
    let (_folder, note) = temporary_note();
    importing(&note, ImportPhase::Transcribing, &finished(2));
    write_transcript(&note, &[start(1, 0), cue(1, "a"), cue(2, "b"), end(1, 20)]);
    leave_pending(&note, &segment(3));
    leave_pending(&note, &segment(4));
    let (leftovers, lines) = recovered(&note);
    assert_eq!(lines, ["start 2", "cue 3", "cue 4", "end 2"]);
    assert_eq!(leftovers.import, Some("talk.mp3".into()));
    assert_eq!(leftovers.undone_import, None);
}
