//! A blocking pipe call that cannot finish waits until what it waits for
//! comes, not on a timer (#2231): the scheduler's looks (`wait_over`)
//! while nothing happens make no call again, and the call is made again
//! once a client connects, data comes, the call is cancelled, or the
//! server's handle another thread closes lets the connect go first (as
//! measured: `pipe1518.c` rounds d1571 and w1577). No clock: the looks
//! are counted; a thread that waits is woken by the test's own thread,
//! and its answer is taken with a bounded wait.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const NAME: u32 = 0x1000;
const BUF: u32 = 0x2000;
const N: u32 = 0x2800;

/// A thread's memory; `off`: it can come off the CPU (another runs under
/// it), else it waits where it is.
struct Thread {
    memory: Sparse,
    thread: u32,
    off: bool,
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
    fn suspend_thread(&mut self) -> bool {
        self.off
    }
}

/// A thread of a 64-bit process, the pipe's name in its memory.
struct Process {
    ctx: ApiContext,
    m: Thread,
}

impl Process {
    fn new(pid: u32, name: &str, off: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = pid;
        let mut m = Thread { memory: Sparse::new(8), thread: crate::win32::tid::next_id(), off };
        m.write_bytes(NAME, format!("{name}\0").as_bytes()).unwrap();
        Self { ctx, m }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let outcome = call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(outcome.value as u64), self.ctx.shared.borrow().last_error)
    }

    /// A blocking (synchronous) server end.
    fn server(&mut self) -> u64 {
        self.call("CreateNamedPipeA", &[u64::from(NAME), 3, 0, 4, 512, 512, 0, 0]).0
    }

    fn open(&mut self) -> u64 {
        self.call("CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 3, 0, 0]).0
    }

    fn write(&mut self, h: u64, bytes: &[u8]) -> (u64, u32) {
        self.m.write_bytes(BUF + 0x400, bytes).unwrap();
        self.call("WriteFile", &[h, u64::from(BUF + 0x400), bytes.len() as u64, u64::from(N), 0])
    }

    fn read(&mut self, h: u64) -> (u64, u32) {
        self.call("ReadFile", &[h, u64::from(BUF), 64, u64::from(N), 0])
    }

    fn got(&mut self) -> Vec<u8> {
        let n = self.m.read_u32(N).unwrap();
        self.m.read_bytes(BUF, n as usize).unwrap()
    }

    /// How many of `looks` scheduler looks at the thread off the CPU let
    /// it run (each would make its call again).
    fn runs(&self, looks: u32) -> u32 {
        (0..looks).filter(|_| wait_over(&self.ctx, self.m.thread)).count() as u32
    }
}

fn name(test: &str) -> String {
    format!("\\\\.\\pipe\\w2231-{test}-{}", crate::win32::tid::next_id())
}

/// `f` on a new host thread, thread `thread` of process `pid`, which
/// waits where it is (it cannot come off the CPU).
fn on_thread<T: Send + 'static>(pid: u32, pipe: &str, thread: u32, f: impl FnOnce(&mut Process) -> T + Send + 'static) -> ::std::sync::mpsc::Receiver<T> {
    let (tx, rx) = ::std::sync::mpsc::channel();
    let pipe = pipe.to_string();
    ::std::thread::spawn(move || {
        let mut p = Process::new(pid, &pipe, false);
        p.m.thread = thread;
        let _ = tx.send(f(&mut p));
    });
    rx
}

