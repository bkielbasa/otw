//! A synchronous pipe end's calls wait for one another across threads and
//! processes (#1578), and WaitNamedPipe waits for an instance another
//! process makes listen (#1577), as Windows behaved (`pipe1518.c` round
//! w1577, replayed in one process by `ipc::message_tests`).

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

/// A thread of a 64-bit process, the pipe's name in its memory.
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

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let outcome = call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(outcome.value as u64), self.ctx.shared.borrow().last_error)
    }

    fn server(&mut self, open: u64) -> u64 {
        self.call("CreateNamedPipeA", &[u64::from(NAME), 3 | open, 0, 4, 512, 512, 0, 0]).0
    }

    fn open(&mut self, flags: u64) -> u64 {
        self.call("CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 3, flags, 0]).0
    }

    fn write(&mut self, h: u64, bytes: &[u8]) -> (u64, u32) {
        self.m.write_bytes(BUF + 0x400, bytes).unwrap();
        self.call("WriteFile", &[h, u64::from(BUF + 0x400), bytes.len() as u64, u64::from(N), 0])
    }

    fn read(&mut self, h: u64) -> (u64, u32, Vec<u8>) {
        let (ret, gle) = self.call("ReadFile", &[h, u64::from(BUF), 64, u64::from(N), 0]);
        let n = self.m.read_u32(N).unwrap();
        (ret, gle, self.m.read_bytes(BUF, n as usize).unwrap())
    }
}

fn name(test: &str) -> String {
    format!("\\\\.\\pipe\\w1577-{test}-{}", crate::win32::tid::next_id())
}

/// `f` on a new thread `thread` of process `pid` (a thread of the test's).
fn on_thread<T: Send + 'static>(pid: u32, pipe: &str, thread: u32, f: impl FnOnce(&mut Process) -> T + Send + 'static) -> ::std::sync::mpsc::Receiver<T> {
    let (tx, rx) = ::std::sync::mpsc::channel();
    let pipe = pipe.to_string();
    ::std::thread::spawn(move || {
        let mut p = Process::new(pid, &pipe);
        p.m.thread = thread;
        let _ = tx.send(f(&mut p));
    });
    rx
}

