//! What the whole app shares, whatever windows are open.

use gpui_kit::{App, AppContext as _, Entity, Global};
use simbi_codex::Installation;
use simbi_core::{Defaults, Flags, Home};

use crate::codex::Codex;
use crate::disk::Disk;
use crate::jobs::{JobContext, Jobs};
use crate::library::Library;
use crate::settings::SettingsStore;

/// One of each thing that outlives the windows.
#[derive(Clone)]
pub struct Simbi {
    pub flags: Flags,
    pub defaults: Defaults,
    /// The notes folder. Another one takes effect with the next launch.
    pub home: Home,
    pub disk: Entity<Disk>,
    pub settings: Entity<SettingsStore>,
    pub codex: Entity<Codex>,
    pub jobs: Entity<Jobs>,
    pub library: Entity<Library>,
}

impl Global for Simbi {}

impl Simbi {
    /// Starts everything, and opens the notes folder.
    pub fn start(defaults: Defaults, flags: Flags, cx: &mut App) {
        let home = Home::chosen(&defaults);
        let codex_preview = flags.preview.as_ref().and_then(|preview| preview.codex);
        let codex = cx.new(|cx| Codex::new(Installation::standard(), home.clone(), codex_preview, cx));
        Self::new(defaults, flags, home, codex, cx).open_home(cx);
    }

    /// Makes one of everything and puts it where [`Simbi::global`] finds it.
    pub fn new(defaults: Defaults, flags: Flags, home: Home, codex: Entity<Codex>, cx: &mut App) -> Self {
        let disk = cx.new(|_| Disk::default());
        let settings = cx.new(|cx| SettingsStore::new(home.clone(), &disk, cx));
        let context = JobContext { codex: codex.clone(), settings: settings.clone(), disk: disk.clone() };
        let jobs = cx.new(|_| Jobs::new(context));
        let library = cx.new(|cx| Library::new(home.clone(), &disk, jobs.clone(), cx));
        let simbi = Self { flags, defaults, home, disk, settings, codex, jobs, library };
        cx.set_global(simbi.clone());
        simbi
    }

    /// Opens the notes folder and follows it from there. Can be called again when it was
    /// unavailable.
    pub fn open_home(&self, cx: &mut App) {
        self.library.update(cx, Library::load);
        self.disk.update(cx, |disk, cx| disk.watch(self.home.root(), cx));
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }
}
