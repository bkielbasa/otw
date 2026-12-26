//! Calls on a synchronous pipe handle wait for one another (#1578). As
//! measured on Windows (`pipe1518.c` round w1577, Server 2025 and 2022,
//! x64 and x86 alike): while a thread is in a blocking ReadFile of an end
//! opened without FILE_FLAG_OVERLAPPED (a server end, a client end, an
//! anonymous pipe's), another thread's ReadFile, WriteFile, PeekNamedPipe,
//! FlushFileBuffers, GetNamedPipeHandleState, GetNamedPipeInfo,
//! SetNamedPipeHandleState, ConnectNamedPipe, DisconnectNamedPipe and
//! CloseHandle of the same end wait until that read is over, then go on
//! as they would have; so do those calls through a duplicate of the
//! handle (the same file object), but CloseHandle of a duplicate, which
//! is not the end's last handle, does not wait. The same behind a blocking
//! ConnectNamedPipe and a WriteFile waiting for room in its reader's
//! buffer: a duplex synchronous pipe read and written by two threads at
//! once does not let the write past the read.
//!
//! A blocking call holds its end (`hold`, where it waits: `cancel::block`,
//! `quota`'s writing) until it is over (`release`); a call of another
//! thread on the same end queues behind it (`gate`) and goes once no call
//! holds it and none queued before it, woken by the release (`kobj::notify`,
//! and `wait_over` for a thread off the CPU), never by napping. A write
//! behind a waiting write goes on into `quota`, which keeps it out of the
//! pipe until the first is done, in the same read that ends the first
//! (`q-anon-two-*`, round q1542): let through only once the first writer
//! woke, it came in after the reader had read on. Overlapped ends, and
//! one thread's calls, go as before.
//!
//! A queued call is in no I/O yet (`pipe1518.c` round k1604, #1604, Server
//! 2025 and 2022, x64 and x86 alike): CancelSynchronousIo of its thread
//! is FALSE with ERROR_NOT_FOUND and the call waits on, then goes as it
//! would have. CancelIoEx(handle, NULL) of the end (through any handle to
//! it) ends the call under way with ERROR_OPERATION_ABORTED and the
//! queued calls that then wait as well (a read: 995; a write that fits, a
//! GetNamedPipeHandleState go: `cancel::cancel`). A CloseHandle of the
//! end's last handle that waits has closed the handle already: the
//! process's other calls of it fail with ERROR_INVALID_HANDLE meanwhile
//! (CancelIoEx too, the call under way left), as `closing` tells. A
//! duplicate closed while a call waits for its turn through it is TRUE at
//! once and closed for the other calls, but the queued call goes through
//! it as it would have (`defer_close`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A thread of a process (and whether `tid` knows it, so that its end
/// tells that the thread is gone).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Who {
    pid: u32,
    thread: u32,
    known: bool,
    /// A WriteFile (holding, or queued): a write waiting for room holds
    /// its end from the calls but another write, which waits behind it in
    /// the pipe (`quota`) as before.
    write: bool,
    /// The handle its call was made through.
    handle: u32,
}

impl Who {
    fn of(pid: u32, thread: u32, handle: u32, write: bool) -> Self {
        Self { pid, thread, known: crate::win32::tid::alive(thread), write, handle }
    }

    fn is(&self, pid: u32, thread: u32) -> bool {
        self.pid == pid && self.thread == thread
    }

    fn alive(&self) -> bool {
        !self.known || crate::win32::tid::alive(self.thread)
    }
}

#[derive(Default)]
struct Table {
    /// The ends a blocking call is under way on, and by whom.
    held: Vec<(u64, Who)>,
    /// The calls waiting for an end, in the order they came.
    queued: Vec<(u64, Who)>,
    /// The CloseHandle calls of an end's last handle that wait for their
    /// turn (the handle closed for the process's other calls meanwhile).
    closing: Vec<Who>,
    /// The handles closed while calls waited for their turn through them
    /// (`defer_close`): by whom, and the calls' threads.
    deferred: Vec<(Who, Vec<Who>)>,
}

