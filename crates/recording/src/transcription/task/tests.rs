use std::fs;
use std::time::Duration;

use simbi_codex::TranscriptionError;
use tokio::time::{Instant, sleep};

use super::super::Transcription;
use super::*;
use crate::testing::{FakeTranscriber, files_in, leave_pending, segment, temporary_note, transcript};

fn offline() -> TranscriptionError {
    TranscriptionError::Unreachable("no route".into())
}

fn turned_down() -> TranscriptionError {
    TranscriptionError::TurnedDown("400".into())
}

fn server_failed() -> TranscriptionError {
    TranscriptionError::ServerFailed("500".into())
}

/// A note with waiting cues from an earlier run, and what is transcribed from it.
struct Fixture {
    _folder: tempfile::TempDir,
    note: NoteFolder,
    transcriber: Arc<FakeTranscriber>,
    transcription: Transcription,
}

impl Fixture {
    fn new(cues: u32, transcriber: FakeTranscriber) -> Self {
        let (folder, note) = temporary_note();
        for cue in 1..=cues {
            leave_pending(&note, &segment(cue));
        }
        let transcriber = Arc::new(transcriber);
        let transcription = Transcription::open(note.clone(), transcriber.clone());
        Self { _folder: folder, note, transcriber, transcription }
    }

    /// As if the app had quit and was started again.
    async fn relaunch(&mut self, transcriber: FakeTranscriber) {
        self.transcriber = Arc::new(transcriber);
        self.transcription.retire().await;
        self.transcription = Transcription::open(self.note.clone(), self.transcriber.clone());
    }

    async fn on_hold(&self, hold: Hold) -> TranscriptionStatus {
        self.transcription.status().wait_for(|status| status.hold == Some(hold)).await.unwrap().clone()
    }

    /// Everything is transcribed, and second chances are over too.
    async fn settle(&self) {
        self.transcription.complete().await.unwrap();
        sleep(Duration::from_secs(20)).await;
    }

    fn transcript(&self) -> Vec<String> {
        transcript(&self.note)
    }
}

/// Adds a cue the way a recording does.
fn add(timeline: &Timeline, cue: u32) {
    let segment = segment(cue);
    leave_pending(&timeline.note, &segment);
    timeline.add([Item::Segment(segment)]);
}

#[tokio::test(start_paused = true)]
async fn waiting_cues_are_transcribed_two_at_a_time_and_cleared_away() {
    let note = Fixture::new(5, FakeTranscriber::working());
    assert!(!note.transcription.status().borrow().complete, "nothing is known yet");
    note.transcription.complete().await.unwrap();
    assert_eq!(
        note.transcript(),
        [
            "1 Speaker 1: text 1",
            "2 Speaker 1: text 2",
            "3 Speaker 1: text 3",
            "4 Speaker 1: text 4",
            "5 Speaker 1: text 5"
        ]
    );
    assert_eq!(note.transcriber.most_at_once(), 2);
    assert!(files_in(&note.note.pending_dir()).is_empty());
    let done = TranscriptionStatus { complete: true, ..TranscriptionStatus::default() };
    assert_eq!(*note.transcription.status().borrow(), done);
}

