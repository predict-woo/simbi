//! Simbi's windows. What they show and start is in the other crates.

mod app;
mod codex;
mod disk;
mod documents;
mod follow;
mod jobs;
mod library;
mod meetings;
mod menus;
mod note;
mod settings;
mod sound;
#[cfg(test)]
mod testing;
mod theme;
mod transcript;
mod tray;
mod ui;
mod updates;
mod windows;
mod writing;

use std::time::Duration;

use gpui_kit::App;
use simbi_core::{Flags, Home, is_released_app, logging, onboarding};
use tokio::runtime::{Handle, Runtime};
use tokio::time::timeout;

use app::{Foundation, Simbi};
use documents::Documents;
use library::Library;

/// How long quitting may take.
const PATIENCE: Duration = Duration::from_secs(10);

/// Brings edits and running recordings to disk. The app is gone right after this.
fn finish_everything(cx: &mut App) {
    Documents::close_all(cx);
    // Quitting during the setup leaves nothing to finish.
    let Some(simbi) = cx.try_global::<Simbi>() else { return };
    let finished = simbi.library.clone().update(cx, Library::finish);
    // Whatever is missing then is recovered with the next launch.
    if Handle::current().block_on(async { timeout(PATIENCE, finished).await }).is_err() {
        tracing::error!("a note took too long to let go of");
    }
}

fn main() -> anyhow::Result<()> {
    let log = logging::default_file();
    logging::init(&if is_released_app() { log } else { log.with_file_name("Simbi Debug.log") });
    // Codex, the network and recordings run on it. The main thread stays in it, so that
    // everything it starts finds its way there.
    let runtime = Runtime::new()?;
    let _entered = runtime.enter();

    let app = gpui_kit::application().with_assets(writing::Assets);
    app.on_reopen(windows::show_first);
    app.run(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        writing::init(cx);
        library::init(cx);
        menus::init(cx);
        windows::init(cx);
        let (defaults, flags) = (app::defaults(), Flags::from_env());
        let wants_setup =
            onboarding::is_needed(&defaults) || flags.preview.as_ref().is_some_and(|preview| preview.onboarding);
        let foundation = Foundation::lay(defaults, flags, cx);
        if wants_setup {
            windows::show_setup(cx);
        } else {
            let home = Home::chosen(&foundation.defaults);
            windows::start(foundation, home, cx);
        }

        cx.on_app_quit(|cx| {
            finish_everything(cx);
            async {}
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}