/// Until `look` (10 s at most: a test that would hang fails instead).
fn until(what: &str, look: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !look() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        ::std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn returns<T>(rx: &::std::sync::mpsc::Receiver<T>) -> T {
    rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the call returns")
}

#[test]
fn an_idle_blocking_connect_is_made_again_only_once_a_client_comes() {
    let pipe = name("idle");
    let mut server = Process::new(crate::win32::tid::next_id(), &pipe, true);
    let s = server.server();
    let before = offs();
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]).0, 0, "off the CPU, to be made again");
    assert_eq!(offs() - before, 1);
    assert!(is_parked(server.pid(), server.m.thread));
    assert!(has_pending(&server.ctx), "the host's wait sleeps on the shared objects' changes");
    // Nothing happens: it was made again about 80 times a second.
    assert_eq!(server.runs(1000), 0);
    // A change of another pipe is none of its business.
    let other = name("idle-other");
    let mut elsewhere = Process::new(crate::win32::tid::next_id(), &other, false);
    let e = elsewhere.call("CreateNamedPipeA", &[u64::from(NAME), 3 | 0x4000_0000, 0, 4, 512, 512, 0, 0]).0;
    let c = elsewhere.open();
    assert_eq!(elsewhere.write(c, b"x").0, 1);
    assert_eq!(server.runs(1000), 0);
    // A client: the next look lets it run, and the call made again is done.
    let mut client = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let h = client.open();
    assert_ne!(h as u32, u32::MAX);
    assert_eq!(server.runs(1), 1);
    assert!(!is_parked(server.pid(), server.m.thread));
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]), (1, 0));
    assert_eq!(offs() - before, 1, "it came off the CPU once in all");
    assert!(!has_pending(&server.ctx));
    client.call("CloseHandle", &[h]);
    elsewhere.call("CloseHandle", &[c]);
    elsewhere.call("CloseHandle", &[e]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn a_cancelled_blocking_connect_is_woken_and_its_end_still_listens() {
    let pipe = name("cancel");
    let mut server = Process::new(crate::win32::tid::next_id(), &pipe, true);
    let s = server.server();
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]).0, 0);
    assert_eq!(server.runs(100), 0);
    // CancelIoEx(handle, NULL) from another thread of the process.
    let waiter = server.m.thread;
    server.m.thread = crate::win32::tid::next_id();
    assert_eq!(server.call("CancelIoEx", &[s, 0]).0, 1);
    server.m.thread = waiter;
    assert_eq!(server.runs(1), 1, "woken by the cancel");
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]), (0, ERROR_OPERATION_ABORTED));
    // As on Windows (round d1571): it still listens.
    let mut client = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let h = client.open();
    assert_ne!(h as u32, u32::MAX);
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]), (0, ERROR_PIPE_CONNECTED));
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn closing_the_server_end_from_another_thread_waits_for_the_connect_a_client_ends() {
    let pipe = name("close");
    let mut server = Process::new(crate::win32::tid::next_id(), &pipe, true);
    let (pid, s) = (server.pid(), server.server());
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]).0, 0);
    // As on Windows (round w1577): the close waits behind the connect.
    let closer = crate::win32::tid::next_id();
    let close = on_thread(pid, &pipe, closer, move |p| p.call("CloseHandle", &[s]));
    until("the close waits for its turn", || turn::is_queued(pid, closer));
    assert_eq!(server.runs(100), 0, "the close is no client");
    let mut client = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let h = client.open();
    assert_eq!(server.runs(1), 1);
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]), (1, 0));
    assert_eq!(returns(&close).0, 1, "the close goes once the connect is over");
    assert_eq!(client.read(h).1, ERROR_BROKEN_PIPE);
    client.call("CloseHandle", &[h]);
}

