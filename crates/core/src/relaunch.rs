use std::io;
use std::path::Path;
use std::process::{self, Command};

/// Waits for the process `$1` to end, then opens the app `$0`.
const SCRIPT: &str = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec /usr/bin/open "$0""#;

/// Starts the app bundle at `bundle` again as soon as this process is gone, however
/// long quitting takes. Until then `open` would only bring this one to the front.
///
/// Quit after this has worked, and stay open if it fails: nothing would come back.
pub fn relaunch_after_quit(bundle: &Path) -> io::Result<()> {
    // The path is an argument, not part of the script, so it needs no quoting.
    Command::new("/bin/sh").args(["-c", SCRIPT]).arg(bundle).arg(process::id().to_string()).spawn()?;
    Ok(())
}
