//! Servers that outlive the Simbi that started them.
//!
//! A server doesn't notice when Simbi is gone. It would keep every thread it has loaded
//! open for writing, and the next Simbi couldn't resume them ("already has an active
//! writer"). So Simbi ends its servers when it quits, and before it starts one it ends
//! those that a crash left behind.

use std::path::PathBuf;
use std::process::{self, Command, Stdio};
use std::sync::OnceLock;

use rustix::process::{Pid, Signal, kill_process};

use super::process::ARGUMENTS;
use crate::Installation;

/// The parent of every process whose own parent has ended.
const LAUNCHD: u32 = 1;

/// Ends the servers of earlier Simbis that crashed or were killed. Blocks for a moment.
pub fn end_orphans(installation: &Installation) {
    end_servers(installation, &[LAUNCHD]);
}

/// Has all servers end when Simbi quits, this one's and any orphans.
pub fn end_servers_at_exit(installation: &Installation) {
    static INSTALLATION: OnceLock<Installation> = OnceLock::new();

    extern "C" fn end_all() {
        if let Some(installation) = INSTALLATION.get() {
            end_servers(installation, &[LAUNCHD, process::id()]);
        }
    }

    if INSTALLATION.set(installation.clone()).is_ok() {
        // SAFETY: `end_all` has the required signature, stays valid for as long as the
        // process runs, and only uses a static that is never dropped.
        let result = unsafe { libc::atexit(end_all) };
        if result != 0 {
            tracing::warn!("the Codex server will keep running after Simbi quits");
        }
    }
}

fn end_servers(installation: &Installation, parents: &[u32]) {
    let listing = Command::new("/bin/ps").args(["-axww", "-o", "pid=,ppid=,args="]).stderr(Stdio::null()).output();
    let listing = match listing {
        Ok(output) => String::from_utf8_lossy(&output.stdout).into_owned(),
        Err(error) => {
            tracing::warn!("leftover Codex servers can't be looked for: {error}");
            return;
        }
    };
    for server in servers(&listing, &installation.binary_places(), parents) {
        // It may have ended by itself in the meantime.
        _ = kill_process(server, Signal::TERM);
    }
}

/// The processes in `listing` that were started exactly as we start a server, and by
/// one of `parents`.
fn servers(listing: &str, binaries: &[PathBuf], parents: &[u32]) -> Vec<Pid> {
    let commands: Vec<String> =
        binaries.iter().map(|binary| format!("{} {}", binary.display(), ARGUMENTS.join(" "))).collect();
    let server = |line: &str| {
        let (id, rest) = line.trim().split_once(' ')?;
        let (parent, command) = rest.trim_start().split_once(' ')?;
        let is_ours = parents.contains(&parent.parse().ok()?) && commands.iter().any(|ours| ours == command.trim());
        is_ours.then(|| Pid::from_raw(id.parse().ok()?)).flatten()
    };
    listing.lines().filter_map(server).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "/Applications/ChatGPT.app";

    fn servers_in(listing: &str, parents: &[u32]) -> Vec<i32> {
        let binaries = Installation::new(APP, "/Users/someone/.codex").binary_places();
        servers(listing, &binaries, parents).into_iter().map(|id| id.as_raw_nonzero().get()).collect()
    }

    #[test]
    fn only_servers_that_simbi_started_and_left_behind_are_orphans() {
        let codex = format!("{APP}/Contents/Resources/codex");
        let nested = format!("{APP}/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex");
        let listing = format!(
            "  3430     1 {codex} app-server --listen ws://127.0.0.1:0
             29313 28245 {codex} app-server --listen ws://127.0.0.1:0
             94455 94314 {codex} -c features.code_mode_host=true app-server --analytics-default-enabled
             94461     1 {nested} app-server --listen ws://127.0.0.1:0
               123     1 /usr/bin/tail -f /var/log/system.log
               124     1 /opt/homebrew/bin/codex app-server --listen ws://127.0.0.1:0"
        );
        assert_eq!(servers_in(&listing, &[LAUNCHD]), [3430, 94461]);
        assert_eq!(servers_in(&listing, &[LAUNCHD, 28245]), [3430, 29313, 94461], "at exit, its own as well");
    }

    #[test]
    fn a_server_that_someone_started_by_hand_is_not_ours() {
        let listing = format!("  77     1 {APP}/Contents/Resources/codex app-server --listen ws://127.0.0.1:5555");
        assert!(servers_in(&listing, &[LAUNCHD]).is_empty());
    }

    #[test]
    fn lines_that_make_no_sense_are_skipped() {
        let listing =
            format!("garbage\n\n12 not-a-pid {APP}/Contents/Resources/codex app-server --listen ws://127.0.0.1:0");
        assert!(servers_in(&listing, &[LAUNCHD]).is_empty());
    }
}
