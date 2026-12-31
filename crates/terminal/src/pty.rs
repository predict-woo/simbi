//! The program and the pseudo-terminal it runs in.
//!
//! One thread reads the program's output and collects its exit status, another writes its input. Neither can block the
//! caller: output waits in a bounded queue, so a program that prints faster than the terminal reads is slowed down as it
//! would be anywhere else, and input waits in an unbounded one, so a paste into a busy program returns at once.

use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    os::fd::{BorrowedFd, OwnedFd},
    sync::mpsc,
    thread,
    time::Duration,
};

use async_channel::{Receiver, Sender};
use portable_pty::{Child, MasterPty, PtySize, native_pty_system};
use rustix::process::{Pid, Signal, kill_process_group};

use crate::{Error, launch::Launch, metrics::GridSize};

/// Output chunks that may wait to be read. A chunk is at most [`CHUNK_BYTES`], and usually about a kilobyte.
const QUEUED_CHUNKS: usize = 64;
const CHUNK_BYTES: usize = 16 * 1024;

/// How long a program has to end by itself once its terminal is gone.
const HANGUP_GRACE: Duration = Duration::from_secs(2);

/// How a terminal's program ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExitStatus {
    Code(u32),
    /// The program was ended by a signal, given by its description, such as "Hangup: 1".
    Signal(String),
    /// The program is gone, but the system did not say how it ended.
    Unknown,
}

impl ExitStatus {
    pub fn success(&self) -> bool {
        *self == Self::Code(0)
    }
}

impl From<portable_pty::ExitStatus> for ExitStatus {
    fn from(status: portable_pty::ExitStatus) -> Self {
        match status.signal() {
            Some(signal) => Self::Signal(signal.to_owned()),
            None => Self::Code(status.exit_code()),
        }
    }
}

pub(crate) enum PtyEvent {
    Output(Vec<u8>),
    /// The last event: all output came before it.
    Exited(ExitStatus),
}

/// A running program. Dropping it hangs up on the program, as closing any terminal does.
pub(crate) struct Pty {
    master: Box<dyn MasterPty + Send>,
    input: Sender<Vec<u8>>,
    process_group: Option<Pid>,
    /// Disconnected once the program has ended and its process id may belong to something else.
    running: mpsc::Receiver<()>,
}

impl Pty {
    pub fn spawn(launch: &Launch, size: GridSize) -> Result<(Self, Receiver<PtyEvent>), Error> {
        let command = launch.command_builder()?;
        let pair = native_pty_system().openpty(size.into()).map_err(|error| Error::Pty(error.into()))?;
        let reader = duplicate(pair.master.as_ref())?;
        let writer = duplicate(pair.master.as_ref())?;
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| Error::Spawn { program: launch.name(), source: error.into() })?;
        // The program leads its own session, so its id is also the id of its process group.
        let process_group = child.process_id().and_then(|id| Pid::from_raw(id.try_into().ok()?));

        let (events, received) = async_channel::bounded(QUEUED_CHUNKS);
        let (input, pending_input) = async_channel::unbounded();
        let (ended, running) = mpsc::channel();
        start_thread("terminal output", move || {
            read_output(reader, &events);
            let status = reap(child);
            drop(ended);
            // Nobody is left to tell when the terminal went first.
            _ = events.send_blocking(PtyEvent::Exited(status));
        })?;
        start_thread("terminal input", move || write_input(writer, &pending_input))?;
        Ok((Self { master: pair.master, input, process_group, running }, received))
    }

    pub fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            // The writer is gone once the program has ended, and then there is nobody to read this.
            _ = self.input.try_send(bytes);
        }
    }

    pub fn resize(&self, size: GridSize) {
        if let Err(error) = self.master.resize(size.into()) {
            tracing::warn!("the terminal's program was not told its new size: {error:#}");
        }
    }

    fn has_ended(&self) -> bool {
        self.running.try_recv() == Err(mpsc::TryRecvError::Disconnected)
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if self.has_ended() {
            return;
        }
        // With job control the program in the foreground has a process group of its own.
        let foreground = self.master.process_group_leader().and_then(Pid::from_raw);
        let mut groups: Vec<Pid> = self.process_group.into_iter().chain(foreground).collect();
        groups.dedup();
        signal(&groups, Signal::HUP);

        let (_, disconnected) = mpsc::channel();
        let running = std::mem::replace(&mut self.running, disconnected);
        let reaped = start_thread("terminal hangup", move || {
            if running.recv_timeout(HANGUP_GRACE) == Err(mpsc::RecvTimeoutError::Timeout) {
                signal(&groups, Signal::KILL);
            }
        });
        if let Err(error) = reaped {
            tracing::warn!("a program that ignores its terminal closing will keep running: {error}");
        }
    }
}

fn signal(groups: &[Pid], signal: Signal) {
    for group in groups {
        // The group may have ended in the meantime, which is what the signal is for.
        _ = kill_process_group(*group, signal);
    }
}

fn start_thread(name: &str, body: impl FnOnce() + Send + 'static) -> Result<(), Error> {
    thread::Builder::new().name(name.to_owned()).spawn(body).map(drop).map_err(|error| Error::Pty(error.into()))
}

/// The writer `portable-pty` offers types a newline and an end-of-file into the terminal when it is dropped, which would
/// answer whatever prompt the program is showing. A plain file does not.
fn duplicate(master: &dyn MasterPty) -> Result<File, Error> {
    let descriptor = master.as_raw_fd().ok_or_else(|| Error::Pty("the pseudo-terminal has no descriptor".into()))?;
    // SAFETY: `master` owns the descriptor and outlives this borrow, which ends with the duplicate.
    let borrowed = unsafe { BorrowedFd::borrow_raw(descriptor) };
    let owned: OwnedFd = borrowed.try_clone_to_owned().map_err(|error| Error::Pty(error.into()))?;
    Ok(owned.into())
}

/// Forwards output until the program and everything it started have let go of the terminal, or the terminal is dropped.
fn read_output(mut reader: File, events: &Sender<PtyEvent>) {
    let mut chunk = vec![0; CHUNK_BYTES];
    loop {
        match reader.read(&mut chunk) {
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            // Which of the two reports that the program let go of the terminal depends on the system.
            Ok(0) | Err(_) => return,
            Ok(length) => {
                if events.send_blocking(PtyEvent::Output(chunk[..length].to_vec())).is_err() {
                    return;
                }
            }
        }
    }
}

fn reap(mut child: Box<dyn Child + Send + Sync>) -> ExitStatus {
    child.wait().map_or_else(
        |error| {
            tracing::warn!("the exit status of a terminal's program is lost: {error}");
            ExitStatus::Unknown
        },
        Into::into,
    )
}

fn write_input(mut writer: File, input: &Receiver<Vec<u8>>) {
    while let Ok(bytes) = input.recv_blocking() {
        if let Err(error) = writer.write_all(&bytes) {
            tracing::debug!("the terminal's program no longer reads its input: {error}");
            return;
        }
    }
}

impl From<GridSize> for PtySize {
    fn from(size: GridSize) -> Self {
        let pixels = |cells: u16, cell: u32| u16::try_from(u32::from(cells) * cell).unwrap_or(u16::MAX);
        Self {
            rows: size.rows,
            cols: size.columns,
            pixel_width: pixels(size.columns, size.cell_width),
            pixel_height: pixels(size.rows, size.cell_height),
        }
    }
}

#[cfg(test)]
mod tests;