#[tokio::test(start_paused = true)]
async fn being_signed_out_offline_or_rate_limited_only_delays_a_cue() {
    let reasons = [
        (TranscriptionError::SignedOut, Hold::SignedOut),
        (TranscriptionError::SignInRejected { status: 401 }, Hold::SignedOut),
        (offline(), Hold::Offline),
        (TranscriptionError::RateLimited("429".into()), Hold::ServerBusy),
    ];
    for (error, hold) in reasons {
        // Far more often than any limit.
        let transcriber =
            FakeTranscriber::new(move |cue, before| if before < 30 { Err(error.clone()) } else { Ok(cue.to_string()) });
        let note = Fixture::new(3, transcriber);
        let status = note.on_hold(hold).await;
        assert!(!status.complete);
        assert_eq!(status.waiting + status.uploading, 3);
        note.transcription.complete().await.unwrap();
        assert_eq!(note.transcript(), ["1 Speaker 1: 1", "2 Speaker 1: 2", "3 Speaker 1: 3"]);
        assert_eq!(note.transcription.status().borrow().hold, None);
        assert!(files_in(&note.note.failed_dir()).is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn on_hold_a_single_cue_tries_again_every_30_seconds() {
    let note = Fixture::new(5, FakeTranscriber::new(|_, _| Err(offline())));
    note.on_hold(Hold::Offline).await;
    sleep(Duration::from_secs(5)).await;
    let attempts = || (1..=5).map(|cue| note.transcriber.attempts(cue)).collect::<Vec<_>>();
    assert_eq!(attempts(), [1, 1, 0, 0, 0]);
    sleep(Duration::from_secs(300)).await;
    let tries = attempts().iter().sum::<u32>() - 2;
    assert!((9..=10).contains(&tries), "{tries} tries in 5 minutes");
    assert_eq!(attempts()[2..], [0, 0, 0], "the first cue tries for all");
}

#[tokio::test(start_paused = true)]
async fn a_cue_that_is_turned_down_is_given_up_on_after_three_attempts() {
    let started = Instant::now();
    let note =
        Fixture::new(2, FakeTranscriber::new(|cue, _| if cue == 1 { Err(turned_down()) } else { Ok("fine".into()) }));
    note.transcription.complete().await.unwrap();
    assert_eq!(started.elapsed(), Duration::from_secs(3 + 1 + 4), "three attempts with two pauses");
    assert_eq!(note.transcriber.attempts(1), 3);
    assert_eq!(note.transcript(), ["1 Speaker 1: [inaudible]", "2 Speaker 1: fine"]);
    assert_eq!(files_in(&note.note.failed_dir()), ["1.json", "1.webm"]);
    assert!(files_in(&note.note.pending_dir()).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_cue_the_server_chokes_on_does_not_block_the_others_for_good() {
    let note =
        Fixture::new(3, FakeTranscriber::new(|cue, _| if cue == 1 { Err(server_failed()) } else { Ok("fine".into()) }));
    note.on_hold(Hold::ServerBusy).await;
    note.transcription.complete().await.unwrap();
    assert_eq!(note.transcriber.attempts(1), 3 * 11, "10 rests, with three attempts around each");
    assert_eq!(note.transcript(), ["1 Speaker 1: [inaudible]", "2 Speaker 1: fine", "3 Speaker 1: fine"]);
}

#[tokio::test(start_paused = true)]
async fn the_hold_ends_when_the_last_cue_is_given_up_on() {
    let note = Fixture::new(1, FakeTranscriber::new(|_, _| Err(server_failed())));
    note.on_hold(Hold::ServerBusy).await;
    note.transcription.complete().await.unwrap();
    assert_eq!(note.transcription.status().borrow().hold, None);
    assert_eq!(note.transcript(), ["1 Speaker 1: [inaudible]"]);
}

#[tokio::test(start_paused = true)]
async fn a_cue_without_audio_is_given_up_on_at_once() {
    let (_folder, note) = temporary_note();
    leave_pending(&note, &segment(1));
    fs::remove_file(Segments::pending(&note).audio(1)).unwrap();
    let transcription = Transcription::open(note.clone(), Arc::new(FakeTranscriber::working()));
    transcription.complete().await.unwrap();
    assert_eq!(transcript(&note), ["1 Speaker 1: [inaudible]"]);
}

#[tokio::test(start_paused = true)]
async fn an_upload_that_panics_costs_only_its_own_cue() {
    let note =
        Fixture::new(2, FakeTranscriber::new(|cue, _| if cue == 1 { panic!("a bug") } else { Ok("fine".into()) }));
    note.transcription.complete().await.unwrap();
    assert_eq!(note.transcript(), ["1 Speaker 1: [inaudible]", "2 Speaker 1: fine"]);
    assert_eq!(files_in(&note.note.failed_dir()), ["1.json", "1.webm"]);
}

#[tokio::test(start_paused = true)]
async fn a_failed_cue_gets_a_second_chance_when_the_note_is_opened_again() {
    let mut note = Fixture::new(2, FakeTranscriber::new(|_, _| Err(turned_down())));
    note.settle().await;
    note.relaunch(FakeTranscriber::working()).await;
    note.settle().await;
    assert_eq!(note.transcript(), ["1 Speaker 1: text 1", "2 Speaker 1: text 2"]);
    assert_eq!(note.transcriber.most_at_once(), 1);
    assert!(files_in(&note.note.failed_dir()).is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_audio_of_a_failed_cue_stays_until_its_text_is_written() {
    let mut note = Fixture::new(1, FakeTranscriber::new(|_, _| Err(turned_down())));
    note.settle().await;
    // By hand, and in the wrong place.
    let whole = fs::read_to_string(note.note.transcript_file()).unwrap();
    fs::write(note.note.transcript_file(), format!("{whole}\nsomething else\n")).unwrap();
    note.relaunch(FakeTranscriber::working()).await;
    note.settle().await;
    assert_eq!(note.transcriber.attempts(1), 1);
    assert_eq!(files_in(&note.note.failed_dir()), ["1.json", "1.webm"]);

    fs::write(note.note.transcript_file(), whole).unwrap();
    note.relaunch(FakeTranscriber::working()).await;
    note.settle().await;
    assert_eq!(note.transcript(), ["1 Speaker 1: text 1"]);
    assert!(files_in(&note.note.failed_dir()).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_second_chance_is_a_single_attempt_until_the_next_launch() {
    let mut note = Fixture::new(1, FakeTranscriber::new(|_, _| Err(turned_down())));
    note.settle().await;
    note.relaunch(FakeTranscriber::new(|_, _| Err(turned_down()))).await;
    note.settle().await;
    note.transcription.retry_failed();
    note.settle().await;
    assert_eq!(note.transcriber.attempts(1), 1);
    assert_eq!(files_in(&note.note.failed_dir()), ["1.json", "1.webm"]);
    assert_eq!(note.transcription.status().borrow().hold, None);
}

#[tokio::test(start_paused = true)]
async fn second_chances_wait_for_a_connection() {
    let mut note = Fixture::new(2, FakeTranscriber::new(|_, _| Err(turned_down())));
    note.settle().await;
    note.relaunch(FakeTranscriber::new(
        |cue, before| if before == 0 { Err(offline()) } else { Ok(format!("text {cue}")) },
    ))
    .await;
    note.settle().await;
    assert_eq!((note.transcriber.attempts(1), note.transcriber.attempts(2)), (1, 0), "the second would fail too");
    note.transcription.retry_failed();
    note.settle().await;
    assert_eq!(note.transcript()[0], "1 Speaker 1: text 1");
}

#[tokio::test(start_paused = true)]
async fn a_cue_filled_in_by_hand_while_it_is_tried_again_keeps_that_text() {
    let mut note = Fixture::new(1, FakeTranscriber::new(|_, _| Err(turned_down())));
    note.settle().await;
    note.relaunch(FakeTranscriber::working()).await;
    note.transcription.complete().await.unwrap();
    let path = note.note.transcript_file();
    fs::write(&path, fs::read_to_string(&path).unwrap().replace(INAUDIBLE, "by hand")).unwrap();
    note.settle().await;
    assert_eq!(note.transcriber.attempts(1), 1);
    assert_eq!(note.transcript(), ["1 Speaker 1: by hand"]);
}

#[tokio::test(start_paused = true)]
async fn a_transcript_that_cannot_be_written_waits_and_is_written_later() {
    let (_folder, folder) = temporary_note();
    // A folder in the file's place refuses every write.
    fs::create_dir(folder.transcript_file()).unwrap();
    leave_pending(&folder, &segment(1));
    leave_pending(&folder, &segment(2));
    let transcriber = Arc::new(FakeTranscriber::working());
    let transcription = Transcription::open(folder.clone(), transcriber.clone());
    transcription.status().wait_for(|status| status.hold == Some(Hold::CannotSave)).await.unwrap();
    sleep(Duration::from_secs(100)).await;
    assert_eq!(transcription.status().borrow().hold, Some(Hold::CannotSave));
    assert_eq!(files_in(&folder.pending_dir()).len(), 4, "the audio is kept until the text is safe");

    fs::remove_dir(folder.transcript_file()).unwrap();
    transcription.complete().await.unwrap();
    assert_eq!(transcript(&folder), ["1 Speaker 1: text 1", "2 Speaker 1: text 2"]);
    assert_eq!(transcriber.attempts(1), 1, "no upload is repeated for this");
    assert_eq!(transcription.status().borrow().hold, None);
}

#[tokio::test(start_paused = true)]
async fn a_finished_cue_behind_an_unfinished_one_survives_a_quit() {
    let mut note =
        Fixture::new(2, FakeTranscriber::new(|cue, _| if cue == 1 { Err(offline()) } else { Ok("lost".into()) }));
    note.on_hold(Hold::Offline).await;
    sleep(Duration::from_secs(2)).await;
    assert!(note.transcript().is_empty());
    assert_eq!(files_in(&note.note.pending_dir()), ["1.json", "1.webm", "2.json", "2.webm"]);
    note.relaunch(FakeTranscriber::working()).await;
    note.transcription.complete().await.unwrap();
    assert_eq!(note.transcript(), ["1 Speaker 1: text 1", "2 Speaker 1: text 2"]);
}

#[tokio::test(start_paused = true)]
async fn a_moved_note_goes_on_at_its_new_place_and_never_comes_back_at_the_old_one() {
    let note = Fixture::new(2, FakeTranscriber::new(|_, _| Err(offline())));
    note.on_hold(Hold::Offline).await;
    let completion = tokio::spawn({
        let transcription = note.transcription.clone();
        async move { transcription.complete().await }
    });
    tokio::task::yield_now().await;
    note.transcription.retire().await;
    assert!(completion.await.unwrap().is_err(), "nobody is left hanging");

    let moved = NoteFolder::new(note.note.path().with_file_name("Renamed"));
    fs::rename(note.note.path(), moved.path()).unwrap();
    let reopened = Transcription::open(moved.clone(), Arc::new(FakeTranscriber::working()));
    reopened.complete().await.unwrap();
    assert_eq!(transcript(&moved), ["1 Speaker 1: text 1", "2 Speaker 1: text 2"]);
    sleep(Duration::from_secs(120)).await;
    assert!(!note.note.path().exists());

    note.transcription.retire().await;
    assert!(note.transcription.rename_speaker("Speaker 1", "Dana").await.is_err());
    assert_eq!(note.transcription.claim_for_recording().await.unwrap_err(), Busy::Retired);
    assert!(note.transcription.claim_for_import().await.is_err());
}

#[tokio::test(start_paused = true)]
async fn retiring_waits_until_nobody_adds_to_the_note() {
    let note = Fixture::new(0, FakeTranscriber::working());
    let timeline = note.transcription.claim_for_recording().await.unwrap();
    let mut retired = timeline.retired();
    let retiring = tokio::spawn({
        let transcription = note.transcription.clone();
        async move { transcription.retire().await }
    });
    retired.wait_for(|retired| *retired).await.unwrap();
    add(&timeline, 1);
    sleep(Duration::from_secs(5)).await;
    assert!(!retiring.is_finished());
    drop(timeline);
    retiring.await.unwrap();
    assert_eq!(note.transcriber.attempts(1), 0);
    assert_eq!(files_in(&note.note.pending_dir()), ["1.json", "1.webm"], "for whoever opens the note next");
}

#[tokio::test(start_paused = true)]
async fn a_renamed_speaker_keeps_the_name_and_later_cues_start_over() {
    let note = Fixture::new(1, FakeTranscriber::working());
    note.transcription.complete().await.unwrap();
    note.transcription.rename_speaker("Speaker 1", "Dana").await.unwrap();
    let timeline = note.transcription.claim_for_recording().await.unwrap();
    add(&timeline, 2);
    note.transcription.complete().await.unwrap();
    assert_eq!(note.transcript(), ["1 Dana: text 1", "2 Speaker 1: text 2"]);
    assert!(note.transcription.rename_speaker("Dana", "").await.is_err());
}

#[tokio::test(start_paused = true)]
async fn only_one_recording_or_import_adds_to_a_note() {
    let note = Fixture::new(0, FakeTranscriber::working());
    let recording = note.transcription.claim_for_recording().await.unwrap();
    assert_eq!(note.transcription.claim_for_recording().await.unwrap_err(), Busy::Recording);

    // An import waits for its turn.
    let claim = |transcription: Transcription| tokio::spawn(async move { transcription.claim_for_import().await });
    let first = claim(note.transcription.clone());
    sleep(Duration::from_secs(60)).await;
    let cancelled = claim(note.transcription.clone());
    let second = claim(note.transcription.clone());
    sleep(Duration::from_secs(60)).await;
    assert!(!first.is_finished());
    cancelled.abort();
    drop(recording);
    let first = first.await.unwrap().unwrap();
    assert_eq!(note.transcription.claim_for_recording().await.unwrap_err(), Busy::Import);

    // Once its audio is saved, a recording may start, but no other import.
    add(&first, 1);
    first.send(Command::Imported("talk.mp3".into()));
    drop(first);
    let recording = note.transcription.claim_for_recording().await.unwrap();
    drop(recording);
    assert!(!second.is_finished());
    second.await.unwrap().unwrap();
    assert_eq!(note.transcript(), ["1 Speaker 1: text 1"]);
}

#[tokio::test(start_paused = true)]
async fn an_import_counts_as_done_when_its_cues_are_written() {
    let note = Fixture::new(0, FakeTranscriber::working());
    let timeline = note.transcription.claim_for_import().await.unwrap();
    for cue in 1..=7 {
        add(&timeline, cue);
    }
    timeline.send(Command::Imported("talk.mp3".into()));
    drop(timeline);
    note.transcription.complete().await.unwrap();
    assert_eq!(note.transcriber.most_at_once(), 5);
    let state = NoteState::load(&note.note).unwrap();
    assert_eq!(state.imports[&"talk.mp3".into()].status, ImportStatus::Done);
}

#[tokio::test(start_paused = true)]
async fn cues_are_followed_until_the_work_is_over_and_written() {
    let note = Fixture::new(0, FakeTranscriber::working());
    let timeline = note.transcription.claim_for_recording().await.unwrap();
    let mut events = note.transcription.follow();
    add(&timeline, 1);
    let text = |cue| CueEvent::Transcribed { cue, text: format!("text {cue}") };
    assert_eq!(events.recv().await, Some(text(1)));
    assert_eq!(events.recv().await, Some(CueEvent::Written { cue: 1 }));
    sleep(Duration::from_secs(60)).await;
    assert!(events.is_empty() && !events.is_closed(), "the recording goes on");

    add(&timeline, 2);
    drop(timeline);
    assert_eq!(events.recv().await, Some(text(2)));
    assert_eq!(events.recv().await, Some(CueEvent::Written { cue: 2 }));
    assert_eq!(events.recv().await, None);
}

#[tokio::test(start_paused = true)]
async fn a_note_that_cannot_be_put_in_order_says_so_and_is_tried_again() {
    let (_folder, note) = temporary_note();
    // The note's records can't be saved, and there is something to save.
    leave_pending(&note, &segment(4));
    fs::create_dir(note.state_file()).unwrap();
    let transcription = Transcription::open(note.clone(), Arc::new(FakeTranscriber::working()));
    assert_eq!(transcription.claim_for_recording().await.unwrap_err(), Busy::CannotSave);
    assert_eq!(transcription.status().borrow().hold, Some(Hold::CannotSave));

    fs::remove_dir(note.state_file()).unwrap();
    transcription.complete().await.unwrap();
    assert_eq!(transcript(&note), ["4 Speaker 1: text 4"]);
    transcription.claim_for_recording().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn an_import_that_was_undone_is_reported_until_something_new_begins() {
    use simbi_core::note::{ActiveImport, ImportPhase};

    let (_folder, note) = temporary_note();
    NoteState::update(&note, |state| {
        let phase = ImportPhase::Preparing { audio_touched: false };
        let import = ActiveImport { file_name: "talk.mp3".into(), session: 1, base_samples: 0, phase };
        state.active_import = Some(import);
    })
    .unwrap();
    let transcription = Transcription::open(note, Arc::new(FakeTranscriber::working()));
    transcription.complete().await.unwrap();
    assert_eq!(transcription.status().borrow().interrupted_import, Some("talk.mp3".into()));
    let _timeline = transcription.claim_for_recording().await.unwrap();
    transcription.complete().await.unwrap();
    assert_eq!(transcription.status().borrow().interrupted_import, None);
}
