//! A child process with a time limit (#2893).
//!
//! `Command::output` waits for as long as the child runs: an `otw-vm` that
//! hangs stopped its test, and with it the whole suite, with nothing said.
//! [`Limited::output_in_time`] ends such a child and fails the test with
//! what it had written.
//!
//! Include it with `#[path = "common/limited.rs"] mod limited;` and
//! `use limited::Limited;`.

#![allow(dead_code)]

use std::{
    io::Read,
    process::{Command, Output, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

/// Far more than any guest program of the tests takes on a busy host.
pub const LIMIT: Duration = Duration::from_secs(300);

pub trait Limited {
    /// The command run to its end, as `Command::output` does it, within
    /// `limit`: past it, the child is ended and the test fails.
    fn output_within(&mut self, limit: Duration) -> Output;

    /// [`Limited::output_within`] the usual [`LIMIT`].
    fn output_in_time(&mut self) -> Output {
        self.output_within(LIMIT)
    }
}

impl Limited for Command {
    fn output_within(&mut self, limit: Duration) -> Output {
        run(self, limit)
    }
}

fn run(command: &mut Command, limit: Duration) -> Output {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("{command:?} does not start: {error}"));
    let (closed, closes) = mpsc::channel();
    let stdout = collect(child.stdout.take().unwrap(), closed.clone());
    let stderr = collect(child.stderr.take().unwrap(), closed);
    // (The child's end closes both: no need to look again and again.)
    let started = Instant::now();
    for _ in 0..2 {
        if closes.recv_timeout(limit.saturating_sub(started.elapsed())).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            let said = |bytes: &Mutex<Vec<u8>>| String::from_utf8_lossy(&bytes.lock().unwrap()).into_owned();
            panic!("{command:?} was still running after {limit:?} and was ended; it wrote:\n{}\n{}", said(&stdout), said(&stderr));
        }
    }
    let status = child.wait().expect("the child's status");
    let take = |bytes: &Mutex<Vec<u8>>| std::mem::take(&mut *bytes.lock().unwrap());
    Output { status, stdout: take(&stdout), stderr: take(&stderr) }
}

/// What comes through `pipe`, read on a thread of its own as it comes;
/// `closed` is told when no more does.
fn collect(mut pipe: impl Read + Send + 'static, closed: mpsc::Sender<()>) -> Arc<Mutex<Vec<u8>>> {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let kept = bytes.clone();
    std::thread::spawn(move || {
        let mut buffer = [0; 4096];
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(length) => kept.lock().unwrap().extend_from_slice(&buffer[..length]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = closed.send(());
    });
    bytes
}
