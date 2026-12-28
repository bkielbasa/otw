//! DisconnectNamedPipe and the cancelling of blocked pipe calls across
//! processes (#1571): the server in one process, its clients in others,
//! as Windows behaved (`pipe1518.c` round d1571, replayed in one process
//! by `ipc::message_tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const NAME: u32 = 0x1000;
const BUF: u32 = 0x2000;
const N: u32 = 0x2800;
const O: u32 = 0x3000;

/// A thread of a process: its memory and its own thread id.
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

/// A 64-bit process (one of its threads), the pipe's name in its memory.
struct Process {
    ctx: ApiContext,
    m: Thread,
}

impl Process {
    fn new(pid: u32, name: &str) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = pid;
        let mut m = Thread { memory: Sparse::new(8), thread: crate::win32::tid::next_id() };
        m.write_bytes(NAME, format!("{name}\0").as_bytes()).unwrap();
        Self { ctx, m }
    }

    /// `name`: its value and last error.
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let outcome = call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(outcome.value as u64), self.ctx.shared.borrow().last_error)
    }

    fn server(&mut self, open: u64) -> u64 {
        self.call("CreateNamedPipeA", &[u64::from(NAME), 3 | open, 0, 4, 512, 512, 0, 0]).0
    }

    fn open(&mut self) -> (u64, u32) {
        self.call("CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 3, 0, 0])
    }

    fn write(&mut self, h: u64, bytes: &[u8]) -> (u64, u32) {
        self.m.write_bytes(BUF + 0x400, bytes).unwrap();
        self.call("WriteFile", &[h, u64::from(BUF + 0x400), bytes.len() as u64, u64::from(N), 0])
    }

    /// ReadFile: its value, last error and what it read.
    fn read(&mut self, h: u64) -> (u64, u32, Vec<u8>) {
        let (ret, gle) = self.call("ReadFile", &[h, u64::from(BUF), 64, u64::from(N), 0]);
        let n = self.m.read_u32(N).unwrap();
        (ret, gle, self.m.read_bytes(BUF, n as usize).unwrap())
    }
}

fn name(test: &str) -> String {
    format!("\\\\.\\pipe\\d1571-{test}-{}", crate::win32::tid::next_id())
}