static TABLE: std::sync::Mutex<Table> = std::sync::Mutex::new(Table { held: Vec::new(), queued: Vec::new(), closing: Vec::new(), deferred: Vec::new() });

/// How many handles `closing` and `deferred` hold (most calls need not look).
static CLOSINGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn table() -> std::sync::MutexGuard<'static, Table> {
    TABLE.lock().unwrap_or_else(|p| p.into_inner())
}

fn count_closings(t: &Table) {
    CLOSINGS.store(t.closing.len() + t.deferred.len(), std::sync::atomic::Ordering::Relaxed);
}

/// At most this long in place between looks if a wake is missed (tests:
/// only the wake).
const FALLBACK: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 10_000 } else { 50 });

/// The calling thread's blocking call on `handle` holds the handle's end
/// (a synchronous one) until `release`.
pub(super) fn hold(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32, write: bool) {
    let (pid, thread) = (pid(ctx), memory.current_thread());
    let Some((object, _)) = kobj::with(|k| k.synchronous_pipe_end(pid, handle)) else { return };
    let mut t = table();
    if !t.held.iter().any(|(o, w)| *o == object && w.is(pid, thread)) {
        t.held.push((object, Who::of(pid, thread, handle, write)));
    }
}

/// The calling thread's blocking call is over: the calls queued behind it
/// look again.
pub(super) fn release(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let (pid, thread) = (pid(ctx), memory.current_thread());
    let released = {
        let mut t = table();
        let before = t.held.len();
        t.held.retain(|(_, w)| !w.is(pid, thread));
        t.held.len() != before
    };
    if released {
        kobj::notify();
    }
}

/// Whether thread `thread` of `pid` may make its call on `object` now:
/// no other thread's call holds it, and none queued before it. (Calls of
/// threads gone are forgotten.)
fn may_go(t: &mut Table, object: u64, pid: u32, thread: u32, write: bool) -> bool {
    t.held.retain(|(_, w)| w.alive());
    t.queued.retain(|(_, w)| w.alive());
    t.closing.retain(Who::alive);
    count_closings(t);
    let held = t.held.iter().any(|(o, w)| *o == object && !w.is(pid, thread) && !(w.write && write));
    let mine = t.held.iter().any(|(o, w)| *o == object && w.is(pid, thread));
    let ahead = t.queued.iter().take_while(|(_, w)| !w.is(pid, thread)).any(|(o, _)| *o == object);
    mine || (!held && !ahead)
}

/// The calls that wait for one under way on the same synchronous end.
fn queues(name: &str) -> bool {
    matches!(
        name,
        "ReadFile"
            | "WriteFile"
            | "PeekNamedPipe"
            | "FlushFileBuffers"
            | "GetNamedPipeHandleStateW"
            | "GetNamedPipeHandleStateA"
            | "GetNamedPipeInfo"
            | "SetNamedPipeHandleState"
            | "ConnectNamedPipe"
            | "DisconnectNamedPipe"
            | "TransactNamedPipe"
            | "CloseHandle"
    )
}

