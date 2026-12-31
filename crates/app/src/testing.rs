//! A whole app without windows, a real notes folder or Codex.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AppContext as _, TestAppContext};
use simbi_audio::{Clip, ClipDevices, Pace};
use simbi_codex::testing::FakeServer;
use simbi_codex::{Installation, TranscriptionClient};
use simbi_core::{Changes, CodexPreview, Defaults, Flags, Home, NoteFolder};
use simbi_recording::models::{ModelStore, SpeechModels};
use tempfile::TempDir;
use tokio::runtime::{self, EnterGuard, Runtime};

use crate::app::{Foundation, Simbi};
use crate::codex::Codex;
use crate::sound::{Input, Microphones, Sound};

/// The app with an empty notes folder, connected to a Codex that does what the test says.
///
/// Changes on disk are noticed when the test calls [`TestApp::disk_changed`], not by themselves.
pub struct TestApp {
    pub simbi: Simbi,
    pub server: FakeServer,
    runtime: &'static Runtime,
    _entered: EnterGuard<'static>,
    _folder: TempDir,
}

impl TestApp {
    pub fn start(cx: &mut TestAppContext) -> Self {
        let runtime = runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap();
        // Tests act on the main thread, which is on the runtime for good, as in the app.
        let runtime: &'static Runtime = Box::leak(Box::new(runtime));
        let entered = runtime.enter();
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path().canonicalize().unwrap());
        let (server, fake) = FakeServer::start();
        let simbi = cx.update(|cx| {
            gpui_kit::init(cx);
            let installation = Installation::new(folder.path().join("ChatGPT.app"), folder.path().join(".codex"));
            let models = SpeechModels::new(ModelStore::new(folder.path().join("Models")));
            let transcriber = TranscriptionClient::new(installation.clone(), server.clone());
            // Nothing that a test does may listen to the Mac or play on it.
            let silence = || Some(Clip::new([0.; 1]));
            let devices = ClipDevices { microphone: silence(), system_audio: silence(), pace: Pace::RealTime };
            let (microphones, input) = (cx.new(|_| Microphones::default()), Input::Devices(Arc::new(devices)));
            let sound = Sound::new(models, microphones, input, true, transcriber);
            let connected = Some(CodexPreview::Connected);
            let codex = cx.new(|cx| Codex::with_server(installation, server, connected, cx));
            let defaults = Defaults::suite(folder.path().join("defaults").to_str().unwrap()).unwrap();
            let foundation =
                Foundation { flags: Flags { no_sparkle: true, ..Flags::default() }, defaults, codex, sound };
            cx.set_global(foundation.clone());
            let simbi = Simbi::new(foundation, home, cx);
            simbi.library.update(cx, |library, cx| library.load(cx));
            simbi
        });
        let app = Self { simbi, server: fake, runtime, _entered: entered, _folder: folder };
        app.settle(cx);
        app
    }

    /// Lets everything happen that can happen right away.
    pub fn settle(&self, cx: &mut TestAppContext) {
        // Tokio is on one side and the app on the other, and each may wait for the other.
        for _ in 0..8 {
            cx.run_until_parked();
            // The clock only moves once nothing is left to do, on other threads too.
            self.runtime.block_on(tokio::time::sleep(Duration::from_millis(1)));
        }
        cx.run_until_parked();
    }

    /// Notices what the test changed in the notes folder.
    pub fn disk_changed(&self, cx: &mut TestAppContext) {
        self.simbi.disk.update(cx, |_, cx| cx.emit(Changes::Everything));
        self.settle(cx);
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.simbi.home.root().join(path)
    }

    /// Creates notes at these paths in the notes folder.
    pub fn add_notes(&self, paths: &[&str], cx: &mut TestAppContext) {
        for path in paths {
            let path = self.path(path);
            fs::create_dir_all(&path).unwrap();
            fs::write(NoteFolder::new(&path).note_file(), "").unwrap();
        }
        self.disk_changed(cx);
    }

    pub fn add_note(&self, path: &str, cx: &mut TestAppContext) -> NoteFolder {
        self.add_notes(&[path], cx);
        NoteFolder::new(self.path(path))
    }
}
