//! Runs a system program with a list of arguments, no input and a time limit. Nothing goes through
//! a shell.
use std::{
    io::Read,
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

/// At most this much of each output is kept; the rest is read and dropped.
const KEEP: u64 = 1024 * 1024;

#[derive(Debug)]
pub(crate) struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RunError {
    /// The program could not be started.
    Start,
    /// The program ran for longer than `limit` and was stopped.
    Timeout,
}

fn drain(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut kept = Vec::new();
        let _ = (&mut pipe).take(KEEP).read_to_end(&mut kept);
        // Keep reading, so that the program never blocks on a full pipe.
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        kept
    })
}

pub(crate) fn run(command: &mut Command, limit: Duration) -> Result<Output, RunError> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| RunError::Start)?;
    let stdout = child.stdout.take().map(drain);
    let stderr = child.stderr.take().map(drain);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < limit => thread::sleep(Duration::from_millis(15)),
            _ => break None,
        }
    };
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        // Output pipes close when the program ends. A program that left a child holding the
        // pipe open is not waited for.
        return Err(RunError::Timeout);
    };
    let take = |handle: Option<thread::JoinHandle<Vec<u8>>>| {
        handle.and_then(|h| h.join().ok()).unwrap_or_default()
    };
    Ok(Output {
        status,
        stdout: take(stdout),
        stderr: take(stderr),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn output_and_exit_status_are_returned() {
        let out = run(
            Command::new("sh").args(["-c", "echo out; echo err >&2; exit 3"]),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(out.stderr, b"err\n");
    }

    #[test]
    fn a_program_that_waits_for_input_gets_none() {
        // A licence prompt reads the answer from the input. Here it sees the end of it at once.
        let out = run(
            Command::new("sh").args(["-c", "read answer; echo got-${answer:-nothing}"]),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(out.stdout, b"got-nothing\n");
    }

    #[test]
    fn a_program_that_runs_too_long_is_stopped() {
        let started = Instant::now();
        let result = run(Command::new("sleep").arg("30"), Duration::from_millis(200));
        assert_eq!(result.err(), Some(RunError::Timeout));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_missing_program_is_reported() {
        let result = run(
            &mut Command::new("/nonexistent/program"),
            Duration::from_secs(1),
        );
        assert_eq!(result.err(), Some(RunError::Start));
    }

    #[test]
    fn a_lot_of_output_does_not_block_the_program() {
        let out = run(
            Command::new("sh").args(["-c", "head -c 3000000 /dev/zero; echo done >&2"]),
            Duration::from_secs(20),
        )
        .unwrap();
        assert_eq!(out.stdout.len() as u64, KEEP);
        assert_eq!(out.stderr, b"done\n");
    }
}