/// A blocking ReadFile of `h` by another thread of process `pid`, on a
/// thread of the test's; returns its thread id once it waits in it.
fn blocked_read(pid: u32, pipe: &str, h: u64) -> (u32, ::std::sync::mpsc::Receiver<(u64, u32, Vec<u8>)>) {
    let thread = crate::win32::tid::next_id();
    let (tx, rx) = ::std::sync::mpsc::channel();
    let pipe = pipe.to_string();
    ::std::thread::spawn(move || {
        let mut t = Process::new(pid, &pipe);
        t.m.thread = thread;
        let _ = tx.send(t.read(h));
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !cancel::is_blocked(pid, thread) {
        assert!(std::time::Instant::now() < deadline, "the read waits");
        ::std::thread::sleep(std::time::Duration::from_millis(1));
    }
    (thread, rx)
}

#[test]
fn a_disconnected_client_in_another_process_is_dead_and_the_instance_takes_the_next_client() {
    let pipe = name("next");
    let (a, b, c) = (crate::win32::tid::next_id(), crate::win32::tid::next_id(), crate::win32::tid::next_id());
    let (mut server, mut old, mut new) = (Process::new(a, &pipe), Process::new(b, &pipe), Process::new(c, &pipe));
    let s = server.server(0x4000_0000);
    let (h, _) = old.open();
    assert_eq!(server.write(s, b"hello").0, 1);
    assert_eq!(old.write(h, b"abc").0, 1);
    assert_eq!(server.call("DisconnectNamedPipe", &[s]), (1, 0xdead));
    // The old client: 233 for everything, its unread bytes gone.
    assert_eq!(old.read(h), (0, ERROR_PIPE_NOT_CONNECTED, Vec::new()));
    assert_eq!(old.write(h, b"x"), (0, ERROR_PIPE_NOT_CONNECTED));
    assert_eq!(old.call("PeekNamedPipe", &[h, 0, 0, 0, u64::from(N), 0]), (0, ERROR_PIPE_NOT_CONNECTED));
    assert_eq!(old.call("FlushFileBuffers", &[h]), (0, ERROR_PIPE_NOT_CONNECTED));
    // The server end: disconnected, not listening, until ConnectNamedPipe.
    assert_eq!(server.call("PeekNamedPipe", &[s, 0, 0, 0, u64::from(N), 0]), (0, ERROR_BAD_PIPE));
    assert_eq!(server.call("FlushFileBuffers", &[s]), (1, 0xdead));
    assert_eq!(server.call("DisconnectNamedPipe", &[s]), (0, ERROR_PIPE_NOT_CONNECTED));
    // (INVALID_HANDLE_VALUE whole, as a 64-bit program compares it: #1914.)
    assert_eq!(new.open(), (u64::MAX, ERROR_PIPE_BUSY));
    assert_eq!(server.call("ConnectNamedPipe", &[s, u64::from(O)]), (0, ERROR_IO_PENDING));
    let (h2, _) = new.open();
    assert_ne!(h2 as u32, u32::MAX);
    poll(&server.ctx, &mut server.m);
    assert_eq!(server.m.read_ptr(O).unwrap(), STATUS_SUCCESS);
    // The new client starts with nothing; the old one stays dead.
    assert_eq!(new.call("PeekNamedPipe", &[h2, 0, 0, 0, u64::from(N), 0]).0, 1);
    assert_eq!(new.m.read_u32(N).unwrap(), 0);
    assert_eq!(server.write(s, b"srv").0, 1);
    assert_eq!(old.read(h).1, ERROR_PIPE_NOT_CONNECTED);
    assert_eq!(new.read(h2), (1, 0, b"srv".to_vec()));
    assert_eq!(old.call("CloseHandle", &[h]).0, 1);
    assert_eq!(new.write(h2, b"ok").0, 1);
    assert_eq!(server.read(s), (1, 0, b"ok".to_vec()));
    server.call("CloseHandle", &[s]);
    new.call("CloseHandle", &[h2]);
}

#[test]
fn a_client_blocked_in_a_read_in_another_process_is_woken_by_the_disconnect() {
    let pipe = name("woken");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let s = server.server(0);
    let (h, _) = client.open();
    let (_, rx) = blocked_read(client.ctx.shared.borrow().pid, &pipe, h);
    assert_eq!(server.call("DisconnectNamedPipe", &[s]).0, 1);
    let read = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the read returns");
    assert_eq!(read, (0, ERROR_PIPE_NOT_CONNECTED, Vec::new()));
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn cancel_synchronous_io_ends_a_read_waiting_for_another_process_and_loses_nothing() {
    let pipe = name("cancel");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let s = server.server(0);
    let (h, _) = client.open();
    let (thread, rx) = blocked_read(client.ctx.shared.borrow().pid, &pipe, h);
    let handle = 0x7_7771;
    client.ctx.shared.borrow_mut().sync.objects.insert(handle, crate::win32::sync::Object::Thread { id: thread, exit: None });
    assert_eq!(client.call("CancelSynchronousIo", &[u64::from(handle)]).0, 1);
    let read = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the read returns");
    assert_eq!(read, (0, ERROR_OPERATION_ABORTED, Vec::new()));
    // Nothing more to cancel; the pipe is as it was.
    assert_eq!(client.call("CancelSynchronousIo", &[u64::from(handle)]), (0, 1168));
    assert_eq!(server.write(s, b"after").0, 1);
    assert_eq!(client.read(h), (1, 0, b"after".to_vec()));
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn a_pipe_never_disconnected_keeps_its_client() {
    let pipe = name("kept");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let s = server.server(0);
    let (h, _) = client.open();
    assert_eq!(client.write(h, b"hi").0, 1);
    assert_eq!(server.read(s), (1, 0, b"hi".to_vec()));
    let key = pipe.to_ascii_lowercase();
    assert!(kobj::with(|k| k.pipes.values().filter(|p| p.name == key).all(|p| !p.disconnected && p.connected)));
    client.call("CloseHandle", &[h]);
    server.call("CloseHandle", &[s]);
}
