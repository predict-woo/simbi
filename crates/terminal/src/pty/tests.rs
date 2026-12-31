use std::time::Instant;

use rustix::process::test_kill_process_group;

use super::*;

const SIZE: GridSize = GridSize { columns: 80, rows: 24, cell_width: 8, cell_height: 16 };

fn spawn(script: &str) -> (Pty, Receiver<PtyEvent>) {
    Pty::spawn(&Launch::program("/bin/sh", ["-c", script]), SIZE).unwrap()
}

/// Reads until the output contains `expected`.
fn read_until(events: &Receiver<PtyEvent>, expected: &str) -> String {
    let mut output = String::new();
    while !output.contains(expected) {
        match events.recv_blocking().unwrap() {
            PtyEvent::Output(bytes) => output.push_str(&String::from_utf8_lossy(&bytes)),
            PtyEvent::Exited(status) => panic!("ended with {status:?} after {output:?}"),
        }
    }
    output
}

fn read_to_end(events: &Receiver<PtyEvent>) -> (String, ExitStatus) {
    let mut output = String::new();
    loop {
        match events.recv_blocking().unwrap() {
            PtyEvent::Output(bytes) => output.push_str(&String::from_utf8_lossy(&bytes)),
            PtyEvent::Exited(status) => return (output, status),
        }
    }
}

fn wait_until_gone(group: Pid, limit: Duration) {
    let start = Instant::now();
    while test_kill_process_group(group).is_ok() {
        assert!(start.elapsed() < limit, "the program is still running");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn output_arrives_before_the_exit_status() {
    let (_pty, events) = spawn("printf 'hello'; exit 3");
    assert_eq!(read_to_end(&events), ("hello".to_owned(), ExitStatus::Code(3)));
}

#[test]
fn a_program_ended_by_a_signal_says_so() {
    let (_pty, events) = spawn("kill -TERM $$");
    let (_, status) = read_to_end(&events);
    assert!(matches!(&status, ExitStatus::Signal(signal) if signal.contains("Terminated")), "{status:?}");
    assert!(!status.success());
}

#[test]
fn a_background_process_does_not_hold_up_the_exit_of_the_program() {
    let start = Instant::now();
    let (_pty, events) = spawn("(sleep 20 &) ; exit 0");
    assert_eq!(read_to_end(&events).1, ExitStatus::Code(0));
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn input_reaches_the_program_and_a_resize_is_seen_by_it() {
    let (pty, events) = spawn("stty -echo; echo ready; read line; echo \"got $line\"; stty size");
    read_until(&events, "ready");
    pty.resize(GridSize { columns: 100, rows: 30, ..SIZE });
    pty.write(b"text\n".to_vec());
    let (output, status) = read_to_end(&events);
    assert!(output.contains("got text\r\n30 100"), "{output:?}");
    assert!(status.success());
}

#[test]
fn a_program_that_cannot_be_started_is_an_error() {
    let error = Pty::spawn(&Launch::program("/no/such/program", ["x"]), SIZE).err().unwrap();
    assert!(matches!(error, Error::Spawn { program, .. } if program == "program"));
}

#[test]
fn dropping_the_terminal_ends_the_program_and_its_children() {
    let (pty, events) = spawn("sleep 100 & echo ready; wait");
    read_until(&events, "ready");
    let group = pty.process_group.unwrap();
    drop((pty, events));
    wait_until_gone(group, Duration::from_secs(1));
}

#[test]
fn a_program_that_ignores_the_hangup_is_killed_without_holding_up_the_caller() {
    let (pty, events) = spawn("trap '' HUP; echo ready; while :; do sleep 0.1; done");
    read_until(&events, "ready");
    let group = pty.process_group.unwrap();
    let start = Instant::now();
    drop((pty, events));
    assert!(start.elapsed() < Duration::from_millis(100));
    wait_until_gone(group, HANGUP_GRACE + Duration::from_secs(2));
}

#[test]
fn a_program_that_never_reads_or_never_stops_printing_does_not_block_the_terminal() {
    let start = Instant::now();
    let (deaf, deaf_events) = spawn("stty raw; sleep 100");
    deaf.write(vec![b'x'; 10_000_000]);
    let (loud, loud_events) = spawn("yes");
    read_until(&loud_events, "y");
    let groups = [deaf.process_group.unwrap(), loud.process_group.unwrap()];
    drop((deaf, deaf_events, loud, loud_events));
    assert!(start.elapsed() < Duration::from_secs(1));
    for group in groups {
        wait_until_gone(group, Duration::from_secs(1));
    }
}

#[test]
fn a_shell_line_runs_in_the_directory_and_environment_it_is_given() {
    let directory = std::env::temp_dir().canonicalize().unwrap();
    let launch = Launch::shell_line("pwd; echo \"$TERM $EXTRA\"").directory(&directory).env("EXTRA", "1");
    let (_pty, events) = Pty::spawn(&launch, SIZE).unwrap();
    let (output, _) = read_to_end(&events);
    assert!(output.contains(directory.to_str().unwrap()), "{output:?}");
    assert!(output.contains("xterm-256color 1"), "{output:?}");
}
