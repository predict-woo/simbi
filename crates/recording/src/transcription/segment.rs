//! Pieces of audio on disk that wait for their text: `<cue>.webm` and `<cue>.json`.

use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io};

use serde::{Deserialize, Serialize};
use simbi_core::transcript::{Cue, speaker};
use simbi_core::{FileError, NoteFolder, json};

/// Everything about a cue but its text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Segment {
    #[serde(rename = "cueIndex")]
    pub cue: u32,
    /// A position in the note's audio, like `end`.
    #[serde(rename = "startSec", with = "seconds")]
    pub start: Duration,
    #[serde(rename = "endSec", with = "seconds")]
    pub end: Duration,
    /// Counts from 0.
    pub speaker: usize,
    pub continuation: bool,
}

impl Segment {
    pub fn into_cue(self, text: String) -> Cue {
        Cue {
            index: self.cue,
            start: self.start,
            end: self.end,
            speaker: speaker::label(self.speaker),
            text,
            continuation: self.continuation,
        }
    }
}

/// A folder of segments. It may not exist yet.
#[derive(Clone, Debug)]
pub(crate) struct Segments(PathBuf);

impl Segments {
    /// Waiting for their text.
    pub fn pending(note: &NoteFolder) -> Self {
        Self(note.pending_dir())
    }

    /// Given up on.
    pub fn failed(note: &NoteFolder) -> Self {
        Self(note.failed_dir())
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    pub fn audio(&self, cue: u32) -> PathBuf {
        self.0.join(format!("{cue}.webm"))
    }

    fn description(&self, cue: u32) -> PathBuf {
        self.0.join(format!("{cue}.json"))
    }

    /// Makes the segment count. Its audio has to be there already.
    pub fn describe(&self, segment: &Segment) -> Result<(), FileError> {
        json::write(&self.description(segment.cue), segment)
    }

    /// All readable segments, in order.
    pub fn all(&self) -> Vec<Segment> {
        let read = |cue| {
            json::read(&self.description(cue)).unwrap_or_else(|error| {
                tracing::warn!("skipping an unreadable segment: {error}");
                None
            })
        };
        self.cues().into_iter().filter_map(read).collect()
    }

    /// The highest number a segment has, readable or not.
    pub fn last_cue(&self) -> Option<u32> {
        self.cues().last().copied()
    }

    fn cues(&self) -> Vec<u32> {
        let files = fs::read_dir(&self.0).into_iter().flatten().flatten().map(|file| file.path());
        let descriptions = files.filter(|path| path.extension().is_some_and(|extension| extension == "json"));
        let mut cues: Vec<_> = descriptions.filter_map(|path| path.file_stem()?.to_str()?.parse().ok()).collect();
        cues.sort_unstable();
        cues
    }

    pub fn remove(&self, cue: u32) {
        // Without its description a segment doesn't count any more, so that goes first.
        for path in [self.description(cue), self.audio(cue)] {
            match fs::remove_file(&path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    tracing::warn!("removing {} failed: {error}", path.display());
                }
                _ => {}
            }
        }
    }

    /// Moves a segment to another folder of the note.
    pub fn hand_over(&self, cue: u32, to: &Self, note: &NoteFolder) -> io::Result<()> {
        note.create_dir(&to.0)?;
        // The description goes last: should this stop halfway, the segment is still
        // here and the rest is done next time.
        for (from, to) in [(self.audio(cue), to.audio(cue)), (self.description(cue), to.description(cue))] {
            match fs::rename(from, to) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }
}

mod seconds {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(time: &Duration, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(time.as_secs_f64())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
        Duration::try_from_secs_f64(f64::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{segment, temporary_note};

    fn stage(note: &NoteFolder, cue: u32) -> Segments {
        let pending = Segments::pending(note);
        note.create_dir(pending.folder()).unwrap();
        fs::write(pending.audio(cue), "sound").unwrap();
        pending.describe(&segment(cue)).unwrap();
        pending
    }

    #[test]
    fn the_description_has_the_documented_format() {
        let (_folder, note) = temporary_note();
        let pending = Segments::pending(&note);
        note.create_dir(pending.folder()).unwrap();
        let start = Duration::from_micros(3_360_000);
        let segment = Segment { cue: 12, start, end: start * 2, speaker: 1, continuation: false };
        pending.describe(&segment).unwrap();
        assert_eq!(
            fs::read_to_string(pending.folder().join("12.json")).unwrap(),
            "{\n  \"continuation\": false,\n  \"cueIndex\": 12,\n  \"endSec\": 6.72,\n  \"speaker\": 1,\n  \"startSec\": 3.36\n}"
        );
        assert_eq!(pending.all(), [segment]);
    }

    #[test]
    fn segments_are_listed_in_order_without_unreadable_ones() {
        let (_folder, note) = temporary_note();
        assert!(Segments::pending(&note).all().is_empty(), "no folder yet");
        for cue in [10, 9, 2] {
            stage(&note, cue);
        }
        let pending = Segments::pending(&note);
        fs::write(pending.folder().join("11.json"), "{").unwrap();
        fs::write(pending.folder().join("12.json"), r#"{"cueIndex":12,"startSec":-1,"endSec":2}"#).unwrap();
        fs::write(pending.folder().join("notes.json"), "{}").unwrap();
        // The app died before it wrote the description.
        fs::write(pending.audio(13), "sound").unwrap();
        assert_eq!(pending.all().iter().map(|segment| segment.cue).collect::<Vec<_>>(), [2, 9, 10]);
        assert_eq!(pending.last_cue(), Some(12), "an unreadable one still has its number");
    }

    #[test]
    fn a_segment_moves_with_its_audio() {
        let (_folder, note) = temporary_note();
        let (pending, failed) = (stage(&note, 3), Segments::failed(&note));
        pending.hand_over(3, &failed, &note).unwrap();
        assert!(pending.all().is_empty());
        assert_eq!(failed.all().len(), 1);
        assert_eq!(fs::read(failed.audio(3)).unwrap(), b"sound");

        failed.remove(3);
        assert_eq!(fs::read_dir(failed.folder()).unwrap().count(), 0);
    }

    #[test]
    fn a_move_that_stopped_halfway_can_be_finished() {
        let (_folder, note) = temporary_note();
        let (pending, failed) = (stage(&note, 3), Segments::failed(&note));
        note.create_dir(failed.folder()).unwrap();
        fs::rename(pending.audio(3), failed.audio(3)).unwrap();
        assert_eq!(pending.all().len(), 1, "it still counts as pending");
        pending.hand_over(3, &failed, &note).unwrap();
        assert!(failed.audio(3).exists() && failed.all().len() == 1);
    }
}
