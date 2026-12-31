//! Simbi's windows. What they show and start is in the other crates.

mod app;
mod codex;
mod disk;
mod documents;
mod jobs;
mod library;
mod menus;
mod note;
mod settings;
#[cfg(test)]
mod testing;
mod theme;
mod transcript;
mod ui;
mod window;

use gpui_kit::assets::AllAssets;
use simbi_core::{Defaults, Flags, logging};
use tokio::runtime::Runtime;

use app::Simbi;
use documents::Documents;

fn main() -> anyhow::Result<()> {
    let log = logging::default_file();
    // A development build leaves the installed app's log alone.
    logging::init(&if cfg!(debug_assertions) { log.with_file_name("Simbi Debug.log") } else { log });
    // Codex, the network and recordings run on it. The main thread stays in it, so that
    // everything it starts finds its way there.
    let runtime = Runtime::new()?;
    let _entered = runtime.enter();

    let app = gpui_kit::application().with_assets(AllAssets);
    app.on_reopen(window::show);
    app.run(|cx| {
        gpui_kit::init(cx);
        simbi_editor::init(cx);
        theme::init(cx);
        library::init(cx);
        menus::init(cx);
        Simbi::start(Defaults::standard(), Flags::from_env(), cx);

        cx.on_app_quit(|cx| {
            Documents::save_all(cx);
            async {}
        })
        .detach();
        window::show(cx);
        cx.activate(true);
    });
    Ok(())
}
