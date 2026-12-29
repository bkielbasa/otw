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
//! closesocket or CloseHandle from another thread (#1715, `bind1246.c
//! cl1715`, run 51361345531; and cx1579's closes), of an overlapped
//! socket: the close returns at once and the call ends (`error`): a
//! stream's recv, WSARecv, recvfrom and send WSAECONNABORTED, a UDP
//! socket's receives and an accept WSAEINTR, a connect WSAENOTSOCK
//! (WSAEINTR after CloseHandle); select 1, its set holding the socket;
//! WSAPoll 1, POLLNVAL; buffers, counts and address lengths untouched.
//! Of a socket made without overlapped I/O the close waits for the call,
//! which goes on. shutdown ends no call.
//!
//! A blocking call notes itself here while it waits (its loop looks at
//! its note each round, before it looks at its socket again); a cancel
//! marks it, and so does closesocket of its socket (#1715), before the
//! socket goes: the call ends with the close's error, and never looks at
//! a new socket given the closed one's value.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What ended a blocking call from another thread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum End {
    /// CancelIoEx or CancelSynchronousIo.
    Cancelled,
    /// closesocket (or CloseHandle: `handle`) of `socket`, a connected
    /// stream socket or not (`stream`) (#1715).
    Closed { socket: u32, stream: bool, handle: bool },
}

/// A blocking call: its thread, its socket, whether the socket was made
/// without overlapped I/O, whether it is a listener (an accept), what
/// ended it.
type Note = (u32, u32, bool, bool, Option<End>);

/// The process's blocking socket calls; whether a close under way is
/// CloseHandle's (`file_handle`); the sockets made without overlapped I/O
/// whose close waits for their calls (and whether CloseHandle's); how
/// many looks the blocked calls took (a test's measure of time going by).
#[derive(Default)]
struct Blocked(Vec<Note>, bool, Vec<(u32, bool)>, u64);

/// The calling thread waits in a blocking call of `socket` (a select of
/// several: each).
pub(super) fn enter(ctx: &ApiContext, memory: &dyn GuestMemory, socket: u32) {
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    let entry = shared.ext.get::<WinSockState>().sockets.get(&socket);
    let synchronous = entry.is_some_and(|entry| entry.synchronous);
    let listener = entry.is_some_and(|entry| matches!(entry.kind, GuestSocket::TcpListener { .. }));
    let blocked = shared.ext.get_mut::<Blocked>();
    blocked.3 += 1;
    if !blocked.0.iter().any(|b| b.0 == thread && b.1 == socket) {
        blocked.0.push((thread, socket, synchronous, listener, None));
    }
}

/// The calling thread's blocking call is over.
pub(super) fn leave(ctx: &ApiContext, memory: &dyn GuestMemory) {
    let thread = memory.current_thread();
    if let Some(blocked) = ctx.shared.borrow_mut().ext.find_mut::<Blocked>() {
        blocked.0.retain(|b| b.0 != thread);
    }
}

/// What ended the calling thread's blocking call, if anything did (its
/// note goes then). A loop looks here before it looks at its socket
/// again: a closed socket's value may be a new socket's by then.
pub(super) fn cancelled(ctx: &ApiContext, memory: &dyn GuestMemory) -> Option<End> {
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    let blocked = shared.ext.find_mut::<Blocked>()?;
    let end = blocked.0.iter().find(|b| b.0 == thread && b.4.is_some())?.4;
    blocked.0.retain(|b| b.0 != thread);
    end
}

/// CancelIoEx(socket, NULL): its blocking calls are cancelled; whether
/// there were any. While a close of a socket made without overlapped I/O
/// waits for them, only an accept is, and only under closesocket
/// (`cx-accept-sync-close-then`: ended, WSAEINTR; `cx-recv-sync-close-then`
/// and every `cl-*-sync-handle-then`: not within 3 s).
pub(super) fn cancel_socket(ctx: &ApiContext, socket: u32) -> bool {
    let closing = ctx.shared.borrow().ext.find::<Blocked>().and_then(|blocked| blocked.2.iter().find(|c| c.0 == socket).map(|c| c.1));
    mark(ctx, End::Cancelled, |b| b.1 == socket && closing.is_none_or(|handle| !handle && b.3))
}

/// CancelSynchronousIo of `thread`: its blocking call of a socket made
/// without overlapped I/O is cancelled; whether it was in one.
pub(super) fn cancel_thread(ctx: &ApiContext, thread: u32) -> bool {
    mark(ctx, End::Cancelled, |b| b.0 == thread && b.2)
}

