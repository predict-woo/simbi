//! A whole app without windows, a real notes folder or Codex.

use std::fs;
use std::path::PathBuf;

use gpui_kit::{AppContext as _, TestAppContext};
use simbi_codex::Installation;
use simbi_codex::testing::FakeServer;
use simbi_core::{Changes, CodexPreview, Defaults, Flags, Home, NoteFolder};
use tempfile::TempDir;
use tokio::runtime::{self, Runtime};

use crate::app::Simbi;
use crate::codex::Codex;

/// The app with an empty notes folder, connected to a Codex that does what the test says.
///
/// Changes on disk are noticed when the test calls [`TestApp::disk_changed`], not by themselves.
pub struct TestApp {
    pub simbi: Simbi,
    pub server: FakeServer,
    runtime: Runtime,
    _folder: TempDir,
}

impl TestApp {
    pub fn start(cx: &mut TestAppContext) -> Self {
        let runtime = runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let home = Home::new(folder.path().canonicalize().unwrap());
        let entered = runtime.enter();
        let (server, fake) = FakeServer::start();
        let simbi = cx.update(|cx| {
            gpui_kit::init(cx);
            let installation = Installation::new(folder.path().join("ChatGPT.app"), folder.path().join(".codex"));
            let connected = Some(CodexPreview::Connected);
            let codex = cx.new(|cx| Codex::with_server(installation, server, home.clone(), connected, cx));
            let simbi = Simbi::new(Defaults::standard(), Flags::default(), home, codex, cx);
            simbi.library.update(cx, |library, cx| library.load(cx));
            simbi
        });
        drop(entered);
        let app = Self { simbi, server: fake, runtime, _folder: folder };
        app.settle(cx);
        app
    }

    /// Lets everything happen that can happen without time passing.
    pub fn settle(&self, cx: &mut TestAppContext) {
        let _entered = self.runtime.enter();
        // Codex is on one side and the app on the other, and each may wait for the other.
        for _ in 0..8 {
            cx.run_until_parked();
            self.runtime.block_on(async {
                for _ in 0..16 {
                    tokio::task::yield_now().await;
                }
            });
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
