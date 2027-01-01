//! Simbi in the menu bar, where it can be reached while it has no windows.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, AsyncApp, Context, Entity, Global, Subscription, Task, WeakEntity};
use objc2::MainThreadMarker;
use objc2_app_kit::NSAccessibility as _;
use objc2_foundation::ns_string;
use simbi_core::NoteFolder;
use tokio::sync::mpsc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::app::Simbi;
use crate::jobs::Recorder;
use crate::windows;

/// Under this name the Mac remembers where the user has put it.
const NAME: &str = "Simbi";

const IDLE: &[u8] = include_bytes!("../assets/menu-bar/idle.svg");
const RECORDING: &[u8] = include_bytes!("../assets/menu-bar/recording.svg");

/// How much of a note's name fits into the menu.
const LONGEST_NAME: usize = 40;

pub struct Tray {
    /// `None` while the user doesn't want it.
    icon: Option<TrayIcon>,
    /// What the menu shows. An item's id is its place in here.
    entries: Vec<Entry>,
    _commands: Task<()>,
    _subscriptions: [Subscription; 3],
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
    ShowSimbi,
    NewNote,
    NewRecording,
    ShowSettings,
    Quit,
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
        let (sender, commands) = mpsc::unbounded_channel();
        // The receiver goes only when Simbi does.
        MenuEvent::set_event_handler(Some(Arc::new(move |event| _ = sender.send(event))));
        let mut tray = Self {
            icon: None,
            entries: Vec::new(),
            _commands: cx.spawn(async move |this, cx| follow_commands(this, commands, cx).await),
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

    /// Recordings report ten times a second, so this changes only what is different.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Simbi { settings, jobs, .. } = Simbi::global(cx).clone();
        if !settings.read(cx).current().stays_in_menu_bar {
            (self.icon, self.entries) = (None, Vec::new());
            return;
        }
        let recorded: Vec<_> = jobs.read(cx).recorded(cx).cloned().collect();
        let entries = entries(&recorded);
        if self.entries == entries {
            return;
        }
        if let Err(error) = self.show(&entries, !recorded.is_empty(), cx) {
            tracing::error!("the menu bar doesn't show what is going on: {error:?}");
        }
        // Another try would most likely fail as well.
        self.entries = entries;
    }

    fn show(&mut self, entries: &[Entry], is_recording: bool, cx: &App) -> anyhow::Result<()> {
        let picture = picture(if is_recording { RECORDING } else { IDLE }, cx)?;
        let menu = menu(entries)?;
        if let Some(icon) = &self.icon {
            icon.set_menu(Some(Box::new(menu)));
            icon.set_icon_templated(Some(picture))?;
        } else {
            let builder = TrayIconBuilder::new().with_id(NAME).with_icon_templated(picture).with_menu(Box::new(menu));
            self.icon = Some(builder.build()?);
        }
        self.describe(is_recording);
        Ok(())
    }

    /// Says to a screen reader what the picture shows.
    fn describe(&self, is_recording: bool) {
        let item = self.icon.as_ref().and_then(TrayIcon::ns_status_item);
        let button = item.zip(MainThreadMarker::new()).and_then(|(item, main_thread)| item.button(main_thread));
        if let Some(button) = button {
            let label = if is_recording { ns_string!("Simbi, recording") } else { ns_string!("Simbi") };
            button.setAccessibilityLabel(Some(label));
        }
    }
}

async fn follow_commands(tray: WeakEntity<Tray>, mut commands: mpsc::UnboundedReceiver<MenuEvent>, cx: &mut AsyncApp) {
    while let Some(MenuEvent { id }) = commands.recv().await {
        let Ok(entry) = tray.read_with(cx, |tray, _| tray.entries.get(id.0.parse::<usize>().ok()?).cloned()) else {
            return;
        };
        if let Some(Entry::Item { command, .. }) = entry {
            cx.update(|cx| command.run(cx));
        }
    }
}