#[test]
fn an_idle_blocking_read_is_made_again_only_once_data_comes() {
    let pipe = name("read");
    let mut server = Process::new(crate::win32::tid::next_id(), &pipe, true);
    let s = server.server();
    let mut client = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let h = client.open();
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]).1, ERROR_PIPE_CONNECTED);
    let before = offs();
    assert_eq!(server.read(s).0, 0, "off the CPU, to be made again");
    assert_eq!(server.runs(1000), 0);
    assert_eq!(client.write(h, b"hello").0, 1);
    assert_eq!(server.runs(1), 1);
    assert_eq!(server.read(s).0, 1);
    assert_eq!(server.got(), b"hello");
    assert_eq!(offs() - before, 1);
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn a_wait_for_an_overlapped_connect_is_made_again_only_once_it_is_done() {
    let pipe = name("overlapped");
    let mut server = Process::new(crate::win32::tid::next_id(), &pipe, true);
    let s = server.call("CreateNamedPipeA", &[u64::from(NAME), 3 | 0x4000_0000, 0, 4, 512, 512, 0, 0]).0;
    const OVERLAPPED: u64 = 0x3000;
    assert_eq!(server.call("ConnectNamedPipe", &[s, OVERLAPPED]), (0, ERROR_IO_PENDING));
    assert_eq!(server.call("GetOverlappedResult", &[s, OVERLAPPED, u64::from(N), 1]).0, 0, "off the CPU, to be made again");
    assert_eq!(server.runs(1000), 0);
    let mut client = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let h = client.open();
    assert_eq!(server.runs(100), 0, "not done until the process looks at its pipes");
    // (The scheduler polls before it looks, `run_ready_threads`.)
    poll(&server.ctx, &mut server.m);
    assert_eq!(server.runs(1), 1);
    assert_eq!(server.call("GetOverlappedResult", &[s, OVERLAPPED, u64::from(N), 1]).0, 1);
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn a_mailslot_read_waiting_for_good_is_made_again_only_once_a_message_comes() {
    let slot_name = format!("\\\\.\\mailslot\\w2231-{}", crate::win32::tid::next_id());
    let mut reader = Process::new(crate::win32::tid::next_id(), &slot_name, true);
    let slot = reader.call("CreateMailslotA", &[u64::from(NAME), 0, u64::from(u32::MAX), 0]).0;
    assert_ne!(slot as u32, u32::MAX);
    assert_eq!(reader.read(slot).0, 0, "off the CPU, to be made again");
    assert_eq!(reader.runs(1000), 0);
    let mut writer = Process::new(crate::win32::tid::next_id(), &slot_name, false);
    // (GENERIC_WRITE, FILE_SHARE_READ, OPEN_EXISTING.)
    let w = writer.call("CreateFileA", &[u64::from(NAME), 0x4000_0000, 1, 0, 3, 0, 0]).0;
    assert_ne!(w as u32, u32::MAX);
    assert_eq!(writer.write(w, b"mail").0, 1);
    assert_eq!(reader.runs(1), 1);
    assert_eq!(reader.read(slot).0, 1);
    assert_eq!(reader.got(), b"mail");
    writer.call("CloseHandle", &[w]);
    reader.call("CloseHandle", &[slot]);
}

// A thread that cannot come off the CPU (the first, one on a CPU of its
// own) waits where it is, woken by a change: it used to nap in Sleep(1)
// until the call could go on.

#[test]
fn a_connect_that_cannot_come_off_waits_in_place_once_for_its_client() {
    let pipe = name("inplace-connect");
    let mut server = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let (pid, s) = (server.pid(), server.server());
    let waiter = crate::win32::tid::next_id();
    let connect = on_thread(pid, &pipe, waiter, move |p| {
        let before = heres();
        (p.call("ConnectNamedPipe", &[s, 0]).0, heres() - before)
    });
    until("the connect waits", || cancel::is_blocked(pid, waiter));
    let mut client = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let h = client.open();
    assert_ne!(h as u32, u32::MAX);
    // (Once, or again at each other test's change meanwhile.)
    let (connected, waits) = returns(&connect);
    assert_eq!(connected, 1);
    assert!(waits >= 1, "it waited");
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn a_read_that_cannot_come_off_waits_in_place_once_for_its_data() {
    let pipe = name("inplace-read");
    let mut server = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let (pid, s) = (server.pid(), server.server());
    let mut client = Process::new(crate::win32::tid::next_id(), &pipe, false);
    let h = client.open();
    assert_eq!(server.call("ConnectNamedPipe", &[s, 0]).1, ERROR_PIPE_CONNECTED);
    let reader = crate::win32::tid::next_id();
    let read = on_thread(pid, &pipe, reader, move |p| {
        let before = heres();
        let read = p.read(s).0;
        (read, p.got(), heres() - before)
    });
    until("the read waits", || cancel::is_blocked(pid, reader));
    assert_eq!(client.write(h, b"go").0, 1);
    let (read, got, waits) = returns(&read);
    assert_eq!((read, got.as_slice()), (1, &b"go"[..]));
    assert!(waits >= 1, "it waited");
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}
