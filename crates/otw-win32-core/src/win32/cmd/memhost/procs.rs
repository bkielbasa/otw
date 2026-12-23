//! The memory host's programs as processes: what each running one sees as
//! its streams, environment and directory, `cmd.exe` as an interpreter of
//! its own over the host, and pipes that hold [`PIPE_SIZE`] bytes.
//!
//! Programs run to their end when they are started, so nothing reads a
//! pipe while they write. A write more than the pipe holds then stands
//! for a writer a real system would hold up until its reader made room.
//! A pipe's reader is the program that made it (its depth among the
//! running ones; 0 the interpreter itself). That one writing more into it
//! than it holds would wait for good on a real system, since it reads
//! only after (#1621), so it panics. Another program's write is taken and
//! the writer noted as still blocked in it; the reader waiting for it
//! before the pipe has been read down to what it holds panics (#1581),
//! any other waiter is then blocked in turn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Error, Handle, MemoryHost, StartInfo, Stream};

/// What a pipe of CreatePipe(0) holds on Windows before a write waits.
pub const PIPE_SIZE: usize = 4096;

/// Where the memory host's `cmd.exe` is (and `ComSpec` points).
pub const CMD_EXE: &str = "C:\\Windows\\System32\\cmd.exe";

/// A started program while it runs.
pub(super) struct ProcView {
    pub handles: [Handle; 3],
    pub environment: Vec<(String, String)>,
    pub directory: String,
    /// The pipes it wrote more into than they hold.
    pub overfilled: Vec<u64>,
}

impl ProcView {
    pub fn new(handles: [Handle; 3], info: &StartInfo) -> Self {
        let environment = info.environment.to_vec();
        ProcView { handles, environment, directory: info.directory.to_string(), overfilled: Vec::new() }
    }
}

/// The command line after the program's own name.
fn arguments(line: &str) -> &str {
    let line = line.trim_start();
    let rest = match line.strip_prefix('"') {
        Some(quoted) => quoted.find('"').map_or("", |end| &quoted[end + 1..]),
        None => line.find([' ', '\t']).map_or("", |end| &line[end..]),
    };
    rest.trim_start()
}

impl MemoryHost {
    /// Install a `cmd.exe` at `full` that runs the interpreter over this
    /// host with the streams, environment and directory it was started
    /// with, and point `ComSpec` at it.
    pub fn install_cmd(&mut self, full: &str) {
        self.program(full, |run| {
            let line = run.command_line.clone();
            let args = arguments(&line);
            let mut cmd = crate::win32::cmd::Cmd::new(&mut *run.host);
            cmd.main_as(&line, args)
        });
        self.env.retain(|(name, _)| !name.eq_ignore_ascii_case("ComSpec"));
        self.env.push(("ComSpec".into(), full.into()));
    }

    /// Take `cmd.exe` away (and `ComSpec`): the interpreter then runs what
    /// it would start one for itself.
    pub fn remove_cmd(&mut self) {
        let key = super::key(CMD_EXE);
        self.programs.remove(&key);
        self.nodes.remove(&key);
        self.env.retain(|(name, _)| !name.eq_ignore_ascii_case("ComSpec"));
    }

    /// The pipe whose reading end `handle` is.
    pub(super) fn pipe_reader(&self, handle: Handle) -> Option<u64> {
        match self.streams.get(&handle.0) {
            Some(Stream::PipeRead(id)) => Some(*id),
            _ => None,
        }
    }

    /// A started program takes (`by` 1) or gives back (-1) its copies of
    /// these pipe ends.
    pub(super) fn hold(&mut self, writing: &[u64], reading: Option<u64>, by: isize) {
        for id in writing {
            if let Some(pipe) = self.pipes.get_mut(id) {
                pipe.writers = pipe.writers.saturating_add_signed(by);
            }
        }
        if let Some(pipe) = reading.and_then(|id| self.pipes.get_mut(&id)) {
            pipe.readers = pipe.readers.saturating_add_signed(by);
        }
    }