/// Before call `name` of handle `handle`: None, it goes on; Some(None),
/// its thread came off the CPU to wait for its turn (the call is made
/// again); Some(Some(code)), it fails (its process ends).
pub(super) fn gate(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, handle: u32) -> Option<Option<u32>> {
    if !queues(name) {
        return None;
    }
    let (pid, thread) = (pid(ctx), memory.current_thread());
    let (object, handles) = kobj::with(|k| k.synchronous_pipe_end(pid, handle))?;
    // (Closing a handle that is not the end's last does not wait.)
    if name == "CloseHandle" && handles > 1 {
        return None;
    }
    let write = name == "WriteFile";
    let leave = |pid: u32, thread: u32| {
        let mut t = table();
        t.queued.retain(|(_, w)| !w.is(pid, thread));
        t.closing.retain(|w| !w.is(pid, thread));
        count_closings(&t);
    };
    {
        let mut t = table();
        if may_go(&mut t, object, pid, thread, write) {
            drop(t);
            leave(pid, thread);
            return None;
        }
        if !t.queued.iter().any(|(_, w)| w.is(pid, thread)) {
            t.queued.push((object, Who::of(pid, thread, handle, write)));
        }
        // (The last handle's CloseHandle has closed it meanwhile.)
        if name == "CloseHandle" && !t.closing.iter().any(|w| w.is(pid, thread)) {
            t.closing.push(Who::of(pid, thread, handle, false));
            count_closings(&t);
        }
    }
    if sync::off_cpu_for_pipe(ctx, memory, u32::MAX) {
        return Some(None);
    }
    let went = wait_in_place(ctx, memory, None, || may_go(&mut table(), object, pid, thread, write));
    leave(pid, thread);
    (went != Some(true)).then_some(Some(ERROR_OPERATION_ABORTED))
}

/// A thread that cannot come off the CPU waits where it is until `done`
/// (Some(true)), `deadline` (Some(false)) or its process ends (None): the
/// other threads of its process run meanwhile, what other processes ask
/// of it is served, and it looks again at each change (`kobj::notify`).
pub(super) fn wait_in_place(ctx: &ApiContext, memory: &mut dyn GuestMemory, deadline: Option<std::time::Instant>, mut done: impl FnMut() -> bool) -> Option<bool> {
    loop {
        let generation = kobj::generation();
        if done() {
            return Some(true);
        }
        let now = std::time::Instant::now();
        if deadline.is_some_and(|d| now >= d) {
            return Some(false);
        }
        if sync::ending(ctx, memory) {
            return None;
        }
        if sync::run_ready_threads(ctx, memory) {
            continue;
        }
        crate::win32::remote::serve(ctx, memory);
        let wait = deadline.map_or(FALLBACK, |d| FALLBACK.min(d - now));
        crate::kernel::lock::unlocked(|| kobj::wait_change(generation, wait));
    }
}

/// Whether thread `thread` of `pid`, off the CPU queued for an end, may go.
pub(super) fn over(pid: u32, thread: u32) -> bool {
    let mut t = table();
    let Some(&(object, who)) = t.queued.iter().find(|(_, w)| w.is(pid, thread)) else { return false };
    may_go(&mut t, object, pid, thread, who.write)
}

/// Whether a thread of `pid` is queued for an end.
pub(super) fn waiting(pid: u32) -> bool {
    table().queued.iter().any(|(_, w)| w.pid == pid)
}

/// Whether thread `thread` of `pid` waits for its turn.
pub(super) fn is_queued(pid: u32, thread: u32) -> bool {
    table().queued.iter().any(|(_, w)| w.is(pid, thread))
}

/// Whether thread `thread` of `pid` waits for its turn: queued, not let
/// go, and behind no holder of its end that `ending` (process, thread)
/// says is about to let it go. All in one hold of the table (a test's
/// look): taken bit by bit, a thread that left the queue between the
/// looks showed as one queued that may not go (#2017), and a holder that
/// let go between them as one that holds and is not ending.
#[cfg(test)]
pub(super) fn waits_for_turn(pid: u32, thread: u32, ending: impl Fn(u32, u32) -> bool) -> bool {
    let mut t = table();
    let Some(&(object, who)) = t.queued.iter().find(|(_, w)| w.is(pid, thread)) else { return false };
    if may_go(&mut t, object, pid, thread, who.write) {
        return false;
    }
    !t.held.iter().any(|(o, w)| *o == object && !w.is(pid, thread) && ending(w.pid, w.thread))
}

