//! CancelSynchronousIo of a thread, and CancelIoEx(handle, NULL), of a
//! blocking pipe ReadFile (also TransactNamedPipe's and CallNamedPipe's
//! read) or ConnectNamedPipe (#1571); a blocking WriteFile waiting for
//! room is `quota`'s. As measured on Windows (`pipe1518.c` round d1571):
//! the blocked call fails with ERROR_OPERATION_ABORTED and the pipe is as
//! it was (what is written after it is read by the next read; a server
//! end whose connect was cancelled still listens); a thread in no such
//! call, ERROR_NOT_FOUND.
//!
//! A blocked call notes its thread here (in `kobj`'s lock's stead a lock
//! of its own: a call made again after its thread came off the CPU finds
//! its note, a canceller in another context of the process does too);
//! the canceller marks it and ends the thread's nap, and the call, made
//! again or looking again, fails.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[derive(Debug)]
struct Blocked {
    pid: u32,
    thread: u32,
    handle: u32,
    /// The end its handle is to (CancelIoEx through another handle to
    /// it, #1604).
    object: Option<u64>,
    /// Opened with FILE_FLAG_OVERLAPPED: CancelSynchronousIo does not
    /// find the call, whose thread waits for its own event outside the
    /// I/O (`pipe2490.c wait`: `bs.r.5=io y0=0,1168 j0=stuck`, #2490).
    overlapped: bool,
    cancelled: bool,
    /// It has what it waited for and is about to return: no cancel finds
    /// it (`read_done`, #2640).
    over: bool,
    /// How many times the call has looked and waited on (a test tells a
    /// call that waits for good from one woken but not yet run).
    #[cfg(test)]
    looks: u32,
}

static BLOCKED: std::sync::Mutex<Vec<Blocked>> = std::sync::Mutex::new(Vec::new());

fn blocked() -> std::sync::MutexGuard<'static, Vec<Blocked>> {
    BLOCKED.lock().unwrap_or_else(|p| p.into_inner())
}

/// The threads whose call waited for its turn on an end CancelIoEx was
/// given meanwhile (#1604): the call fails with ERROR_OPERATION_ABORTED
/// if it comes to wait (`block`); one that does not (a write that fits)
/// goes, and the mark goes with the call (`undoom`).
static DOOMED: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());

fn doomed() -> std::sync::MutexGuard<'static, Vec<(u32, u32)>> {
    DOOMED.lock().unwrap_or_else(|p| p.into_inner())
}

/// The calling thread's call is over: a CancelIoEx's mark on it goes,
/// unless it still waits for its turn (off the CPU, made again later).
pub(super) fn undoom(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let (pid, thread) = me(ctx, memory);
    if !doomed().contains(&(pid, thread)) || turn::is_queued(pid, thread) {
        return;
    }
    doomed().retain(|&x| x != (pid, thread));
}

fn me(ctx: &ApiContext, memory: &dyn GuestMemory) -> (u32, u32) {
    (pid(ctx), memory.current_thread())
}

/// The calling thread waits in a blocking call on `handle`.
pub(super) fn block(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) {
    // (It holds its end meanwhile: another thread's call of it waits, #1578.)
    turn::hold(ctx, memory, handle, false);
    let (pid, thread) = me(ctx, memory);
    let (object, overlapped) = kobj::with(|k| (k.object_id(pid, handle), k.pipe_signaled(pid, handle).is_some() && !k.is_synchronous(pid, handle)));
    // (Queued when CancelIoEx was given its end: cancelled as it waits.)
    let cancelled = {
        let mut d = doomed();
        let before = d.len();
        d.retain(|&x| x != (pid, thread));
        d.len() != before
    };
    let mut b = blocked();
    match b.iter_mut().find(|x| x.pid == pid && x.thread == thread) {
        Some(x) => {
            x.handle = handle;
            x.object = object.or(x.object);
            x.cancelled |= cancelled;
            x.over = false;
            #[cfg(test)]
            {
                x.looks += 1;
            }
        }
        None => b.push(Blocked {
            pid,
            thread,
            handle,
            object,
            overlapped,
            cancelled,
            over: false,
            #[cfg(test)]
            looks: 1,
        }),
    }
}

/// The blocking read of thread `thread` of `pid` has its answer, taken from
/// the pipe in the hold of the shared objects this is called in
/// (`handed::take_blocking`): from that moment no cancel finds it, though
/// its thread has yet to return (`unblock`). Its note told only by
/// `unblock`, a cancel between the two said it had cancelled a read that
/// then ended with its bytes (#2640).
pub(super) fn read_done((pid, thread): (u32, u32)) {
    if let Some(x) = blocked().iter_mut().find(|x| x.pid == pid && x.thread == thread) {
        x.over = true;
    }
}

/// Whether the calling thread's blocking call was cancelled; if so, its
/// note goes.
pub(super) fn cancelled(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    let (pid, thread) = me(ctx, memory);
    let b = blocked();
    let Some(at) = b.iter().position(|x| x.pid == pid && x.thread == thread) else { return false };
    if !b[at].cancelled {
        return false;
    }
    let handle = b[at].handle;
    drop(b);
    sync::asleep::read_over(ctx, thread);
    file_event::waited(ctx, handle);
    // (Its end goes first, its note after: at no moment is the end held
    // by a call that no longer shows as cancelled, which a test looking
    // between the two took for one still waiting.)
    turn::release(ctx, memory);
    blocked().retain(|x| x.pid != pid || x.thread != thread);
    true
}