    /// A write into a pipe: refused once no reading end is left (WriteFile's
    /// ERROR_NO_DATA), else as the module says.
    pub(super) fn pipe_write(&mut self, id: u64, bytes: &[u8]) -> Result<(), Error> {
        let pipe = self.pipes.get_mut(&id).ok_or(Error::AccessDenied)?;
        if pipe.readers == 0 {
            return Err(Error::System(232, "The pipe is being closed.".into()));
        }
        if pipe.data.len() + bytes.len() > PIPE_SIZE {
            if pipe.owner == self.procs.len() {
                panic!(
                    "writing {} bytes into a pipe holding {} of {PIPE_SIZE} that only the writer itself reads, later: it would wait forever",
                    bytes.len(),
                    pipe.data.len()
                );
            }
            pipe.data.extend(bytes);
            self.still_blocked(id);
            return Ok(());
        }
        pipe.data.extend(bytes);
        Ok(())
    }

    /// The program running now stays blocked on the pipe `id` until it is
    /// read down to what it holds.
    fn still_blocked(&mut self, id: u64) {
        if let Some(proc) = self.procs.last_mut() {
            if !proc.overfilled.contains(&id) {
                proc.overfilled.push(id);
            }
        }
    }

    /// Waiting for a program: it must not still be blocked writing into a
    /// pipe that holds more than it can, is still read and has the waiter
    /// for its reader. One whose reader is another program (running
    /// alongside on a real system) blocks the waiter in turn.
    pub(super) fn check_not_blocked(&mut self, process: u64) {
        for id in self.overfilled.remove(&process).unwrap_or_default() {
            let Some(pipe) = self.pipes.get(&id) else { continue };
            if pipe.readers == 0 || pipe.data.len() <= PIPE_SIZE {
                continue;
            }
            if pipe.owner == self.procs.len() {
                panic!(
                    "waiting for a program still blocked writing into a pipe ({} unread of {PIPE_SIZE}) the waiter reads: read it while the program runs",
                    pipe.data.len()
                );
            }
            self.still_blocked(id);
        }
    }

    /// How many bytes are unread in the pipe `handle` reads or writes.
    pub fn unread(&self, handle: Handle) -> usize {
        let id = match self.streams.get(&handle.0) {
            Some(Stream::PipeRead(id) | Stream::PipeWrite(id)) => *id,
            _ => return 0,
        };
        self.pipes.get(&id).map_or(0, |pipe| pipe.data.len())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Host;
    use super::*;

    #[test]
    fn the_interpreter_cannot_write_more_than_a_pipe_holds_with_nothing_reading() {
        let mut host = MemoryHost::new();
        let (_reader, writer) = host.pipe().unwrap();
        host.write(writer, &[b'x'; PIPE_SIZE]).unwrap();
        let more = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| host.write(writer, b"y")));
        assert!(more.is_err(), "a 4097th byte with nothing reading would wait forever");
    }

    #[test]
    fn a_pipe_with_no_reader_left_refuses_writes() {
        let mut host = MemoryHost::new();
        let (reader, writer) = host.pipe().unwrap();
        host.close(reader);
        assert_eq!(host.write(writer, b"x").map_err(|e| e.code()), Err(232));
    }

    #[test]
    fn a_program_overfilling_a_pipe_is_blocked_until_it_is_read() {
        let mut host = MemoryHost::new();
        host.program("C:\\big.exe", |run| {
            run.print(&"x".repeat(10_000));
            0
        });
        let (reader, writer) = host.pipe().unwrap();
        let environment = Vec::new();
        let info = StartInfo {
            program: "C:\\big.exe",
            command_line: "big",
            directory: "C:\\",
            environment: &environment,
            stdin: Handle(1),
            stdout: writer,
            stderr: Handle(3),
            new_console: false,
            title: None,
        };
        let early = host.start(&info).unwrap();
        let waited = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| host.wait(early)));
        assert!(waited.is_err(), "waiting before reading would wait forever");
        let late = host.start(&info).unwrap();
        host.close(writer);
        let mut buf = vec![0u8; 30_000];
        let mut total = 0;
        loop {
            let n = host.read(reader, &mut buf).unwrap();
            if n == 0 {
                break;
            }
            total += n;
        }
        assert_eq!(total, 20_000);
        assert_eq!(host.wait(late), 0);
    }
}