/// closesocket of `socket`, before its entry goes: of a socket made
/// without overlapped I/O it waits for the other threads' calls of it
/// (`wait_synchronous`); then its blocking calls end (`End::Closed`), and
/// so do the selects and WSAPolls off the CPU that look at it
/// (`select::closed`).
pub(super) fn closing(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32) {
    if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket) {
        return;
    }
    wait_synchronous(ctx, memory, socket);
    let (stream, handle) = {
        let shared = ctx.shared.borrow();
        let stream = shared.ext.get::<WinSockState>().sockets.get(&socket).is_some_and(|entry| matches!(entry.kind, GuestSocket::TcpStream(_)));
        (stream, shared.ext.find::<Blocked>().is_some_and(|blocked| blocked.1))
    };
    let end = End::Closed { socket, stream, handle };
    mark(ctx, end, |b| b.1 == socket);
    super::select::closed(ctx, socket, end);
}

/// CloseHandle of a socket begins (`on`) or is over: a close meanwhile is
/// its (`End::Closed`'s `handle`).
pub(super) fn closing_handle(ctx: &ApiContext, on: bool) {
    ctx.shared.borrow_mut().ext.get_mut::<Blocked>().1 = on;
}

/// The WinSock error a blocking `name` ends with, `end` come
/// (`bind1246.c cl1715`, run 51361345531): a cancel's WSAEINTR; a close's
/// WSAECONNABORTED for a connected stream socket's recv, WSARecv,
/// recvfrom and send, WSAEINTR for a UDP socket's receives and a
/// listener's accept; a connect's WSAENOTSOCK after closesocket, WSAEINTR
/// after CloseHandle.
pub(super) fn error(end: End, name: &str) -> u32 {
    match (end, name) {
        (End::Cancelled, _) => WSAEINTR,
        (End::Closed { handle, .. }, "connect") => if handle { WSAEINTR } else { WSAENOTSOCK },
        (End::Closed { stream: true, .. }, _) => WSAECONNABORTED,
        (End::Closed { .. }, _) => WSAEINTR,
    }
}

fn mark(ctx: &ApiContext, end: End, which: impl Fn(&Note) -> bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let Some(blocked) = shared.ext.find_mut::<Blocked>() else { return false };
    let mut any = false;
    for b in blocked.0.iter_mut().filter(|b| which(b)) {
        b.4.get_or_insert(end);
        any = true;
    }
    // (The call, asleep until something happens to a socket, looks
    // again, #2254.)
    if any {
        super::asleep::tell();
    }
    any
}

/// closesocket (or CloseHandle) of a socket made without overlapped I/O
/// while another thread's call of it waits: the close waits until that
/// call is over, the call going on (`cx-*-sync-close`,
/// `cl-*-sync-handle`: the close had not returned within 1.5 s, the call
/// not ended; a connect that failed on its own let it go), without the
/// process's lock.
fn wait_synchronous(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32) {
    let thread = memory.current_thread();
    let waits = |ctx: &ApiContext| ctx.shared.borrow().ext.find::<Blocked>().is_some_and(|blocked| blocked.0.iter().any(|b| b.0 != thread && b.1 == socket && b.2 && b.4.is_none()));
    if !waits(ctx) {
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let blocked = shared.ext.get_mut::<Blocked>();
        let handle = blocked.1;
        blocked.2.push((socket, handle));
    }
    while waits(ctx) && !crate::win32::sync::ending(ctx, memory) {
        if crate::win32::sync::run_ready_threads(ctx, memory) {
            continue;
        }
        if crate::win32::remote::serve(ctx, memory) {
            continue;
        }
        crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(1)));
    }
    let mut shared = ctx.shared.borrow_mut();
    let blocked = shared.ext.get_mut::<Blocked>();
    if let Some(at) = blocked.2.iter().position(|c| c.0 == socket) {
        blocked.2.remove(at);
    }
}

/// Whether a thread waits in a blocking call of `socket` (a test's look
/// for the probe's 300 ms).
#[cfg(test)]
pub(super) fn is_blocked(ctx: &ApiContext, socket: u32) -> bool {
    ctx.shared.borrow().ext.find::<Blocked>().is_some_and(|blocked| blocked.0.iter().any(|b| b.1 == socket && b.4.is_none()))
}

/// How many looks the blocked calls have taken (a test's look).
#[cfg(test)]
pub(super) fn rounds(ctx: &ApiContext) -> u64 {
    ctx.shared.borrow().ext.find::<Blocked>().map_or(0, |blocked| blocked.3)
}

/// Whether a close of `socket` waits for its calls (a test's look).
#[cfg(test)]
pub(super) fn close_waits(ctx: &ApiContext, socket: u32) -> bool {
    ctx.shared.borrow().ext.find::<Blocked>().is_some_and(|blocked| blocked.2.iter().any(|c| c.0 == socket))
}

#[cfg(test)]
#[path = "blocking_tests.rs"]
mod tests;
