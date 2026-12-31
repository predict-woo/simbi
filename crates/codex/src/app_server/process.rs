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
const STARTUP_LIMIT: Duration = Duration::from_secs(10);

/// A running `codex app-server`, which ends when this is dropped. If Simbi itself ends
/// without dropping it, see [`super::orphans`].
#[derive(Debug)]
pub struct ServerProcess(Child);

impl ServerProcess {
    /// Returns the server and its address.
    pub async fn start(binary: &Path, codex_home: &Path) -> Result<(Self, String), AppServerError> {
        let mut child = Command::new(binary)
            .args(ARGUMENTS)
            .env("CODEX_HOME", codex_home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| AppServerError::NotStarted(error.to_string()))?;
        let stderr = child.stderr.take().expect("it was just asked for");
        let server = Self(child);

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
        // There is no id once the process has ended and another may have it.
        let id = self.0.id().and_then(|id| Pid::from_raw(id.cast_signed()));
        if let Some(id) = id
            && let Err(error) = kill_process(id, Signal::TERM)
        {
            tracing::warn!("ending the Codex server failed: {error}");
        }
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
    use super::*;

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
