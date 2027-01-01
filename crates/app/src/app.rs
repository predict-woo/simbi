//! What the whole app shares, whatever windows are open.

use gpui_kit::{App, AppContext as _, Entity, Global};
use simbi_codex::{Installation, Jobs as Agents, TranscriptionClient};
use simbi_core::{Defaults, Flags, Home, is_released_app};
use simbi_recording::models::{ModelStore, SpeechModels};

use crate::codex::Codex;
use crate::disk::Disk;
use crate::jobs::{JobContext, Jobs};
use crate::library::Library;
use crate::meetings::Meetings;
use crate::settings::SettingsStore;
use crate::sound::{Input, Microphones, Sound};
use crate::updates::Updates;
use crate::{theme, writing};

/// What works before there is a notes folder. The setup of a new Simbi has to do with this.
#[derive(Clone)]
pub struct Foundation {
    pub flags: Flags,
    pub defaults: Defaults,
    pub codex: Entity<Codex>,
    pub sound: Sound,
}

impl Global for Foundation {}

impl Foundation {
    pub fn lay(defaults: Defaults, flags: Flags, cx: &mut App) -> Self {
        let installation = Installation::standard();
        let codex_preview = flags.preview.as_ref().and_then(|preview| preview.codex);
        let codex = cx.new(|cx| Codex::new(installation.clone(), codex_preview, cx));

        let models = SpeechModels::new(model_store());
        // Getting them can take minutes, which nobody should have to wait for after Record.
        models.warm_up();
        let transcriber = TranscriptionClient::new(installation, codex.read(cx).server().clone());
        let input = flags.capture_file.clone().map_or(Input::Mac, Input::File);
        let sound = Sound::new(models, cx.new(Microphones::watch), input, flags.mute, transcriber);

        let foundation = Self { flags, defaults, codex, sound };
        cx.set_global(foundation.clone());
        foundation
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }
}

/// One of each thing that works with the notes folder and outlives the windows.
#[derive(Clone)]
pub struct Simbi {
    pub defaults: Defaults,
    /// The notes folder. Another one takes effect with the next launch.
    pub home: Home,
    pub disk: Entity<Disk>,
    pub settings: Entity<SettingsStore>,
    pub codex: Entity<Codex>,
    pub sound: Sound,
    pub jobs: Entity<Jobs>,
    pub library: Entity<Library>,
    pub meetings: Entity<Meetings>,
    pub updates: Entity<Updates>,
}

impl Global for Simbi {}

impl Simbi {
    /// Makes one of everything and puts it where [`Simbi::global`] finds it. The folder isn't
    /// touched before [`Simbi::open_home`].
    pub fn new(foundation: Foundation, home: Home, cx: &mut App) -> Self {
        let Foundation { flags, defaults, codex, sound } = foundation;
        let disk = cx.new(|_| Disk::default());
        let settings = cx.new(|cx| SettingsStore::new(home.clone(), &disk, cx));
        theme::follow_settings(&settings, cx);
        writing::follow_settings(&settings, cx);
        let context = JobContext {
            agents: Agents::new(codex.read(cx).server().clone(), home.clone()),
            codex: codex.clone(),
            settings: settings.clone(),
            disk: disk.clone(),
            sound: sound.clone(),
        };
        let jobs = cx.new(|_| Jobs::new(context));
        let library = cx.new(|cx| Library::new(home.clone(), &disk, jobs.clone(), cx));
        let meetings = cx.new(|cx| Meetings::new(settings.clone(), jobs.clone(), cx));
        let updates = cx.new(|cx| Updates::new(defaults.clone(), &flags, &jobs, cx));
        let simbi = Self { defaults, home, disk, settings, codex, sound, jobs, library, meetings, updates };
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

/// What this Mac remembers.
pub fn defaults() -> Defaults {
    let separate = if is_released_app() { None } else { Defaults::suite("app.getsimbi.mac.debug") };
    // A copy that has this very name gets no suite, and needs none.
    separate.unwrap_or_else(Defaults::standard)
}

/// Where the speech models are.
fn model_store() -> ModelStore {
    if is_released_app() {
        ModelStore::standard()
    } else {
        ModelStore::new(std::env::home_dir().unwrap_or_default().join("Library/Application Support/Simbi Debug/Models"))
    }
}
