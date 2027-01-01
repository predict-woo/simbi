use std::fmt::Write as _;
use std::fs;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, TestAppContext, size};
use simbi_core::NoteFolder;
use tempfile::TempDir;

use super::*;
use crate::disk::Disk;
use crate::transcript::TranscriptFile;

/// Six hundred lines, one a second.
fn long_transcript() -> String {
    let mut text = String::from("WEBVTT\n");
    for line in 0..600 {
        // The line before 300 is taller than the window.
        let (minutes, words) = (line / 60, "word ".repeat(if line == 299 { 900 } else { line % 40 + 1 }));
        let start = format!("00:{minutes:02}:{:02}", line % 60);
        write!(text, "\n{}\n{start}.000 --> {start}.900\n<v Speaker 1>{words}\n", line + 1).unwrap();
    }
    text
}

struct Shown {
    note: NoteFolder,
    list: Entity<TranscriptList>,
    window: AnyWindowHandle,
    _folder: TempDir,
}

impl Shown {
    fn open(cx: &mut TestAppContext) -> Self {
        cx.update(gpui_kit::init);
        let folder = tempfile::tempdir().unwrap();
        let note = NoteFolder::new(folder.path());
        fs::write(note.transcript_file(), long_transcript()).unwrap();
        let file = TranscriptFile::read(&note);
        let disk = cx.new(|_| Disk::default());
        let transcript = cx.new(|cx| Transcript::new(note.clone(), file, &disk, cx));
        let window = cx.open_window(size(px(340.), px(600.)), |_, cx| TranscriptList::new(transcript, cx));
        let shown = Self { note, list: window.root(cx).unwrap(), window: window.into(), _folder: folder };
        shown.draw(cx);
        shown
    }

    fn draw(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            cx.update_window(self.window, |_, window, cx| window.render_frame(cx)).unwrap();
            cx.run_until_parked();
        }
    }

    fn reveal(&self, second: u64, cx: &mut TestAppContext) {
        self.list.update(cx, |list, cx| list.reveal(Duration::from_secs(second), cx));
        self.draw(cx);
    }

    fn set_position(&self, second: Option<u64>, is_playing: bool, cx: &mut TestAppContext) {
        let position = second.map(Duration::from_secs);
        self.list.update(cx, |list, cx| list.set_position(position, is_playing, cx));
        self.draw(cx);
    }

    fn is_in_view(&self, line: usize, cx: &mut TestAppContext) -> bool {
        self.list.read_with(cx, |list, _| {
            let page = list.list.viewport_bounds();
            list.list.bounds_for_item(line).is_some_and(|line| page.top() <= line.top() && line.top() < page.bottom())
        })
    }
}

#[gpui_kit::test]
fn a_citation_far_into_a_long_transcript_brings_its_line_into_view(cx: &mut TestAppContext) {
    let shown = Shown::open(cx);
    for line in [500, 503, 3, 599, 300, 250, 249, 256] {
        shown.reveal(line as u64, cx);
        shown.list.read_with(cx, |list, _| {
            let page = list.list.viewport_bounds();
            let shown = list.list.bounds_for_item(line).expect("the line was drawn");
            let reach = px(32.);
            assert!(shown.top() >= page.top() + reach, "line {line} is under the upper fade: {shown:?}");
            let end = if line == 599 { page.bottom() } else { page.bottom() - reach };
            assert!(shown.bottom() <= end, "line {line} is under the lower fade: {shown:?}");
        });
    }
}

#[gpui_kit::test]
fn the_line_at_the_playhead_comes_into_view_whenever_it_moves(cx: &mut TestAppContext) {
    let shown = Shown::open(cx);
    shown.reveal(599, cx);
    shown.set_position(Some(0), false, cx);
    assert!(shown.is_in_view(599, cx), "a recording that has just ended leaves the reader alone");
    shown.set_position(Some(400), false, cx);
    assert!(shown.is_in_view(400, cx), "it was skipped to in a pause");
    shown.reveal(20, cx);
    shown.set_position(Some(400), true, cx);
    assert!(shown.is_in_view(400, cx), "it goes on there");
}

#[gpui_kit::test]
fn the_marked_line_stays_the_same_when_others_come_before_it(cx: &mut TestAppContext) {
    let shown = Shown::open(cx);
    shown.set_position(Some(400), false, cx);
    let current = |cx: &mut TestAppContext| {
        shown.list.read_with(cx, |list, _| list.current.map(|line| list.shown.lines()[line].start))
    };
    assert_eq!(current(cx), Some(Duration::from_secs(400)));
    // The lines of the first minute become one.
    let (head, rest) = (&long_transcript()[..6], long_transcript());
    let rest = &rest[rest.find("\n61\n").unwrap()..];
    fs::write(shown.note.transcript_file(), format!("{head}\n{rest}")).unwrap();
    let transcript = shown.list.read_with(cx, |list, _| list.transcript.clone());
    transcript.update(cx, |transcript, cx| {
        transcript.adopt(TranscriptFile::read(&shown.note));
        cx.notify();
    });
    shown.draw(cx);
    assert_eq!(shown.list.read_with(cx, |list, _| list.shown.lines().len()), 540);
    assert_eq!(current(cx), Some(Duration::from_secs(400)));
}
