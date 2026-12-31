use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use std::{env, process};

use rustix::process::{Pid, Signal, kill_process};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStderr, Command};
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::AppServerError;

/// It listens on a local websocket rather than on its standard input, so that viewer
/// terminals can connect to it too. Port 0 lets the system pick a free one.
pub const ARGUMENTS: [&str; 3] = ["app-server", "--listen", "ws://127.0.0.1:0"];

/// How long the server has to say where it listens.
pub const STARTUP_LIMIT: Duration = Duration::from_secs(10);

/// How long a server has to end by itself. While a turn is running it waits for that instead,
/// and would go on working and writing without us.
pub const GRACE: Duration = Duration::from_secs(1);

/// A running `codex app-server`, which ends when this is dropped. If Simbi itself ends
/// without dropping it, see [`super::orphans`].
#[derive(Debug)]
pub struct ServerProcess {
    /// Until this is dropped.
    child: Option<Child>,
}

impl ServerProcess {
    /// Returns the server and its address.
    pub async fn start(binary: &Path, codex_home: &Path) -> Result<(Self, String), AppServerError> {
        let mut child = Command::new(binary)
            .args(ARGUMENTS)
            .env("CODEX_HOME", codex_home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| AppServerError::NotStarted(error.to_string()))?;
        let stderr = child.stderr.take().expect("it was just asked for");
        let server = Self { child: Some(child) };

        let (found, address) = oneshot::channel();
        tokio::spawn(read_log(stderr, found));
        match timeout(STARTUP_LIMIT, address).await {
            Ok(Ok(address)) => Ok((server, address)),
            Ok(Err(_)) => Err(AppServerError::NotStarted("it quit right away".into())),
            Err(_) => Err(AppServerError::NotStarted("it didn't say where it listens".into())),
        }
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        // There is no id once the process has ended and another may have it.
        let id = child.id().and_then(|id| Pid::from_raw(id.cast_signed()));
        if let Some(id) = id
            && let Err(error) = kill_process(id, Signal::TERM)
        {
            tracing::warn!("ending the Codex server failed: {error}");
        }
        // It is killed when `child` is dropped, which is at once if the runtime shuts down.
        tokio::spawn(async move { timeout(GRACE, child.wait()).await });
    }
}

/// Keeps what the server prints in a file in the temporary folder, for finding out what
/// went wrong, and picks its address out of it. It has to be read for as long as the
/// server runs, or the server would get stuck printing.
async fn read_log(stderr: ChildStderr, found: oneshot::Sender<String>) {
    let mut log = File::create(env::temp_dir().join(format!("simbi-app-server-{}.log", process::id()))).ok();
    let mut found = Some(found);
    let mut stderr = BufReader::new(stderr);
    let mut line = Vec::new();
    while stderr.read_until(b'\n', &mut line).await.is_ok_and(|length| length > 0) {
        if let Some(log) = &mut log {
            // The log is a convenience. The server doesn't stop for it.
            _ = log.write_all(&line);
        }
        if let Some(address) = listen_address(&String::from_utf8_lossy(&line))
            && let Some(found) = found.take()
        {
            _ = found.send(address.to_owned());
        }
        line.clear();
    }
}

/// The address in the line `  listening on: ws://127.0.0.1:51859`.
fn listen_address(line: &str) -> Option<&str> {
    let (_, address) = line.split_once("listening on:")?;
    let address = address.trim();
    let port = address.strip_prefix("ws://127.0.0.1:")?;
    port.parse::<u16>().is_ok().then_some(address)
}

#[cfg(test)]
mod tests {
    use rustix::process::test_kill_process;

    use super::*;
    use crate::testing::TemporaryInstallation;

    #[tokio::test]
    async fn a_server_that_waits_for_its_turn_to_end_is_killed() {
        let installation = TemporaryInstallation::empty();
        installation.install("trap '' TERM; echo 'listening on: ws://127.0.0.1:1' >&2; exec sleep 60");
        let binary = installation.binary().unwrap();
        let (server, _) = ServerProcess::start(&binary, installation.codex_home()).await.unwrap();
        let id = Pid::from_raw(server.child.as_ref().unwrap().id().unwrap().cast_signed()).unwrap();
        tokio::time::pause();
        drop(server);
        while test_kill_process(id).is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn the_address_is_in_the_line_that_says_listening() {
        assert_eq!(listen_address("  listening on: ws://127.0.0.1:51859\n"), Some("ws://127.0.0.1:51859"));
        for line in [
            "codex app-server (WebSockets)",
            "  readyz: http://127.0.0.1:51859/readyz",
            "  listening on: unix:///tmp/s.sock",
            "",
        ] {
            assert_eq!(listen_address(line), None, "{line}");
        }
    }
}
