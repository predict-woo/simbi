use std::fs;

use super::*;
use crate::testing::temporary_note;

fn store(note: &NoteFolder, json: &str) {
    note.create_dir(&note.state_dir()).unwrap();
    fs::write(note.state_file(), json).unwrap();
}

fn preparing(file_name: &str) -> ActiveImport {
    let phase = ImportPhase::Preparing { audio_touched: false };
    ActiveImport { file_name: file_name.into(), session: 3, base_samples: 160_000, phase }
}

/// Written by the Swift app.
const STORED: &str = r#"{
  "activeImport" : {
    "audioTouched" : true,
    "baseSamples" : 160000,
    "fileName" : "talk.mp4",
    "n" : 3,
    "phase" : 1
  },
  "activeSession" : {
    "baseSamples" : 1440000,
    "n" : 3,
    "wallStart" : "2025-08-17T03:08:20Z"
  },
  "conversions" : {
    "b.docx" : {
      "status" : "failed"
    },
    "슬라이드.pdf" : {
      "status" : "converting",
      "threadId" : "thr_1"
    }
  },
  "fixerInstructionsHash" : "abcd",
  "fixerInstructionsVersion" : 4,
  "fixerThreadId" : "thr_fixer",
  "imports" : {
    "talk.mp4" : {
      "status" : "analyzing"
    }
  },
  "lastSessionEnd" : "2025-08-17T03:06:40Z",
  "nextCueIndex" : 8,
  "sessionCount" : 2,
  "totalSamples" : 1440000
}"#;

fn stored() -> NoteState {
    NoteState {
        recording: RecordingState {
            next_cue_index: 8,
            session_count: 2,
            total_samples: 1_440_000,
            last_session_end: Some("2025-08-17T03:06:40Z".parse().unwrap()),
            active_session: Some(ActiveSession {
                number: 3,
                base_samples: 1_440_000,
                started: "2025-08-17T03:08:20Z".parse().unwrap(),
            }),
        },
        fixer: Some(FixerThread {
            id: "thr_fixer".into(),
            instructions_version: 4,
            instructions_hash: Some("abcd".into()),
        }),
        conversions: BTreeMap::from([
            ("b.docx".into(), Conversion { status: ConversionStatus::Failed, thread_id: None }),
            (
                "슬라이드.pdf".into(),
                Conversion { status: ConversionStatus::Converting, thread_id: Some("thr_1".into()) },
            ),
        ]),
        imports: BTreeMap::from([("talk.mp4".into(), MediaImport { status: ImportStatus::Analyzing })]),
        active_import: Some(ActiveImport {
            phase: ImportPhase::Preparing { audio_touched: true },
            ..preparing("talk.mp4")
        }),
    }
}

#[test]
fn reads_and_writes_the_format_of_existing_notes() {
    let (_folder, note) = temporary_note();
    store(&note, STORED);
    assert_eq!(NoteState::load(&note).unwrap(), stored());

    NoteState::update(&note, |_| ()).unwrap();
    let written = fs::read_to_string(note.state_file()).unwrap();
    assert_eq!(written, STORED.replace(" : ", ": "), "the same but for the spacing");
}

#[test]
fn a_new_note_starts_at_cue_1_and_changes_are_kept() {
    let (_folder, note) = temporary_note();
    let mut recording = NoteState::load(&note).unwrap().recording;
    assert_eq!(recording, RecordingState::default());
    assert_eq!(recording.next_cue_index, 1);

    recording.next_cue_index = 8;
    recording.session_count = 2;
    recording.total_samples = 1_440_000;
    recording.active_session = Some(ActiveSession { number: 3, base_samples: 1_440_000, started: WallClock::now() });
    recording.save(&note).unwrap();
    assert_eq!(NoteState::load(&note).unwrap().recording, recording);
}