/// Until `look` (10 s at most).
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
fn a_write_through_a_duplicate_in_another_process_waits_for_the_read_under_way() {
    let pipe = name("dup");
    let (mut server, mut other, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let s = server.server(0);
    let c = client.open(0);
    // The same file object in another process.
    let d = kobj::with(|k| k.duplicate(server.pid(), s as u32, other.pid(), None)).unwrap();
    let reader = crate::win32::tid::next_id();
    let read = on_thread(server.pid(), &pipe, reader, move |p| p.read(s));
    until("the read waits", || cancel::is_blocked(server.pid(), reader));
    let writer = other.m.thread;
    let pid = other.pid();
    let write = on_thread(pid, &pipe, writer, move |p| p.write(u64::from(d), b"ww"));
    until("the write waits for its turn", || turn::is_queued(pid, writer));
    // Nothing of it in the pipe yet.
    assert_eq!(client.call("PeekNamedPipe", &[c, 0, 0, 0, u64::from(N), 0]).0, 1);
    assert_eq!(client.m.read_u32(N).unwrap(), 0);
    assert_eq!(client.write(c, b"go").0, 1);
    assert_eq!(returns(&read), (1, 0, b"go".to_vec()));
    assert_eq!(returns(&write), (1, 0));
    assert_eq!(client.read(c), (1, 0, b"ww".to_vec()));
    other.call("CloseHandle", &[u64::from(d)]);
    client.call("CloseHandle", &[c]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn closing_the_last_handle_waits_for_the_read_and_closing_a_duplicate_does_not() {
    let pipe = name("close");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let pid = server.pid();
    let s = server.server(0);
    let c = client.open(0);
    let d = kobj::with(|k| k.duplicate(pid, s as u32, pid, None)).unwrap();
    let reader = crate::win32::tid::next_id();
    let read = on_thread(pid, &pipe, reader, move |p| p.read(s));
    until("the read waits", || cancel::is_blocked(pid, reader));
    // A duplicate is not the end's last handle: closed at once.
    assert_eq!(server.call("CloseHandle", &[u64::from(d)]), (1, 0xdead));
    let closer = crate::win32::tid::next_id();
    let close = on_thread(pid, &pipe, closer, move |p| p.call("CloseHandle", &[s]));
    until("the close waits", || turn::is_queued(pid, closer));
    assert_eq!(client.write(c, b"go").0, 1);
    assert_eq!(returns(&read), (1, 0, b"go".to_vec()));
    assert_eq!(returns(&close).0, 1);
    assert_eq!(client.read(c).1, ERROR_BROKEN_PIPE);
    client.call("CloseHandle", &[c]);
}

#[test]
fn overlapped_ends_and_one_thread_s_calls_go_at_once() {
    let pipe = name("overlapped");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let s = server.server(0x4000_0000);
    let c = client.open(0);
    // A read pending on the overlapped end; a write of it goes.
    assert_eq!(server.call("ReadFile", &[s, u64::from(BUF), 64, u64::from(N), u64::from(O)]), (0, ERROR_IO_PENDING));
    assert_eq!(server.write(s, b"srv").0, 1);
    assert_eq!(client.read(c), (1, 0, b"srv".to_vec()));
    // The synchronous client's own calls, one after another.
    assert_eq!(client.write(c, b"cl").0, 1);
    assert_eq!(client.call("PeekNamedPipe", &[c, 0, 0, 0, u64::from(N), 0]).0, 1);
    poll(&server.ctx, &mut server.m);
    assert_eq!(server.m.read_ptr(O).unwrap(), STATUS_SUCCESS);
    assert!(!turn::waiting(client.pid()) && !turn::waiting(server.pid()));
    client.call("CloseHandle", &[c]);
    server.call("CloseHandle", &[s]);
}

#[test]
fn a_call_held_up_by_a_thread_that_ended_goes() {
    let pipe = name("ended");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let pid = server.pid();
    let s = server.server(0);
    let c = client.open(0);
    // A thread tid knows held the end in a blocking call, and ended in it.
    let gone = crate::win32::tid::new_thread(pid);
    let theirs = Thread { memory: Sparse::new(8), thread: gone };
    turn::hold(&server.ctx, &theirs, s as u32, false);
    crate::win32::tid::thread_ended(gone);
    assert_eq!(client.write(c, b"hi").0, 1);
    assert_eq!(server.read(s), (1, 0, b"hi".to_vec()));
    turn::release(&server.ctx, &theirs);
    client.call("CloseHandle", &[c]);
    server.call("CloseHandle", &[s]);
}

/// A call queued in another process than the call under way's (through a
/// duplicate of the handle): while it waits for its turn its process
/// counts as waiting for what another process does (`has_pending`: an
/// idle wait there parks on KEY_SHARED) and it is not over (`wait_over`);
/// the end of the call under way wakes that park, and the queued call
/// goes (#1604: the wake cannot be missed).
#[test]
fn a_call_queued_in_another_process_is_woken_when_the_call_under_way_ends() {
    let pipe = name("wake");
    let (mut server, other, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let s = server.server(0);
    let c = client.open(0);
    let d = kobj::with(|k| k.duplicate(server.pid(), s as u32, other.pid(), None)).unwrap();
    let holder = Thread { memory: Sparse::new(8), thread: crate::win32::tid::next_id() };
    turn::hold(&server.ctx, &holder, s as u32, false);
    let (pid, peeker) = (other.pid(), crate::win32::tid::next_id());
    let peek = on_thread(pid, &pipe, peeker, move |p| p.call("PeekNamedPipe", &[u64::from(d), 0, 0, 0, u64::from(N), 0]));
    until("the peek waits for its turn", || turn::is_queued(pid, peeker));
    assert!(has_pending(&other.ctx), "its process waits for a shared object");
    assert!(!wait_over(&other.ctx, peeker));
    // The process's idle wait, parked on what another process does.
    let (ready, parked) = ::std::sync::mpsc::channel();
    let park = ::std::thread::spawn(move || {
        let keys = [kobj::KEY_SHARED];
        let _interest = kobj::interest(pid, &keys);
        ready.send(()).unwrap();
        kobj::park(std::time::Duration::from_secs(10))
    });
    parked.recv().unwrap();
    turn::release(&server.ctx, &holder);
    assert!(park.join().unwrap(), "the park was woken, not timed out");
    assert_eq!(returns(&peek), (1, 0xdead));
    assert!(!turn::waiting(pid));
    for (p, h) in [(&mut client, c), (&mut server, s)] {
        p.call("CloseHandle", &[h]);
    }
    kobj::with(|k| k.close(pid, d));
}

/// CancelSynchronousIo of a thread whose call waits for its turn: FALSE,
/// ERROR_NOT_FOUND (it is in no I/O yet), and the call goes once the one
/// under way ended (`pipe1518.c k-read-write-csi`, #1604). CancelIoEx of
/// the end then ends the call under way and a queued read with it
/// (`k-read-read-cix`).
#[test]
fn a_queued_call_is_not_cancelled_by_cancel_synchronous_io_but_a_queued_read_is_by_cancel_io_ex() {
    let pipe = name("queued");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let pid = server.pid();
    let s = server.server(0);
    let c = client.open(0);
    let reader = crate::win32::tid::next_id();
    let read = on_thread(pid, &pipe, reader, move |p| p.read(s));
    until("the read waits", || cancel::is_blocked(pid, reader));
    let writer = crate::win32::tid::next_id();
    let write = on_thread(pid, &pipe, writer, move |p| p.write(s, b"ww"));
    until("the write waits for its turn", || turn::is_queued(pid, writer));
    let handle = 0x7_7771;
    server.ctx.shared.borrow_mut().sync.objects.insert(handle, crate::win32::sync::Object::Thread { id: writer, exit: None });
    assert_eq!(server.call("CancelSynchronousIo", &[u64::from(handle)]), (0, 1168));
    assert!(turn::is_queued(pid, writer), "it waits on");
    assert_eq!(client.write(c, b"go").0, 1);
    assert_eq!(returns(&read), (1, 0, b"go".to_vec()));
    assert_eq!(returns(&write), (1, 0));
    assert_eq!(client.read(c), (1, 0, b"ww".to_vec()));
    // CancelIoEx: the read under way and the read queued behind it.
    let read = on_thread(pid, &pipe, reader, move |p| p.read(s));
    until("the read waits", || cancel::is_blocked(pid, reader));
    let second = crate::win32::tid::next_id();
    let queued = on_thread(pid, &pipe, second, move |p| p.read(s));
    until("the second read waits for its turn", || turn::is_queued(pid, second));
    assert_eq!(server.call("CancelIoEx", &[s, 0]).0, 1);
    assert_eq!(returns(&read), (0, ERROR_OPERATION_ABORTED, Vec::new()));
    assert_eq!(returns(&queued), (0, ERROR_OPERATION_ABORTED, Vec::new()));
    // Nothing of it is left: the next read reads what comes.
    assert_eq!(client.write(c, b"after").0, 1);
    assert_eq!(server.read(s), (1, 0, b"after".to_vec()));
    server.ctx.shared.borrow_mut().sync.objects.remove(&handle);
    client.call("CloseHandle", &[c]);
    server.call("CloseHandle", &[s]);
}

/// A CloseHandle of an end's last handle that waits for the read under
/// way has closed the handle already: CancelIoEx of it is
/// ERROR_INVALID_HANDLE and leaves the read, which ends with its data;
/// then the close is TRUE (`pipe1518.c k-read-close-cix`, #1604).
#[test]
fn a_handle_whose_close_waits_for_its_turn_is_closed_for_the_other_calls() {
    let pipe = name("closing");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let pid = server.pid();
    let s = server.server(0);
    let c = client.open(0);
    let reader = crate::win32::tid::next_id();
    let read = on_thread(pid, &pipe, reader, move |p| p.read(s));
    until("the read waits", || cancel::is_blocked(pid, reader));
    let closer = crate::win32::tid::next_id();
    let close = on_thread(pid, &pipe, closer, move |p| p.call("CloseHandle", &[s]));
    until("the close waits for its turn", || turn::is_queued(pid, closer));
    assert_eq!(server.call("CancelIoEx", &[s, 0]), (0, ERROR_INVALID_HANDLE));
    assert_eq!(server.call("PeekNamedPipe", &[s, 0, 0, 0, u64::from(N), 0]), (0, ERROR_INVALID_HANDLE));
    assert!(cancel::is_blocked(pid, reader), "the read waits on");
    assert_eq!(client.write(c, b"go").0, 1);
    assert_eq!(returns(&read), (1, 0, b"go".to_vec()));
    assert_eq!(returns(&close).0, 1);
    assert_eq!(client.read(c).1, ERROR_BROKEN_PIPE);
    client.call("CloseHandle", &[c]);
}

/// The read under way, made again after its thread came off the CPU, is
/// not a new call: the close that waits for it does not refuse it, it
/// reads what comes, lets its end go, and the close is TRUE (mintty's
/// control pipe, #2210). Another thread's read is refused.
#[test]
fn a_call_under_way_made_again_goes_on_while_a_close_waits_for_it() {
    let pipe = name("again");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let pid = server.pid();
    let s = server.server(0);
    let c = client.open(0);
    // The server's thread waits in a read and is off the CPU.
    cancel::block(&server.ctx, &server.m, s as u32);
    let closer = crate::win32::tid::next_id();
    let close = on_thread(pid, &pipe, closer, move |p| p.call("CloseHandle", &[s]));
    until("the close waits for its turn", || turn::is_queued(pid, closer));
    let mut third = Process::new(pid, &pipe);
    assert_eq!(third.read(s).1, ERROR_INVALID_HANDLE);
    assert_eq!(client.write(c, b"go").0, 1);
    assert_eq!(server.read(s), (1, 0, b"go".to_vec()));
    assert_eq!(returns(&close).0, 1);
    assert_eq!(client.read(c).1, ERROR_BROKEN_PIPE);
    client.call("CloseHandle", &[c]);
}

#[test]
fn wait_named_pipe_in_another_process_ends_when_the_server_makes_an_instance_listen() {
    let pipe = name("listen");
    let (mut server, mut client) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    let s = server.server(0);
    let c = client.open(0);
    let pid = crate::win32::tid::next_id();
    let waiter = crate::win32::tid::next_id();
    // Busy: a new instance ends the wait.
    let wait = on_thread(pid, &pipe, waiter, |p| p.call("WaitNamedPipeA", &[u64::from(NAME), 10_000]));
    until("it waits", || wait_named::is_waiting(pid, waiter));
    let began = std::time::Instant::now();
    let s2 = server.server(0);
    assert_eq!(returns(&wait), (1, 0xdead));
    assert!(began.elapsed() < std::time::Duration::from_secs(5), "woken, not timed out");
    server.call("CloseHandle", &[s2]);
    // Disconnected: the server's ConnectNamedPipe ends it.
    assert_eq!(server.call("DisconnectNamedPipe", &[s]).0, 1);
    let wait = on_thread(pid, &pipe, waiter, |p| p.call("WaitNamedPipeA", &[u64::from(NAME), u64::from(u32::MAX)]));
    until("it waits", || wait_named::is_waiting(pid, waiter));
    let server_pid = server.pid();
    let connecting = crate::win32::tid::next_id();
    let connect = on_thread(server_pid, &pipe, connecting, move |p| p.call("ConnectNamedPipe", &[s, 0]));
    assert_eq!(returns(&wait), (1, 0xdead));
    until("the connect waits", || cancel::is_blocked(server_pid, connecting));
    let mut other = Process::new(pid, &pipe);
    let c2 = other.open(0);
    assert_ne!(c2 as u32, u32::MAX);
    assert_eq!(returns(&connect).0, 1);
    // Every instance gone: ERROR_FILE_NOT_FOUND, at once.
    let wait = on_thread(pid, &pipe, waiter, |p| p.call("WaitNamedPipeA", &[u64::from(NAME), 10_000]));
    until("it waits", || wait_named::is_waiting(pid, waiter));
    for (p, h) in [(&mut other, c2), (&mut client, c), (&mut server, s)] {
        p.call("CloseHandle", &[h]);
    }
    assert_eq!(returns(&wait), (0, ERROR_FILE_NOT_FOUND));
    assert!(!wait_named::waiting(pid));
}

#[test]
fn wait_named_pipe_times_out_with_error_sem_timeout_and_the_pipe_s_default() {
    let pipe = name("timeout");
    let (mut server, mut client, mut waiter) = (Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe), Process::new(crate::win32::tid::next_id(), &pipe));
    assert_eq!(waiter.call("WaitNamedPipeA", &[u64::from(NAME), 100]), (0, ERROR_FILE_NOT_FOUND));
    let s = server.call("CreateNamedPipeA", &[u64::from(NAME), 3, 0, 4, 512, 512, 150, 0]).0;
    assert_eq!(waiter.call("WaitNamedPipeA", &[u64::from(NAME), 100]), (1, 0xdead));
    let c = client.open(0);
    for (timeout, at_least) in [(30, 30), (0, 150)] {
        let began = std::time::Instant::now();
        assert_eq!(waiter.call("WaitNamedPipeA", &[u64::from(NAME), timeout]), (0, 121));
        assert!(began.elapsed() >= std::time::Duration::from_millis(at_least), "waited its timeout");
    }
    client.call("CloseHandle", &[c]);
    server.call("CloseHandle", &[s]);
}

/// A test's look at a queued call (#2017): it waits for its turn only
/// while a holder of its end is not letting go; once the holder let go,
/// or the call left the queue, it does not, whatever moment it is looked
/// at (taken bit by bit, a call between its turn and leaving the queue
/// showed as one waiting).
#[test]
fn a_queued_call_waits_for_its_turn_only_while_its_end_is_held() {
    let pid = kobj::with(|k| k.new_pid(0, false));
    let (holder, queued) = (crate::win32::tid::next_id(), crate::win32::tid::next_id());
    // (No end of the kernel's: an id none has.)
    let object = u64::MAX - u64::from(pid);
    table().held.push((object, Who::of(pid, holder, 4, false)));
    table().queued.push((object, Who::of(pid, queued, 8, true)));
    assert!(waits_for_turn(pid, queued, |_, _| false), "behind the holder");
    assert!(!waits_for_turn(pid, queued, |p, t| (p, t) == (pid, holder)), "behind a holder that is letting go");
    assert!(!waits_for_turn(pid, holder, |_, _| false), "the holder is queued for nothing");
    // The holder let go: still queued, its turn came.
    table().held.retain(|(_, w)| !w.is(pid, holder));
    assert!(is_queued(pid, queued) && over(pid, queued));
    assert!(!waits_for_turn(pid, queued, |_, _| false), "its turn came");
    // It left the queue.
    table().queued.retain(|(_, w)| !w.is(pid, queued));
    assert!(!waits_for_turn(pid, queued, |_, _| false), "it left the queue");
}