/// Whether thread `thread` of `pid` holds an end (a test's look: a
/// blocking write shows in its pipe a moment before it holds its end).
#[cfg(test)]
pub(super) fn holds(pid: u32, thread: u32) -> bool {
    table().held.iter().any(|(_, w)| w.is(pid, thread))
}

/// The threads of `pid` queued for end `object` (CancelIoEx's, #1604).
pub(super) fn queued_on(pid: u32, object: u64) -> Vec<u32> {
    table().queued.iter().filter(|(o, w)| *o == object && w.pid == pid).map(|(_, w)| w.thread).collect()
}

/// Whether call `name` of `handle` by the calling thread finds the handle
/// closed: another thread's CloseHandle of it waits for its turn, or
/// closed it while a call of a third waited for its turn through it
/// (`defer_close`, #1604).
pub(super) fn closing(ctx: &ApiContext, memory: &dyn GuestMemory, name: &str, handle: u32) -> bool {
    if !(queues(name) || matches!(name, "CancelIo" | "CancelIoEx")) || CLOSINGS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return false;
    }
    let (pid, thread) = (pid(ctx), memory.current_thread());
    let mut t = table();
    // (The call under way, made again after its thread came off the CPU,
    // goes on through it: the close waits for it, #2231.)
    if t.held.iter().any(|(_, w)| w.is(pid, thread) && w.handle == handle) {
        return false;
    }
    t.closing.retain(Who::alive);
    count_closings(&t);
    let closed = |w: &Who| w.handle == handle && w.pid == pid;
    // (A call that holds the end or waits for its turn, made again after
    // its thread came off the CPU, came before the close: it goes on. Refused,
    // it left its end held for good, and the close waited for ever: mintty's
    // window stayed after bash's `exit`, #2210.)
    if t.held.iter().chain(&t.queued).any(|(_, w)| w.is(pid, thread) && w.handle == handle) {
        return false;
    }
    t.closing.iter().any(|w| closed(w) && w.thread != thread) || t.deferred.iter().any(|(w, users)| closed(w) && !users.iter().any(|u| u.thread == thread))
}

/// CloseHandle of `handle`, not its end's last, by the calling thread
/// while calls of the process's other threads wait for their turn through
/// it (`pipe1518.c k-read-*-closedup`, #1604): closed for every other call
/// at once (TRUE), the calls queued go through it as Windows' hold the
/// file object, and it is closed once they are over (`closes_due`).
/// Whether it was put off so.
pub(super) fn defer_close(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) -> bool {
    let (pid, thread) = (pid(ctx), memory.current_thread());
    let Some((_, handles)) = kobj::with(|k| k.synchronous_pipe_end(pid, handle)) else { return false };
    let mut t = table();
    let users: Vec<Who> = t.queued.iter().filter(|(_, w)| w.pid == pid && w.handle == handle && w.thread != thread).map(|&(_, w)| w).collect();
    if handles < 2 || users.is_empty() || t.deferred.iter().any(|(w, _)| w.pid == pid && w.handle == handle) {
        return false;
    }
    t.deferred.push((Who::of(pid, thread, handle, false), users));
    count_closings(&t);
    true
}

/// The calling thread's call is over: the handles closed while it waited
/// for its turn through them (`defer_close`) that no call uses now, to be
/// closed.
pub(super) fn closes_due(ctx: &ApiContext, memory: &dyn GuestMemory) -> Vec<u32> {
    if CLOSINGS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    let (pid, thread) = (pid(ctx), memory.current_thread());
    let mut t = table();
    let busy = t.queued.iter().chain(&t.held).any(|(_, w)| w.is(pid, thread));
    let mut due = Vec::new();
    t.deferred.retain_mut(|(w, users)| {
        if w.pid == pid && !busy {
            users.retain(|u| u.thread != thread);
        }
        users.retain(Who::alive);
        let over = w.pid == pid && users.is_empty();
        if over {
            due.push(w.handle);
        }
        !over
    });
    count_closings(&t);
    due
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