impl Command {
    fn run(self, cx: &mut App) {
        let Simbi { library, jobs, .. } = Simbi::global(cx).clone();
        match self {
            Self::ShowNote(note) => {
                windows::show_main(cx);
                library.update(cx, |library, cx| library.open(&note, cx));
            }
            Self::StopRecording(note) => {
                let jobs = jobs.update(cx, |jobs, cx| jobs.of(&NoteFolder::new(note), cx));
                let recorder = jobs.read(cx).recorder().clone();
                recorder.update(cx, Recorder::stop);
            }
            Self::ShowSimbi => windows::show_main(cx),
            Self::NewNote => _ = windows::show_new_note(cx),
            Self::NewRecording => windows::record_new_note(cx),
            Self::ShowSettings => windows::show_settings(cx),
            Self::Quit => cx.quit(),
        }
    }
}

fn entries(recorded: &[NoteFolder]) -> Vec<Entry> {
    let item = |title: &str, command| Entry::Item { title: title.to_owned(), command };
    let mut entries = Vec::new();
    for note in recorded {
        let (name, path) = (short_name(note), note.path());
        entries.push(item(&format!("Stop Recording “{name}”"), Command::StopRecording(path.to_owned())));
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

fn menu(entries: &[Entry]) -> anyhow::Result<Menu> {
    let menu = Menu::new();
    for (index, entry) in entries.iter().enumerate() {
        match entry {
            Entry::Item { title, .. } => {
                // A single one would mark a letter on other systems.
                let title = title.replace('&', "&&");
                menu.append(&MenuItem::with_id(index.to_string(), title, true, None))?;
            }
            Entry::Separator => menu.append(&PredefinedMenuItem::separator())?,
        }
    }
    Ok(menu)
}

/// Draws it with the two pixels per point that most displays have. It has to be as high as the menu
/// bar, 22 points, as it is stretched to that. The margin that other apps leave is part of it.
fn picture(svg: &[u8], cx: &App) -> anyhow::Result<Icon> {
    let drawn = cx.svg_renderer().render_single_frame(svg, 1.)?;
    let size = drawn.size(0);
    // Black has the same bytes in whatever order the colors are.
    let pixels = drawn.as_bytes(0).unwrap_or_default().to_vec();
    Ok(Icon::from_rgba(pixels, size.width.0.cast_unsigned(), size.height.0.cast_unsigned())?)
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;

    #[test]
    fn a_recording_can_be_stopped_from_the_menu_bar() {
        let titles = |recorded: &[NoteFolder]| -> Vec<String> {
            let title = |entry| match entry {
                Entry::Item { title, .. } => Some(title),
                Entry::Separator => None,
            };
            entries(recorded).into_iter().filter_map(title).collect()
        };
        let usual = ["Open Simbi", "New Note", "New Recording", "Settings…", "Quit Simbi"];
        assert_eq!(titles(&[]), usual);
        let recording = titles(&[NoteFolder::new("/notes/Standup")]);
        assert_eq!(recording[..2], ["Stop Recording “Standup”", "Show “Standup”"]);
        assert_eq!(recording[2..], usual);
    }

    #[test]
    fn a_long_name_is_cut_between_two_characters() {
        let name = "ä".repeat(LONGEST_NAME);
        assert_eq!(short_name(&NoteFolder::new(format!("/notes/{name}"))), name);
        assert_eq!(short_name(&NoteFolder::new(format!("/notes/{name}ä"))), format!("{name}…"));
    }

    #[gpui_kit::test]
    fn the_pictures_are_black_and_sharp_on_a_retina_display(cx: &mut TestAppContext) {
        cx.update(|cx| {
            for svg in [IDLE, RECORDING] {
                let drawn = cx.svg_renderer().render_single_frame(svg, 1.).unwrap();
                assert_eq!((drawn.size(0).width.0, drawn.size(0).height.0), (44, 44));
                let pixels = drawn.as_bytes(0).unwrap();
                assert!(pixels.chunks(4).all(|pixel| pixel[..3] == [0, 0, 0]), "the Mac colors it");
                assert!(pixels.chunks(4).any(|pixel| pixel[3] == 255));
            }
        });
    }
}
