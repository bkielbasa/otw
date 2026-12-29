//! WSAEventSelect, WSAAsyncSelect and WSAEnumNetworkEvents of an AF_UNIX
//! socket (#2175), as `afunix2175.c`'s `events-*` lines saw them (Windows
//! Server 2025 and 2022, x86 and x64 alike), the way `events` has them
//! for a TCP socket:
//!
//! - A listener records FD_ACCEPT for a connection waiting, once until
//!   accept re-enables it (none waiting after: nothing).
//! - A client selected before its connect: the connect fails with
//!   WSAEWOULDBLOCK (the selection made it non-blocking), FD_CONNECT and
//!   FD_WRITE are recorded together, both with 0; a connect to a path
//!   nobody listens on fails with WSAECONNREFUSED itself and records
//!   FD_CONNECT with WSAECONNREFUSED.
//! - A connected socket selected records FD_WRITE at once; data records
//!   FD_READ, not again until a receive re-enables it, then again while
//!   data is left; a peer that shuts its sending side or closes records
//!   FD_CLOSE (0) once.
//! - Selected again, it is told as a TCP socket is (`selection`, #2667:
//!   `sel2667.c`'s `uidle`, `ulisten`, `udata` and `ufin`).
//!
//! The selected sockets are looked at after each of their calls and in
//! the leaf's poll (a peer in another process sends meanwhile).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::selection::{tell, Now};
pub(super) use super::super::selection::{Notify, Selection};
use super::*;

/// Whether `socket` is selected with events.
pub(super) fn selected(socket: &Socket) -> bool {
    socket.selection.as_ref().is_some_and(Selection::selected)
}

/// Look at `handle` now and tell the program what came.
pub(super) fn check_now(ctx: &ApiContext, handle: u32) {
    let notices = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(socket) = shared.ext.find_mut::<Sockets>().and_then(|s| s.sockets.get_mut(&handle)) else { return };
        let look = socket.look();
        let listener = matches!(socket.state, State::Listening(_));
        let now = Now {
            read: look.bytes > 0 && !listener,
            write: look.write,
            bytes: look.bytes,
            pending: look.pending,
            // (A connect that failed is no close: `events-client-missing`
            // 0x10. A reset as a TCP socket's: `events`.)
            close: (look.hup && matches!(socket.state, State::Connected { .. })).then_some(if look.error { conn::WSAECONNABORTED } else { 0 }),
            connect: match socket.state {
                State::Connected { side: 0, .. } => Some(0),
                State::Fresh if socket.failed != 0 => Some(socket.failed),
                _ => None,
            },
        };
        let Some(sel) = socket.selection.as_mut() else { return };
        sel.look(&now)
    };
    tell(ctx, notices);
}

/// WSAEventSelect(s, event, events) and WSAAsyncSelect(s, window,
/// message, events): the selection replaced, the socket non-blocking, what
/// is due now told.
pub(super) fn select(ctx: &ApiContext, handle: u32, notify: Option<Notify>, events: u32) -> Result<u32, u32> {
    let left = {
        let mut shared = ctx.shared.borrow_mut();
        let socket = socket_mut(&mut shared, handle)?;
        socket.nonblocking = true;
        let sel = socket.selection.get_or_insert_with(Selection::new);
        sel.select(notify, events, handle, false);
        let left = sel.left();
        // (What its peer does from now wakes the process: `conn::wake`.)
        socket.watch();
        left
    };
    if let Some(event) = left {
        crate::win32::sync::signal(ctx, event);
    }
    check_now(ctx, handle);
    Ok(0)
}

/// WSAEnumNetworkEvents(s, event, &WSANETWORKEVENTS): the events recorded
/// and their errors (the others' left as they were), the record cleared,
/// `event` unset.
pub(super) fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, event: u32, out: u64) -> Result<u32, u32> {
    socket_mut(&mut ctx.shared.borrow_mut(), handle)?;
    if out == 0 {
        return Err(WSAEINVAL);
    }
    check_now(ctx, handle);
    let mut shared = ctx.shared.borrow_mut();
    let (recorded, errors) = socket_mut(&mut shared, handle)?.selection.get_or_insert_with(Selection::new).enumerate();
    memory.write_u32_at(out, recorded).ok_or(WSAEFAULT)?;
    for (at, error) in errors.iter().enumerate() {
        if recorded & (1 << at) != 0 {
            let _ = memory.write_u32_at(out + 4 + 4 * at as u64, *error);
        }
    }
    if event != 0 {
        crate::win32::sync::reset_event(&mut shared.sync, event);
    }
    Ok(0)
}

/// A call of `handle` ended (`result`): the event it re-enables, an
/// accepted socket selected as its listener is, then a look.
pub(super) fn after_call(ctx: &ApiContext, name: &str, handle: u32, result: &Result<u32, u32>) {
    let accepted = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(sockets) = shared.ext.find_mut::<Sockets>() else { return };
        let Some(sel) = sockets.sockets.get_mut(&handle).and_then(|s| s.selection.as_mut()) else { return };
        match name {
            "recv" | "recvfrom" | "WSARecv" | "WSARecvEx" => sel.reenable(FD_READ),
            "send" | "sendto" | "WSASend" if *result == Err(WSAEWOULDBLOCK) => sel.reenable(FD_WRITE),
            "accept" | "WSAAccept" => sel.reenable(FD_ACCEPT),
            _ => {}
        }
        match (name, result) {
            ("accept" | "WSAAccept", Ok(accepted)) if sel.selected() => {
                let inherited = sel.inherited(*accepted);
                if let Some(socket) = sockets.sockets.get_mut(accepted) {
                    socket.nonblocking = true;
                    socket.selection = Some(inherited);
                    socket.watch();
                }
                Some(*accepted)
            }
            _ => None,
        }
    };
    check_now(ctx, handle);
    if let Some(accepted) = accepted {
        check_now(ctx, accepted);
    }
}

/// The leaf's poll: the selected sockets looked at. (A peer's acts wake
/// the process for it, `conn::wake`: its waits do not come back on a
/// timer for a selection, #2199.)
pub(super) fn poll(ctx: &ApiContext) {
    let handles: Vec<u32> = match ctx.shared.borrow().ext.find::<Sockets>() {
        Some(sockets) => sockets.sockets.iter().filter(|(_, s)| selected(s)).map(|(&h, _)| h).collect(),
        None => return,
    };
    for handle in handles {
        check_now(ctx, handle);
    }
}
