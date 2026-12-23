//! CancelIoEx(socket, NULL) and CancelSynchronousIo of a thread blocked
//! in a socket's call (#1579), as `bind1246.c cx1579` saw it on Windows
//! Server 2025 and 2022, 64-bit and 32-bit alike (run 51346402142):
//!
//! - CancelIoEx(s, NULL) from another thread: TRUE; the blocked recv,
//!   WSARecv, recvfrom, accept, connect, send (waiting for room) or select
//!   fails with WSAEINTR at once (WSARecv's count left as it was; ReadFile
//!   of a socket without overlapped I/O ERROR_OPERATION_ABORTED, 0
//!   bytes). The socket is as it was: what comes after is received, a
//!   send goes, accept takes the next connection, connect connects; the
//!   cancelled send's byte still reaches the peer. Nothing under way:
//!   FALSE, the last error left as it was.
//! - CancelSynchronousIo of the thread: of a socket made without
//!   WSA_FLAG_OVERLAPPED the same (TRUE, WSAEINTR); of one made by
//!   `socket` (overlapped) FALSE with ERROR_NOT_FOUND, the call goes on.
//!
//! A blocking call notes itself here while it waits (its loop looks at
//! its note each round); a cancel marks it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The process's blocking socket calls: thread, socket, whether the
/// socket was made without overlapped I/O, cancelled.
#[derive(Default)]
struct Blocked(Vec<(u32, u32, bool, bool)>);

/// The calling thread waits in a blocking call of `socket` (a select of
/// several: each).
pub(super) fn enter(ctx: &ApiContext, memory: &dyn GuestMemory, socket: u32) {
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    let synchronous = shared.ext.get::<WinSockState>().sockets.get(&socket).is_some_and(|entry| entry.synchronous);
    let blocked = shared.ext.get_mut::<Blocked>();
    if !blocked.0.iter().any(|b| b.0 == thread && b.1 == socket) {
        blocked.0.push((thread, socket, synchronous, false));
    }
}

/// The calling thread's blocking call is over.
pub(super) fn leave(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let thread = memory.current_thread();
    if let Some(blocked) = ctx.shared.borrow_mut().ext.find_mut::<Blocked>() {
        blocked.0.retain(|b| b.0 != thread);
    }
}

/// Whether the calling thread's blocking call was cancelled (its note
/// goes then).
pub(super) fn cancelled(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    let Some(blocked) = shared.ext.find_mut::<Blocked>() else { return false };
    let cancelled = blocked.0.iter().any(|b| b.0 == thread && b.3);
    if cancelled {
        blocked.0.retain(|b| b.0 != thread);
    }
    cancelled
}

/// CancelIoEx(socket, NULL): its blocking calls are cancelled; whether
/// there were any.
pub(super) fn cancel_socket(ctx: &ApiContext, socket: u32) -> bool {
    mark(ctx, |b| b.1 == socket)
}

/// CancelSynchronousIo of `thread`: its blocking call of a socket made
/// without overlapped I/O is cancelled; whether it was in one.
pub(super) fn cancel_thread(ctx: &ApiContext, thread: u32) -> bool {
    mark(ctx, |b| b.0 == thread && b.2)
}

fn mark(ctx: &ApiContext, which: impl Fn(&(u32, u32, bool, bool)) -> bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let Some(blocked) = shared.ext.find_mut::<Blocked>() else { return false };
    let mut any = false;
    for b in blocked.0.iter_mut().filter(|b| which(b)) {
        b.3 = true;
        any = true;
    }
    any
}

/// Whether a thread waits in a blocking call of `socket` (a test's look
/// for the probe's 300 ms).
#[cfg(test)]
pub(super) fn is_blocked(ctx: &ApiContext, socket: u32) -> bool {
    ctx.shared.borrow().ext.find::<Blocked>().is_some_and(|blocked| blocked.0.iter().any(|b| b.1 == socket && !b.3))
}

#[cfg(test)]
#[path = "blocking_tests.rs"]
mod tests;
