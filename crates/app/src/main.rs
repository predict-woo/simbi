//! Simbi's windows. What they show and start is in the other crates.

mod app;
mod codex;
mod disk;
mod documents;
mod follow;
mod jobs;
mod library;
mod menus;
mod note;
mod settings;
mod sound;
#[cfg(test)]
mod testing;
mod theme;
mod transcript;
mod ui;
mod updates;
mod windows;

use std::time::Duration;

use gpui_kit::App;
use gpui_kit::assets::AllAssets;
use simbi_core::{Flags, Home, logging, onboarding};
use tokio::runtime::{Handle, Runtime};
use tokio::time::timeout;

use app::{Foundation, Simbi};
use documents::Documents;

/// How long quitting may take.
const PATIENCE: Duration = Duration::from_secs(10);

/// Brings edits and running recordings to disk. The app is gone right after this.
fn finish_everything(cx: &mut App) {
    Documents::save_all(cx);
    // Quitting during the setup leaves nothing to finish.
    let Some(simbi) = cx.try_global::<Simbi>() else { return };
    let recordings = simbi.jobs.clone().update(cx, |jobs, cx| jobs.stop_recordings(cx));
    // Whatever is missing then is recovered with the next launch.
    if Handle::current().block_on(async { timeout(PATIENCE, recordings).await }).is_err() {
        tracing::error!("a recording took too long to stop");
    }
}

fn main() -> anyhow::Result<()> {
    let log = logging::default_file();
    // A development build leaves the installed app's log alone.
    logging::init(&if cfg!(debug_assertions) { log.with_file_name("Simbi Debug.log") } else { log });
    // Codex, the network and recordings run on it. The main thread stays in it, so that
    // everything it starts finds its way there.
    let runtime = Runtime::new()?;
    let _entered = runtime.enter();

    let app = gpui_kit::application().with_assets(AllAssets);
    app.on_reopen(windows::show_first);
    app.run(|cx| {
        gpui_kit::init(cx);
        simbi_editor::init(cx);
        theme::init(cx);
        library::init(cx);
        menus::init(cx);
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
