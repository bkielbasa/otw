//! A reply written to a client's waiting read just before the server
//! disconnects stays the client's (#1905), as Windows behaved
//! (`pipe1905.c`, run 51575479305); a reply nobody waited for goes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/pipe1905-windows.txt");

const NAME: u32 = 0x1000;
const BUF: u32 = 0x2000;
const REQUEST: u32 = 0x2400;
const N: u32 = 0x2800;
const O: u32 = 0x3000;
const MESSAGE: u64 = 4 | 2;
const OVERLAPPED_FLAG: u64 = 0x4000_0000;

struct Thread {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

/// A 64-bit process, the pipe's name in its memory.
struct Process {
    ctx: ApiContext,
    m: Thread,
}

impl Process {
    fn new(name: &str) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        let mut m = Thread { memory: Sparse::new(8), thread: crate::win32::tid::next_id() };
        m.write_bytes(NAME, format!("{name}\0").as_bytes()).unwrap();
        Self { ctx, m }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let outcome = call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(outcome.value as u64), self.ctx.shared.borrow().last_error)
    }

    fn server(&mut self, mode: u64) -> u64 {
        self.call("CreateNamedPipeA", &[u64::from(NAME), 3, mode, 2, 512, 512, 0, 0]).0
    }

    /// A client's end, in message read mode on a message pipe.
    fn open(&mut self, flags: u64, message: bool) -> u64 {
        let h = self.call("CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 3, flags, 0]).0;
        assert_ne!(h as u32, u32::MAX);
        if message {
            self.m.write_u32(0x2C00, 2).unwrap();
            assert_eq!(self.call("SetNamedPipeHandleState", &[h, 0x2C00, 0, 0]).0, 1);
        }
        h
    }

    fn write(&mut self, h: u64, bytes: &[u8]) -> (u64, u32) {
        self.m.write_bytes(BUF + 0x400, bytes).unwrap();
        self.call("WriteFile", &[h, u64::from(BUF + 0x400), bytes.len() as u64, u64::from(N), 0])
    }

    fn read(&mut self, h: u64, len: u64) -> (u64, u32, Vec<u8>) {
        self.m.write_u32(N, 0).unwrap();
        let (ret, gle) = self.call("ReadFile", &[h, u64::from(BUF), len, u64::from(N), 0]);
        let n = self.m.read_u32(N).unwrap();
        (ret, gle, self.m.read_bytes(BUF, n as usize).unwrap())
    }

    /// An OVERLAPPED's Internal and InternalHigh.
    fn overlapped(&mut self) -> (u64, u64) {
        (self.m.read_ptr(O).unwrap(), self.m.read_ptr(O + 8).unwrap())
    }
}

fn name(test: &str) -> String {
    format!("\\\\.\\pipe\\h1905-{test}-{}", crate::win32::tid::next_id())
}

fn measured(prefix: &str) -> &'static str {
    let prefix = format!("{prefix} ");
    WINDOWS.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("{prefix}measured"))
}

