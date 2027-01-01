//! A whole app without windows, a real notes folder or Codex.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, VisualTestContext};
use serde_json::Value;
use simbi_audio::{Clip, ClipDevices, Pace, SAMPLE_RATE};
use simbi_codex::testing::FakeServer;
use simbi_codex::{Installation, TranscriptionError};
use simbi_core::{Changes, CodexPreview, Defaults, Flags, Home, NoteFolder};
use simbi_recording::models::SpeechModels;
use simbi_recording::transcription::Transcriber;
use tempfile::TempDir;
use tokio::runtime::{self, EnterGuard, Runtime};

use crate::app::{Foundation, Simbi};
use crate::codex::Codex;
use crate::library::{Failure, LibraryEvent};
use crate::sound::{Input, Microphones, Sound};
use crate::windows;

/// Hears the same in everything.
struct SaysHello;

impl Transcriber for SaysHello {
    async fn transcribe(&self, _: Vec<u8>) -> Result<String, TranscriptionError> {
        Ok("Hello".into())
    }
}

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
            windows::init(cx);
            let installation = Installation::new(folder.path().join("ChatGPT.app"), folder.path().join(".codex"));
            // Someone talks for the first four seconds of a recording. Nothing that a test does
            // may listen to the Mac or play on it.
            let models = SpeechModels::scripted(|frame| (frame < 50).then_some(0), |chunk| chunk < 15);
            let hour = Clip::new(vec![0.; 60 * 60 * SAMPLE_RATE as usize]);
            let devices =
                ClipDevices { microphone: Some(hour.clone()), system_audio: Some(hour), pace: Pace::RealTime };
            let (microphones, input) = (cx.new(|_| Microphones::default()), Input::Devices(Arc::new(devices)));
            let sound = Sound::new(models, microphones, input, true, SaysHello);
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

    /// Lets time pass for recordings, imports and uploads.
    pub fn wait(&self, time: Duration, cx: &mut TestAppContext) {
        // They open devices and read files on threads of their own.
        cx.executor().allow_parking();
        let step = Duration::from_millis(100);
        for _ in 0..time.as_millis() / step.as_millis() {
            cx.run_until_parked();
            self.runtime.block_on(tokio::time::sleep(step));
        }
        self.settle(cx);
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

    /// Everything that could not be done from here on.
    pub fn failures(&self, cx: &mut TestAppContext) -> Rc<RefCell<Vec<Failure>>> {
        let failures = Rc::<RefCell<Vec<_>>>::default();
        let log = failures.clone();
        cx.update(|cx| {
            cx.subscribe(&self.simbi.library, move |_, event, _| {
                if let LibraryEvent::Failed(failure) = event {
                    log.borrow_mut().push(failure.clone());
                }
            })
            .detach();
        });
        failures
    }

    /// Waits the way the app does when it quits: nothing happens on the main thread meanwhile.
    pub fn block_on<T>(&self, future: impl Future<Output = T>) -> T {
        self.runtime.block_on(future)
    }
}

/// What a screen reader finds in a window.
pub struct Spoken(Value);

impl Spoken {
    pub fn in_window(window: AnyWindowHandle, cx: &mut TestAppContext) -> Self {
        let mut window = VisualTestContext::from_window(window, cx);
        window.simulate_accessibility_activation();
        let tree = window.update(|window, _| window.debug_a11y_tree_json()).expect("a screen reader is listening");
        Self(serde_json::from_str(&tree).unwrap())
    }

    pub fn contains(&self, text: &str) -> bool {
        self.0.to_string().contains(text)
    }

    /// The value of the control called `label`.
    pub fn number(&self, label: &str) -> f64 {
        find(&self.0, label).and_then(|control| control["numeric_value"].as_f64()).expect("there is such a control")
    }

    pub fn is_selected(&self, label: &str) -> bool {
        find(&self.0, label).is_some_and(|item| item["selected"] == true)
    }

    /// The buttons that a screen reader cannot press. Disabled ones are among them.
    pub fn dead_buttons(&self) -> Vec<String> {
        let mut dead = Vec::new();
        collect_dead_buttons(&self.0, &mut dead);
        dead
    }
}

fn find<'a>(value: &'a Value, label: &str) -> Option<&'a Value> {
    match value {
        Value::Object(fields) if fields.get("label").is_some_and(|found| found == label) => Some(value),
        Value::Object(fields) => fields.values().find_map(|value| find(value, label)),
        Value::Array(values) => values.iter().find_map(|value| find(value, label)),
        _ => None,
    }
}

fn collect_dead_buttons(value: &Value, dead: &mut Vec<String>) {
    let can_be_pressed = value["on_action"].as_array().is_some_and(|actions| actions.contains(&"Click".into()));
    if value["role"] == "Button" && !can_be_pressed {
        dead.push(value["label"].as_str().unwrap_or("without a name").to_owned());
    }
    match value {
        Value::Array(values) => values.iter().for_each(|value| collect_dead_buttons(value, dead)),
        Value::Object(fields) => fields.values().for_each(|value| collect_dead_buttons(value, dead)),
        _ => {}
    }
}