/// The calling thread's blocking call is over.
pub(super) fn unblock(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let (pid, thread) = me(ctx, memory);
    let noted = {
        let mut b = blocked();
        let at = b.iter().position(|x| x.pid == pid && x.thread == thread);
        at.map(|at| b.remove(at).handle)
    };
    if let Some(handle) = noted {
        file_event::waited(ctx, handle);
    }
    sync::asleep::read_over(ctx, thread);
    turn::release(ctx, memory);
}

/// Whether thread `thread` of `pid` is in a blocking call noted here,
/// cancelled or not.
pub(super) fn is_noted(pid: u32, thread: u32) -> bool {
    blocked().iter().any(|x| x.pid == pid && x.thread == thread)
}

/// CancelIoEx(handle, NULL): the calls of this process queued for the
/// end of `handle` are cancelled if they come to wait (#1604). Before the
/// calls under way are, which, ending, let the queued ones go.
pub fn doom_queued(ctx: &ApiContext, handle: u32) {
    let me = pid(ctx);
    let Some(object) = kobj::with(|k| k.object_id(me, handle)) else { return };
    let queued = turn::queued_on(me, object);
    let mut d = doomed();
    for queued in queued {
        if !d.contains(&(me, queued)) {
            d.push((me, queued));
        }
    }
}

/// Cancel this process's blocking pipe reads and connects, on `handle`
/// (CancelIoEx with no OVERLAPPED: through any handle to its end, the
/// queued calls `doom_queued` first, #1604) or of `thread`
/// (CancelSynchronousIo: not a call queued, which is in no I/O yet, nor
/// one of a handle opened with FILE_FLAG_OVERLAPPED).
/// Whether any was under way.
pub fn cancel(ctx: &ApiContext, handle: Option<u32>, thread: Option<u32>) -> bool {
    let me = pid(ctx);
    let object = handle.and_then(|h| kobj::with(|k| k.object_id(me, h)));
    // (A read a write has done meanwhile is over, #2495.)
    let done = handed::done_threads(me);
    let woken: Vec<u32> = blocked()
        .iter_mut()
        .filter(|x| !x.cancelled && !x.over && x.pid == me && !done.contains(&x.thread) && handle.is_none_or(|h| h == x.handle || (object.is_some() && x.object == object)) && thread.is_none_or(|t| t == x.thread && !x.overlapped))
        .map(|x| {
            x.cancelled = true;
            x.thread
        })
        .collect();
    // (What is written from now on is not theirs.)
    handed::forget_threads(me, &woken);
    for &thread in &woken {
        sync::end_nap(ctx, thread);
    }
    if !woken.is_empty() {
        kobj::notify();
    }
    !woken.is_empty()
}

/// A blocking ConnectNamedPipe of server end `handle` of `pipe` waits for
/// a client: TRUE once one came, FALSE with ERROR_OPERATION_ABORTED when
/// cancelled or its process ends; None when its thread came off the CPU
/// (the call is made again: `State::connecting`). Off the CPU, or where it
/// stands, it waits until one of those comes, not on a timer (#2231).
pub(super) fn connect_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, pipe: u64) -> Option<Result<(), u32>> {
    loop {
        woken::forget(ctx, memory);
        if cancelled(ctx, memory) {
            return Some(Err(ERROR_OPERATION_ABORTED));
        }
        if kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.connected)) {
            unblock(ctx, memory);
            return Some(Ok(()));
        }
        block(ctx, memory, handle);
        if woken::off_cpu(ctx, memory, woken::Until::Connected(pipe), u32::MAX) {
            return None;
        }
        if !woken::wait_here(ctx, memory, woken::Until::Connected(pipe), u32::MAX) {
            unblock(ctx, memory);
            return Some(Err(ERROR_OPERATION_ABORTED));
        }
        // (Its pipe gone meanwhile, its last handle closed some way that
        // does not wait for the call: it ends.)
        if kobj::with(|k| !k.pipes.contains_key(&pipe)) {
            unblock(ctx, memory);
            return Some(Err(ERROR_OPERATION_ABORTED));
        }
    }
}

/// Whether the blocking pipe read or connect of thread `thread` of `pid`
/// was cancelled and has not yet returned (`woken`'s look).
pub(super) fn is_cancelled_blocked(pid: u32, thread: u32) -> bool {
    blocked().iter().any(|x| x.pid == pid && x.thread == thread && x.cancelled)
}

/// Whether thread `thread` of process `pid` waits in a blocking pipe read
/// or connect (a test's look for the probe's Sleep(200)).
#[cfg(test)]
pub(super) fn is_blocked(pid: u32, thread: u32) -> bool {
    blocked().iter().any(|x| x.pid == pid && x.thread == thread && !x.cancelled && !x.over)
}

/// How many times the blocking pipe read or connect of thread `thread` of
/// `pid` has looked and waited on (0: it waits in none), and whether it
/// waits uncancelled now, in one look (a test's).
#[cfg(test)]
pub(super) fn looks(pid: u32, thread: u32) -> (u32, bool) {
    blocked().iter().find(|x| x.pid == pid && x.thread == thread).map_or((0, false), |x| (x.looks, !x.cancelled && !x.over))
}

#[cfg(test)]
#[path = "cancel_tests.rs"]
mod tests;