/// Crashpad's ping: the client's TransactNamedPipe (overlapped here, so
/// that one thread runs both sides) waits for its reply; the handler
/// reads the request, writes the reply and disconnects at once. The
/// client has its reply; its next read is ERROR_PIPE_NOT_CONNECTED.
#[test]
fn a_transact_waiting_for_its_reply_keeps_it_across_the_disconnect() {
    assert_eq!(measured("transact-child transact"), "transact-child transact ret=1 gle=0 got=12 text=reply-12byte");
    assert_eq!(measured("transact-child read2"), "transact-child read2 ret=0 gle=233 got=0 text=");
    let pipe = name("transact");
    let (mut server, mut client) = (Process::new(&pipe), Process::new(&pipe));
    let s = server.server(MESSAGE);
    let h = client.open(OVERLAPPED_FLAG, true);
    client.m.write_bytes(REQUEST, &[7u8; 36]).unwrap();
    let (ret, gle) = client.call("TransactNamedPipe", &[h, u64::from(REQUEST), 36, u64::from(BUF), 12, u64::from(N), u64::from(O)]);
    assert_eq!((ret, gle), (0, ERROR_IO_PENDING));
    assert_eq!(server.read(s, 64), (1, 0, vec![7u8; 36]));
    assert_eq!(server.write(s, b"reply-12byte").0, 1);
    assert_eq!(server.call("DisconnectNamedPipe", &[s]).0, 1);
    poll(&client.ctx, &mut client.m);
    assert_eq!(client.overlapped(), (STATUS_SUCCESS, 12));
    assert_eq!(client.m.read_bytes(BUF, 12).unwrap(), b"reply-12byte");
    assert_eq!(client.read(h, 64).1, disconnect::ERROR_PIPE_NOT_CONNECTED);
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

/// The server, on another CPU, replies and disconnects between a
/// transaction's write and its first look for the reply: the client's end
/// is another pipe by then, and the reply is there (#2210: a request
/// through CallNamedPipe failed now and then).
#[test]
fn a_reply_written_before_the_transact_looks_for_it_is_found_after_the_disconnect() {
    let pipe = name("early");
    let (mut server, mut client) = (Process::new(&pipe), Process::new(&pipe));
    let s = server.server(MESSAGE);
    let h = client.open(0, true);
    // As `transact` before its write: its end looked up, its read noted.
    let (id, side) = pipe_end(&client.ctx, h as u32).unwrap();
    handed::expect(id, side, (client.ctx.shared.borrow().pid, client.m.thread), 12);
    assert_eq!(server.write(s, b"reply-12byte").0, 1);
    assert_eq!(server.call("DisconnectNamedPipe", &[s]).0, 1);
    let read = read_end(&client.ctx, &mut client.m, h as u32, (id, side), (u64::from(BUF), 12), u64::from(N), 0);
    assert!(matches!(read, Read::Done));
    assert_eq!(client.m.read_u32(N), Some(12));
    assert_eq!(client.m.read_bytes(BUF, 12).unwrap(), b"reply-12byte");
    assert_eq!(client.read(h, 64).1, disconnect::ERROR_PIPE_NOT_CONNECTED);
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

/// The same for an overlapped ReadFile pending (`ov-read`) and a
/// blocking one (its read noted as waiting, as `read_end` notes it when
/// it finds nothing and comes off the CPU); a read made only after the
/// disconnect gets nothing (`late-read`).
#[test]
fn waiting_reads_keep_their_reply_and_late_ones_get_none() {
    assert!(measured("ov-read result").starts_with("ov-read result ret=1 gle=0 got=12 internal=0"));
    assert_eq!(measured("wait-read read1"), "wait-read read1 ret=1 gle=0 got=12 text=reply-12byte");
    assert_eq!(measured("wait-read read2"), "wait-read read2 ret=0 gle=233 got=0 text=");
    assert_eq!(measured("late-read read1"), "late-read read1 ret=0 gle=233 got=0 text=");
    // Overlapped.
    let pipe = name("ov");
    let (mut server, mut client) = (Process::new(&pipe), Process::new(&pipe));
    let s = server.server(MESSAGE);
    let h = client.open(OVERLAPPED_FLAG, true);
    assert_eq!(client.call("ReadFile", &[h, u64::from(BUF), 64, 0, u64::from(O)]), (0, ERROR_IO_PENDING));
    assert_eq!(server.write(s, b"reply-12byte").0, 1);
    assert_eq!(server.call("DisconnectNamedPipe", &[s]).0, 1);
    poll(&client.ctx, &mut client.m);
    assert_eq!(client.overlapped(), (STATUS_SUCCESS, 12));
    assert_eq!(client.m.read_bytes(BUF, 12).unwrap(), b"reply-12byte");
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
    // Blocking, and late.
    for waits in [true, false] {
        let pipe = name(if waits { "wait" } else { "late" });
        let (mut server, mut client) = (Process::new(&pipe), Process::new(&pipe));
        let s = server.server(MESSAGE);
        let h = client.open(0, true);
        let (end, me) = (pipe_end(&client.ctx, h as u32).unwrap(), (client.ctx.shared.borrow().pid, client.m.thread));
        if waits {
            handed::expect(end.0, end.1, me, 64);
        }
        assert_eq!(server.write(s, b"reply-12byte").0, 1);
        assert_eq!(server.call("DisconnectNamedPipe", &[s]).0, 1);
        if waits {
            assert_eq!(client.read(h, 64), (1, 0, b"reply-12byte".to_vec()));
        }
        assert_eq!(client.read(h, 64), (0, disconnect::ERROR_PIPE_NOT_CONNECTED, Vec::new()));
        client.call("CloseHandle", &[h]);
        server.call("CloseHandle", &[s]);
    }
}

/// A byte pipe's waiting read of 64 bytes has the first write's 12, not
/// the 5 written after (`bytes-wait`).
#[test]
fn a_byte_read_has_only_what_the_first_write_gave_it() {
    assert_eq!(measured("bytes-wait read1"), "bytes-wait read1 ret=1 gle=0 got=12 text=reply-12byte");
    let pipe = name("bytes");
    let (mut server, mut client) = (Process::new(&pipe), Process::new(&pipe));
    let s = server.server(0);
    let h = client.open(0, false);
    let (end, me) = (pipe_end(&client.ctx, h as u32).unwrap(), (client.ctx.shared.borrow().pid, client.m.thread));
    handed::expect(end.0, end.1, me, 64);
    assert_eq!(server.write(s, b"reply-12byte").0, 1);
    assert_eq!(server.write(s, b"two-5").0, 1);
    assert_eq!(server.call("DisconnectNamedPipe", &[s]).0, 1);
    assert_eq!(client.read(h, 64), (1, 0, b"reply-12byte".to_vec()));
    assert_eq!(client.read(h, 64).1, disconnect::ERROR_PIPE_NOT_CONNECTED);
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

/// Without a disconnect nothing changes: a waiting read takes what came,
/// the next one the next message, and nothing stays noted.
#[test]
fn reads_are_forgotten_once_they_have_their_bytes() {
    let pipe = name("plain");
    let (mut server, mut client) = (Process::new(&pipe), Process::new(&pipe));
    let s = server.server(MESSAGE);
    let h = client.open(OVERLAPPED_FLAG, true);
    assert_eq!(client.call("ReadFile", &[h, u64::from(BUF), 64, 0, u64::from(O)]), (0, ERROR_IO_PENDING));
    let end = pipe_end(&client.ctx, h as u32).unwrap();
    assert_eq!(kobj::with(|k| k.pipes[&end.0].readers[1].len()), 1);
    assert_eq!(server.write(s, b"one").0, 1);
    assert_eq!(server.write(s, b"two").0, 1);
    assert_eq!(kobj::with(|k| k.pipes[&end.0].readers[1][0].got.clone()), Some((b"one".to_vec(), 0)), "the first message is the waiting read's");
    poll(&client.ctx, &mut client.m);
    assert_eq!(client.overlapped(), (STATUS_SUCCESS, 3));
    assert!(kobj::with(|k| k.pipes[&end.0].readers[1].is_empty()));
    assert_eq!(client.call("ReadFile", &[h, u64::from(BUF), 64, 0, u64::from(O)]).0, 1);
    assert_eq!(client.m.read_bytes(BUF, 3).unwrap(), b"two");
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}