#[test]
fn conversions_are_kept_and_may_be_missing_in_older_files() {
    let (_folder, note) = temporary_note();
    store(&note, r#"{"nextCueIndex": 4}"#);
    assert!(NoteState::load(&note).unwrap().conversions.is_empty());

    let conversion = Conversion { status: ConversionStatus::Converting, thread_id: Some("thr_1".into()) };
    NoteState::update(&note, |state| state.conversions.insert("slides.pdf".into(), conversion.clone())).unwrap();
    let loaded = NoteState::load(&note).unwrap();
    assert_eq!(loaded.conversions[&FileName::new("slides.pdf")], conversion);
    assert_eq!(loaded.recording.next_cue_index, 4);
}

#[test]
fn a_file_is_found_by_either_encoding_of_its_name() {
    let (_folder, note) = temporary_note();
    store(&note, "{\"conversions\": {\"re\u{301}sume\u{301}.pdf\": {\"status\": \"done\"}}}");
    assert!(NoteState::load(&note).unwrap().conversions.contains_key(&FileName::new("résumé.pdf")));
}

#[test]
fn a_recording_and_the_other_writers_keep_each_others_parts() {
    let (_folder, note) = temporary_note();
    // The pipeline takes its copy when the session starts...
    let mut recording = NoteState::load(&note).unwrap().recording;
    recording.next_cue_index = 9;

    // ...others write while it is held...
    let done = Conversion { status: ConversionStatus::Done, thread_id: Some("thr_2".into()) };
    let fixer = FixerThread { id: "thr_fixer".into(), instructions_version: 1, instructions_hash: None };
    NoteState::update(&note, |state| {
        state.conversions.insert("report.docx".into(), done.clone());
        state.fixer = Some(fixer.clone());
    })
    .unwrap();

    // ...and saving it must not undo that.
    recording.save(&note).unwrap();
    let state = NoteState::load(&note).unwrap();
    assert_eq!(state.recording.next_cue_index, 9);
    assert_eq!(state.conversions[&FileName::new("report.docx")], done);
    assert_eq!(state.fixer, Some(fixer));
}

#[test]
fn updates_from_many_threads_are_all_kept() {
    let (_folder, note) = temporary_note();
    std::thread::scope(|scope| {
        for number in 0..16 {
            let note = &note;
            scope.spawn(move || {
                let done = Conversion { status: ConversionStatus::Done, thread_id: None };
                NoteState::update(note, |state| state.conversions.insert(format!("{number}.pdf").into(), done))
                    .unwrap();
            });
        }
    });
    assert_eq!(NoteState::load(&note).unwrap().conversions.len(), 16);
}

#[test]
fn unknown_keys_are_tolerated() {
    let (_folder, note) = temporary_note();
    store(
        &note,
        r#"{
          "nextCueIndex": 7,
          "fixerThreadId": "thr_1",
          "chatThreadId": "thr_42",
          "someFutureField": {"nested": true}
        }"#,
    );
    let state = NoteState::load(&note).unwrap();
    assert_eq!(state.recording.next_cue_index, 7);
    assert_eq!(state.fixer.unwrap().id, "thr_1");
    assert!(state.conversions.is_empty());
}

#[test]
fn imports_are_kept() {
    let (_folder, note) = temporary_note();
    for phase in [ImportPhase::Preparing { audio_touched: false }, ImportPhase::Transcribing] {
        let import = ActiveImport { phase, ..preparing("talk.mp4") };
        NoteState::update(&note, |state| {
            state.active_import = Some(import.clone());
            state.imports.insert("talk.mp4".into(), MediaImport { status: ImportStatus::Analyzing });
        })
        .unwrap();
        let loaded = NoteState::load(&note).unwrap();
        assert_eq!(loaded.active_import, Some(import));
        assert_eq!(loaded.imports[&FileName::new("talk.mp4")].status, ImportStatus::Analyzing);
    }
}

#[test]
fn files_from_before_imports_still_load() {
    let (_folder, note) = temporary_note();
    store(&note, r#"{"nextCueIndex": 5, "sessionCount": 1, "totalSamples": 320000}"#);
    let state = NoteState::load(&note).unwrap();
    assert_eq!(state.active_import, None);
    assert!(state.imports.is_empty());
    assert_eq!(state.recording.next_cue_index, 5);
}

#[test]
fn an_import_that_does_not_say_whether_it_touched_the_audio_did_not() {
    let (_folder, note) = temporary_note();
    store(&note, r#"{"activeImport": {"fileName": "talk.mp4", "n": 2, "baseSamples": 80000, "phase": 1}}"#);
    let import = NoteState::load(&note).unwrap().active_import.unwrap();
    assert_eq!(import.phase, ImportPhase::Preparing { audio_touched: false });
}

#[test]
fn saving_a_recording_keeps_the_import_on_disk() {
    let (_folder, note) = temporary_note();
    NoteState::update(&note, |state| {
        state.imports.insert("talk.mp4".into(), MediaImport { status: ImportStatus::Transcribing });
        state.active_import = Some(ActiveImport { phase: ImportPhase::Transcribing, ..preparing("talk.mp4") });
    })
    .unwrap();

    RecordingState { total_samples: 999, ..RecordingState::default() }.save(&note).unwrap();

    let state = NoteState::load(&note).unwrap();
    assert_eq!(state.recording.total_samples, 999);
    assert_eq!(state.imports[&FileName::new("talk.mp4")].status, ImportStatus::Transcribing);
    assert_eq!(state.active_import.unwrap().phase, ImportPhase::Transcribing);
}

#[test]
fn an_unreadable_file_counts_as_a_fresh_state() {
    let (_folder, note) = temporary_note();
    store(&note, "{ not json");
    assert!(NoteState::load(&note).is_err());
    assert_eq!(NoteState::current(&note), NoteState::default());
}

#[test]
fn a_note_that_is_gone_is_not_brought_back() {
    let parent = tempfile::tempdir().unwrap();
    let note = NoteFolder::new(parent.path().join("Renamed"));
    assert!(RecordingState::default().save(&note).is_err());
    assert!(!note.path().exists());
}
