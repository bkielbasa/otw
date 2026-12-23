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
    cancelled: bool,
}

static BLOCKED: std::sync::Mutex<Vec<Blocked>> = std::sync::Mutex::new(Vec::new());

fn blocked() -> std::sync::MutexGuard<'static, Vec<Blocked>> {
    BLOCKED.lock().unwrap_or_else(|p| p.into_inner())
}

fn me(ctx: &ApiContext, memory: &dyn GuestMemory) -> (u32, u32) {
    (pid(ctx), memory.current_thread())
}

/// The calling thread waits in a blocking call on `handle`.
pub(super) fn block(ctx: &ApiContext, memory: &dyn GuestMemory, handle: u32) {
    // (It holds its end meanwhile: another thread's call of it waits, #1578.)
    turn::hold(ctx, memory, handle, false);
    let (pid, thread) = me(ctx, memory);
    let mut b = blocked();
    match b.iter_mut().find(|x| x.pid == pid && x.thread == thread) {
        Some(x) => x.handle = handle,
        None => b.push(Blocked { pid, thread, handle, cancelled: false }),
    }
}

/// Whether the calling thread's blocking call was cancelled; if so, its
/// note goes.
pub(super) fn cancelled(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    let (pid, thread) = me(ctx, memory);
    let mut b = blocked();
    let Some(at) = b.iter().position(|x| x.pid == pid && x.thread == thread) else { return false };
    if !b[at].cancelled {
        return false;
    }
    b.remove(at);
    drop(b);
    turn::release(ctx, memory);
    true
}

/// The calling thread's blocking call is over.
pub(super) fn unblock(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let (pid, thread) = me(ctx, memory);
    blocked().retain(|x| x.pid != pid || x.thread != thread);
    turn::release(ctx, memory);
}

/// Cancel this process's blocking pipe reads and connects, on `handle`
/// (CancelIoEx with no OVERLAPPED) or of `thread` (CancelSynchronousIo).
/// Whether any was.
pub fn cancel(ctx: &ApiContext, handle: Option<u32>, thread: Option<u32>) -> bool {
    let me = pid(ctx);
    let woken: Vec<u32> = blocked()
        .iter_mut()
        .filter(|x| !x.cancelled && x.pid == me && handle.is_none_or(|h| h == x.handle) && thread.is_none_or(|t| t == x.thread))
        .map(|x| {
            x.cancelled = true;
            x.thread
        })
        .collect();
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
/// (the call is made again: `State::connecting`).
pub(super) fn connect_wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, pipe: u64) -> Option<Result<(), u32>> {
    loop {
        if cancelled(ctx, memory) {
            return Some(Err(ERROR_OPERATION_ABORTED));
        }
        if kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.connected)) {
            unblock(ctx, memory);
            return Some(Ok(()));
        }
        block(ctx, memory, handle);
        // Off the CPU while it waits, if it can (the call is made again).
        if sync::nap_off_cpu(ctx, memory, 5) {
            return None;
        }
        if !nap(ctx, memory) {
            unblock(ctx, memory);
            return Some(Err(ERROR_OPERATION_ABORTED));
        }
    }
}

/// Whether thread `thread` of process `pid` waits in a blocking pipe read
/// or connect (a test's look for the probe's Sleep(200)).
#[cfg(test)]
pub(super) fn is_blocked(pid: u32, thread: u32) -> bool {
    blocked().iter().any(|x| x.pid == pid && x.thread == thread && !x.cancelled)
}
