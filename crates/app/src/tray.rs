//! Simbi in the menu bar, where it can be reached while it has no windows.

use std::path::PathBuf;

use anyhow::Context as _;
use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, Global, Subscription, Task, WeakEntity};
use objc2::MainThreadMarker;
use simbi_core::NoteFolder;
use simbi_core::transcript::citation;
use simbi_menu_bar::{self as menu_bar, Event, Picture, StatusItem};
use tokio::sync::mpsc;

use crate::app::Simbi;
use crate::jobs::Recorder;
use crate::windows::{self, Closed, RecordingPanel};

/// Under this name the Mac remembers where the user has put it.
const NAME: &str = "Simbi";

/// How much of a note's name fits into the menu.
const LONGEST_NAME: usize = 40;

pub struct Tray {
    /// `None` while the user doesn't want it.
    item: Option<StatusItem>,
    /// What the item shows.
    face: Face,
    panel: Option<(Entity<RecordingPanel>, Subscription)>,
    /// The clock next to the picture goes by it.
    followed: Option<(Entity<Recorder>, Subscription)>,
    events: mpsc::UnboundedSender<Event>,
    _handling: Task<()>,
    _subscriptions: [Subscription; 3],
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Face {
    sign: Option<Sign>,
    clock: Option<String>,
    /// An entry's place in the menu is its place in here.
    entries: Vec<Entry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    Idle,
    Recording,
    /// The panel is open. Another click takes it back.
    Open,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Item { title: String, command: Command },
    Separator,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Command {
    ShowNote(PathBuf),
    StopRecording(PathBuf),
    ToggleMute(PathBuf),
    ShowSimbi,
    NewNote,
    NewRecording,
    ShowSettings,
    Quit,
}

/// A note that is being recorded.
struct Recorded {
    note: NoteFolder,
    /// `None` if the microphone isn't recorded at all.
    is_muted: Option<bool>,
}

/// Keeps it there.
struct Installed {
    _tray: Entity<Tray>,
}

impl Global for Installed {}

/// Puts Simbi into the menu bar for as long as the settings want it there.
pub fn install(cx: &mut App) {
    let tray = cx.new(Tray::new);
    cx.set_global(Installed { _tray: tray });
}

impl Tray {
    fn new(cx: &mut Context<Self>) -> Self {
        let Simbi { settings, jobs, library, .. } = Simbi::global(cx).clone();
        let (events, received) = mpsc::unbounded_channel();
        let mut tray = Self {
            item: None,
            face: Face::default(),
            panel: None,
            followed: None,
            events,
            _handling: cx.spawn(async move |this, cx| handle_events(this, received, cx).await),
            _subscriptions: [
                cx.observe(&settings, |this, _, cx| this.refresh(cx)),
                cx.observe(&jobs, |this, _, cx| this.refresh(cx)),
                // A note may have another name now.
                cx.observe(&library, |this, _, cx| this.refresh(cx)),
            ],
        };
        tray.refresh(cx);
        tray
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Simbi { settings, jobs, .. } = Simbi::global(cx).clone();
        let Some(main_thread) = MainThreadMarker::new().filter(|_| settings.read(cx).current().stays_in_menu_bar)
        else {
            self.close_panel(cx);
            (self.item, self.face, self.followed) = (None, Face::default(), None);
            return;
        };
        let recorder = jobs.read(cx).recording(cx).map(|jobs| jobs.read(cx).recorder().clone());
        if self.followed.as_ref().map(|(followed, _)| followed) != recorder.as_ref() {
            self.followed = recorder.map(|recorder| {
                let subscription = cx.observe(&recorder, |this, _, cx| this.refresh(cx));
                (recorder, subscription)
            });
        }
        let face = self.look(cx);
        let events = self.events.clone();
        // Nobody handles them any more when Simbi quits.
        let item =
            self.item.get_or_insert_with(|| StatusItem::new(NAME, move |event| _ = events.send(event), main_thread));
        item.set_has_panel(self.followed.is_some());
        // Recordings report ten times a second, so this changes only what is different.
        let shown = std::mem::replace(&mut self.face, face);
        if self.face.sign != shown.sign
            && let Some(sign) = self.face.sign
        {
            match sign.picture(cx) {
                Ok(picture) => item.set_picture(&picture),
                Err(error) => tracing::error!("the menu bar doesn't show what is going on: {error:?}"),
            }
        }
        if self.face.clock != shown.clock || shown.sign.is_none() {
            item.set_text(self.face.clock.as_deref());
            // The clock would be read out every second.
            item.describe(if self.followed.is_some() { "Simbi, recording" } else { "Simbi" });
        }
        if self.face.entries != shown.entries {
            item.set_menu(&self.face.entries.iter().map(Entry::in_menu).collect::<Vec<_>>());
        }
    }

    fn look(&self, cx: &App) -> Face {
        let jobs = Simbi::global(cx).jobs.read(cx);
        let recorded = jobs.recorded(cx).map(|jobs| {
            let recorder = jobs.recorder().read(cx);
            let has_microphone = recorder.status().is_some_and(|status| status.microphone.is_some());
            Recorded { note: jobs.note().clone(), is_muted: has_microphone.then(|| recorder.is_muted()) }
        });
        let sign = match (&self.panel, &self.followed) {
            (Some(_), _) => Sign::Open,
            (None, Some(_)) => Sign::Recording,
            (None, None) => Sign::Idle,
        };
        let status = self.followed.as_ref().and_then(|(recorder, _)| recorder.read(cx).status());
        Face {
            sign: Some(sign),
            clock: status.map(|status| citation::render(status.elapsed)),
            entries: entries(&recorded.collect::<Vec<_>>()),
        }
    }

    fn handle(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Chosen(place) => {
                if let Some(Entry::Item { command, .. }) = self.face.entries.get(place).cloned() {
                    command.run(cx);
                }
            }
            Event::PanelOpens => self.open_panel(cx),
            Event::PanelCloses => self.close_panel(cx),
        }
    }

    fn open_panel(&mut self, cx: &mut Context<Self>) {
        let Some(item) = &self.item else { return };
        let jobs = Simbi::global(cx).jobs.read(cx).recording(cx);
        let Some((jobs, anchor)) = jobs.zip(item.anchor()) else {
            // The recording ended just now.
            item.panel_closed();
            return;
        };
        let panel = windows::open_recording_panel(&jobs, anchor, cx);
        let closed = cx.subscribe(&panel, |this, _, _: &Closed, cx| {
            this.panel = None;
            if let Some(item) = &this.item {
                item.panel_closed();
            }
            this.refresh(cx);
        });
        self.panel = Some((panel, closed));
        self.refresh(cx);
    }

    fn close_panel(&self, cx: &mut Context<Self>) {
        if let Some((panel, _)) = &self.panel {
            panel.update(cx, RecordingPanel::close);
        }
    }
}

async fn handle_events(tray: WeakEntity<Tray>, mut events: mpsc::UnboundedReceiver<Event>, cx: &mut AsyncApp) {
    while let Some(event) = events.recv().await {
        if tray.update(cx, |tray, cx| tray.handle(event, cx)).is_err() {
            return;
        }
    }
}

impl Sign {
    fn picture(self, cx: &App) -> anyhow::Result<Picture> {
        let svg: &[u8] = match self {
            Self::Idle => include_bytes!("../assets/menu-bar/idle.svg"),
            Self::Recording => include_bytes!("../assets/menu-bar/recording.svg"),
            Self::Open => include_bytes!("../assets/menu-bar/open.svg"),
        };
        // Drawn with the two pixels per point that most displays have.
        let drawn = cx.svg_renderer().render_single_frame(svg, 1.)?;
        let size = drawn.size(0);
        let (width, height) = (size.width.0.try_into()?, size.height.0.try_into()?);
        Picture::new(drawn.as_bytes(0).unwrap_or_default(), width, height).context("the picture is empty")
    }
}

impl Entry {
    fn in_menu(&self) -> menu_bar::Entry {
        match self {
            Self::Item { title, .. } => menu_bar::Entry::Item(title.clone()),
            Self::Separator => menu_bar::Entry::Separator,
        }
    }
}

impl Command {
    fn run(self, cx: &mut App) {
        let Simbi { library, jobs, .. } = Simbi::global(cx).clone();
        let recorder = |note, cx: &mut App| {
            let jobs = jobs.update(cx, |jobs, cx| jobs.of(&NoteFolder::new(note), cx));
            jobs.read(cx).recorder().clone()
        };
        match self {
            Self::ShowNote(note) => {
                windows::show_main(cx);
                library.update(cx, |library, cx| library.open(&note, cx));
            }
            Self::StopRecording(note) => recorder(note, cx).update(cx, Recorder::stop),
            Self::ToggleMute(note) => recorder(note, cx).update(cx, Recorder::toggle_mute),
            Self::ShowSimbi => windows::show_main(cx),
            Self::NewNote => _ = windows::show_new_note(cx),
            Self::NewRecording => windows::record_new_note(cx),
            Self::ShowSettings => windows::show_settings(cx),
            Self::Quit => cx.quit(),
        }
    }
}

fn entries(recorded: &[Recorded]) -> Vec<Entry> {
    let item = |title: &str, command| Entry::Item { title: title.to_owned(), command };
    let mut entries = Vec::new();
    for Recorded { note, is_muted } in recorded {
        let (name, path) = (short_name(note), note.path());
        entries.push(item(&format!("Stop Recording “{name}”"), Command::StopRecording(path.to_owned())));
        entries.extend(is_muted.map(|is_muted| {
            let title = if is_muted { "Unmute Microphone" } else { "Mute Microphone" };
            item(title, Command::ToggleMute(path.to_owned()))
        }));
        entries.push(item(&format!("Show “{name}”"), Command::ShowNote(path.to_owned())));
        entries.push(Entry::Separator);
    }
    entries.extend([
        item("Open Simbi", Command::ShowSimbi),
        item("New Note", Command::NewNote),
        item("New Recording", Command::NewRecording),
        Entry::Separator,
        item("Settings…", Command::ShowSettings),
        Entry::Separator,
        item("Quit Simbi", Command::Quit),
    ]);
    entries
}

fn short_name(note: &NoteFolder) -> String {
    let name = note.name().to_string();
    match name.char_indices().nth(LONGEST_NAME) {
        Some((end, _)) => format!("{}…", name[..end].trim_end()),
        None => name,
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;

    #[test]
    fn a_recording_can_be_stopped_and_muted_from_the_menu() {
        let titles = |recorded: &[Recorded]| -> Vec<String> {
            let title = |entry| match entry {
                Entry::Item { title, .. } => Some(title),
                Entry::Separator => None,
            };
            entries(recorded).into_iter().filter_map(title).collect()
        };
        let recorded = |is_muted| [Recorded { note: NoteFolder::new("/notes/Standup"), is_muted }];
        let usual = ["Open Simbi", "New Note", "New Recording", "Settings…", "Quit Simbi"];
        assert_eq!(titles(&[]), usual);
        let recording = titles(&recorded(Some(false)));
        assert_eq!(recording[..3], ["Stop Recording “Standup”", "Mute Microphone", "Show “Standup”"]);
        assert_eq!(recording[3..], usual);
        assert_eq!(titles(&recorded(Some(true)))[1], "Unmute Microphone");
        assert_eq!(titles(&recorded(None))[1], "Show “Standup”", "without a microphone");
    }

    #[test]
    fn a_long_name_is_cut_between_two_characters() {
        let name = "ä".repeat(LONGEST_NAME);
        assert_eq!(short_name(&NoteFolder::new(format!("/notes/{name}"))), name);
        assert_eq!(short_name(&NoteFolder::new(format!("/notes/{name}ä"))), format!("{name}…"));
    }

    #[gpui_kit::test]
    fn every_sign_has_a_picture(cx: &mut TestAppContext) {
        cx.update(|cx| {
            for sign in [Sign::Idle, Sign::Recording, Sign::Open] {
                sign.picture(cx).unwrap();
            }
        });
    }
}
