//! ConnectEx and DisconnectEx (#1531), as `bind1246.c ex1531` saw them:
//!
//! - ConnectEx of a bound TCP socket pends, then ends when the connection
//!   is made (its first data sent: the bytes) or refused
//!   (STATUS_CONNECTION_REFUSED, ERROR_CONNECTION_REFUSED; WSAECONNREFUSED
//!   by WSAGetOverlappedResult). The socket keeps its name and may
//!   ConnectEx again. A socket not bound, or of UDP, is WSAEINVAL; one
//!   connected WSAEISCONN.
//! - DisconnectEx of a connected socket sends its FIN and pends, ending at
//!   once with success; sends after are WSAESHUTDOWN, a second DisconnectEx
//!   pends and succeeds again. With TF_REUSE_SOCKET the socket is bound and
//!   not connected after, and ConnectEx connects it again. Flags but that
//!   one are WSAEINVAL (Internal untouched); a socket not connected
//!   WSAENOTCONN.
//!
//! The connection is made from the port the socket was bound to: the one
//! getsockname said before, and the peer sees (#1548).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::super::retry;
use std::ops::ControlFlow;

const STATUS_CONNECTION_REFUSED: u64 = 0xC000_0236;
/// A connection no answer came for (`bind1246.c ra1575`
/// `blackhole-connectex`, #1549): GetQueuedCompletionStatus
/// ERROR_SEM_TIMEOUT, WSAGetOverlappedResult WSAETIMEDOUT.
const STATUS_IO_TIMEOUT: u64 = 0xC000_00B5;
/// From a port with a connection to the peer already, live or in
/// TIME_WAIT (`ra-tw-connectex`, `tf1547`'s `ex-tf-reuse-connect`, #1575):
/// ERROR_DUP_NAME, WSAEADDRINUSE.
const STATUS_ADDRESS_ALREADY_EXISTS: u64 = 0xC000_020A;
/// To 0.0.0.0, a broadcast or a multicast address (`ra-unreach
/// zero-connectex`, #1549): ERROR_INVALID_NETNAME, WSAEADDRNOTAVAIL.
const STATUS_INVALID_ADDRESS_COMPONENT: u64 = 0xC000_0207;
/// To an address with no route (`ra-unreach net0-connectex`, #1549):
/// ERROR_NETWORK_UNREACHABLE, WSAENETUNREACH.
const STATUS_NETWORK_UNREACHABLE: u64 = 0xC000_023C;
/// A host the network says is not there: no address on the runner made
/// one (#1549), so ERROR_HOST_UNREACHABLE and WSAEHOSTUNREACH are not
/// measured.
const STATUS_HOST_UNREACHABLE: u64 = 0xC000_023D;
const TF_REUSE_SOCKET: u32 = 0x02;

/// How long a connection the platform refused in the call (one whose
/// connect waits, `start_connect`) is under way all the same: the
/// network's answer takes a round trip, and a CancelIoEx or closesocket
/// made right after the call ends it first, as on Windows (whose refusal
/// on loopback takes seconds).
const ANSWER: Duration = Duration::from_millis(20);

/// How long a ConnectEx of a socket DisconnectEx(TF_REUSE_SOCKET) let go
/// tries its connection again while the host says its address is in use,
/// and how often (#1677): the host lets go of the old connection from the
/// same port to the same peer only once the peer has acknowledged its
/// FIN, which can come after DisconnectEx ended (macOS: the old connection
/// still in LAST_ACK, connect EADDRINUSE). Windows connects it.
pub(super) const REUSED_WAIT: Duration = Duration::from_millis(1000);
const AGAIN: Duration = Duration::from_millis(2);

/// Whether a ConnectEx's connection is tried again: the socket's (the
/// connect's error, if it failed) after `waited`.
pub(super) fn again(reused: bool, failed: Option<u32>, waited: Duration) -> bool {
    reused && failed == Some(WSAEADDRINUSE) && waited < REUSED_WAIT
}

/// A ConnectEx under way.
pub(in super::super) struct Connect {
    /// Refused in the call: the error, and when.
    failed: Option<(u32, Instant)>,
    /// The data to send first (address, whole, #1979; length).
    data: (u64, u32),
}

/// The NTSTATUS of a connection that failed with a WinSock error.
fn connect_status(error: u32) -> u64 {
    match error {
        WSAETIMEDOUT => STATUS_IO_TIMEOUT,
        WSAECONNRESET => STATUS_CONNECTION_RESET,
        WSAEADDRINUSE => STATUS_ADDRESS_ALREADY_EXISTS,
        WSAEADDRNOTAVAIL => STATUS_INVALID_ADDRESS_COMPONENT,
        WSAENETUNREACH => STATUS_NETWORK_UNREACHABLE,
        WSAEHOSTUNREACH => STATUS_HOST_UNREACHABLE,
        _ => STATUS_CONNECTION_REFUSED,
    }
}

/// ConnectEx(socket, name, its length, data, its length, &sent,
/// overlapped): FALSE.
pub(super) fn connect_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    connect_ex_timed(ctx, memory, args, count, &super::super::retry::Running::new())
}

/// `connect_ex`, the tries' pauses timed by `clock` (tests give theirs).
pub(super) fn connect_ex_timed(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize, clock: &dyn super::super::retry::Clock) -> ApiOutcome {
    // (The name, the data and the OVERLAPPED whole, #1979.)
    let (socket, overlapped, name) = (args[0], whole_arg(ctx, args, 6), whole_arg(ctx, args, 1));
    if unix::is_unix(&ctx.shared.borrow(), socket) {
        return unix_connect_ex(ctx, memory, args, count);
    }
    let bound = {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<WinSockState>();
        let Some(entry) = state.sockets.get(&socket) else {
            drop(shared);
            return error(ctx, WSAENOTSOCK, 0, count);
        };
        match entry.kind {
            GuestSocket::TcpStream(_) => Err(WSAEISCONN),
            GuestSocket::TcpListener { .. } if !shared.ext.find::<Ex>().is_some_and(|ex| ex.listening.contains(&socket)) => Ok(false),
            // (Bound once, and DisconnectEx(TF_REUSE_SOCKET) made it free.)
            GuestSocket::Unbound { kind: SOCK_STREAM, .. } if entry.local_addr.is_some() => Ok(true),
            _ => Err(WSAEINVAL),
        }
    };
    crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
    let reused = match bound {
        Ok(reused) => reused,
        Err(code) => return error(ctx, code, 0, count),
    };
    if args[2] < 16 || read_sockaddr(memory, name).is_none() {
        return error(ctx, WSAEFAULT, 0, count);
    }
    // Started without waiting, the socket's own blocking mode kept; tried
    // again, after pauses without the process's lock (#1736), while the
    // host still has the port's last connection.
    let failed = retry::until(ctx, memory, clock, AGAIN, |memory, waited| {
        let code = {
            let mut shared = ctx.shared.borrow_mut();
            // (Closed by another thread during a pause: the ConnectEx ends
            // cancelled, as one under way does, `step`.)
            let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else {
                return ControlFlow::Break(None);
            };
            let nonblocking = std::mem::replace(&mut entry.nonblocking, true);
            // (connect's arguments, the name whole.)
            let whole = [u64::from(socket), name, u64::from(args[2])];
            let outcome = crate::win32::x64::as_call_in(&mut shared, &whole, |shared| super::super::connect(shared, memory, &args[..3], 0));
            let state = shared.ext.get_mut::<WinSockState>();
            let code = state.last_error;
            if let Some(entry) = state.entry(socket) {
                entry.nonblocking = nonblocking;
                set_system_nonblocking(entry, nonblocking);
            }
            (outcome.value == SOCKET_ERROR && code != WSAEWOULDBLOCK).then_some(code)
        };
        let closing = code.is_some() && retry::closing(ctx) && waited < retry::CLOSING;
        if again(reused, code, waited) || closing {
            return ControlFlow::Continue(());
        }
        ControlFlow::Break(code.map(|code| (code, Instant::now())))
    });
    let connect = Connect { failed, data: (whole_arg(ctx, args, 3), args[4]) };
    pends(ctx, Op { socket, overlapped, kind: Kind::Connect(connect) }, 0, count)
}

/// ConnectEx of an AF_UNIX socket (#2199, `unix::transport`): one not
/// bound, connected or listening is WSAEINVAL; the connection is made in
/// the call, or refused there (no packet); made, the call pends and ends
/// with its first data sent.
fn unix_connect_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let (socket, overlapped, name) = (args[0], whole_arg(ctx, args, 6), whole_arg(ctx, args, 1));
    let ready = unix::connect_ex_ready(&ctx.shared.borrow(), socket);
    crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
    if !ready {
        return error(ctx, WSAEINVAL, 0, count);
    }
    if let Err(code) = unix::connect_now(ctx, memory, socket, name, args[2]) {
        return error(ctx, code, 0, count);
    }
    let connect = Connect { failed: None, data: (whole_arg(ctx, args, 3), args[4]) };
    pends(ctx, Op { socket, overlapped, kind: Kind::Connect(connect) }, 0, count)
}

/// A ConnectEx tried: made, refused, or still under way.
pub(super) fn step(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, connect: &mut Connect) -> Step {
    // (An AF_UNIX socket's connection is made: its first data goes.)
    if unix::is_unix(&ctx.shared.borrow(), socket) {
        let data = memory.read_bytes_at(connect.data.0, connect.data.1.min(16 * 1024 * 1024) as usize).unwrap_or_default();
        let sent = unix::send_first(&ctx.shared.borrow(), socket, &data);
        return match sent {
            Ok(bytes) => {
                connected(ctx, socket, false);
                Step::Ends(0, bytes)
            }
            Err(WSAENOTSOCK) => Step::Ends(STATUS_CANCELLED, 0),
            Err(code) => Step::Ends(status_of(code), 0),
        };
    }
    if let Some((code, when)) = connect.failed {
        return if when.elapsed() < ANSWER { Step::Waits } else { Step::Ends(connect_status(code), 0) };
    }
    let data = memory.read_bytes_at(connect.data.0, connect.data.1.min(16 * 1024 * 1024) as usize).unwrap_or_default();
    {
        let mut shared = ctx.shared.borrow_mut();
        let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else {
            return Step::Ends(STATUS_CANCELLED, 0);
        };
        if still_connecting(entry) {
            return Step::Waits;
        }
        let code = std::mem::take(&mut entry.error);
        if code != 0 {
            return Step::Ends(connect_status(code), 0);
        }
        // (Taken as a send takes it, without waiting with the process's
        // lock: what the host's socket does not take now goes after, #1620.)
        if matches!(entry.kind, GuestSocket::TcpStream(_)) && !data.is_empty() {
            if let Err(error) = super::super::stream_send::take(entry, &data) {
                return Step::Ends(status_of(io_error_code(&error)), 0);
            }
        }
    }
    connected(ctx, socket, false);
    Step::Ends(0, data.len() as u32)
}

/// DisconnectEx(socket, overlapped, flags, reserved): FALSE.
pub(super) fn disconnect_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let (socket, overlapped, flags) = (args[0], whole_arg(ctx, args, 1), args[2]);
    if !ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket) {
        return error(ctx, WSAENOTSOCK, 0, count);
    }
    if flags & !TF_REUSE_SOCKET != 0 {
        return error(ctx, WSAEINVAL, 0, count);
    }
    crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
    // (An AF_UNIX socket's sending side shut, and the call ended at once
    // though it pended, `dx`; TF_REUSE_SOCKET of one not measured: its
    // connection stays, #2199.)
    if unix::is_unix(&ctx.shared.borrow(), socket) {
        if !unix::shut_send(ctx, socket) {
            return error(ctx, WSAENOTCONN, 0, count);
        }
        let outcome = pends(ctx, Op { socket, overlapped, kind: Kind::Disconnect(false) }, 0, count);
        super::poll(ctx, memory);
        return outcome;
    }
    let shut = {
        let shared = ctx.shared.borrow();
        let entry = &shared.ext.get::<WinSockState>().sockets[&socket];
        match &entry.kind {
            GuestSocket::TcpStream(stream) => {
                // (A connection it ends first stays in TIME_WAIT: #1575.)
                super::super::fin_sent(entry);
                let _ = stream.shutdown(std::net::Shutdown::Write);
                true
            }
            _ => false,
        }
    };
    if !shut {
        return error(ctx, WSAENOTCONN, 0, count);
    }
    pends(ctx, Op { socket, overlapped, kind: Kind::Disconnect(flags & TF_REUSE_SOCKET != 0) }, 0, count)
}

/// A DisconnectEx ends: with TF_REUSE_SOCKET the connection goes, the
/// socket's name stays.
pub(super) fn disconnected(ctx: &ApiContext, socket: u32, reuse: bool) -> Step {
    if reuse {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) {
            entry.kind = GuestSocket::Unbound { af: AF_INET as i32, kind: SOCK_STREAM, protocol: 6 };
            entry.remote_addr = None;
            entry.connecting = false;
            super::super::stream_end::reused(entry);
            // (Its connection no longer holds the pair: #1575.)
            if let Some(claim) = &entry.claim {
                claim.connected(None);
            }
        }
        let ex = shared.ext.get_mut::<Ex>();
        ex.unupdated.retain(|&(s, _)| s != socket);
        ex.connected_at.remove(&socket);
    }
    Step::Ends(0, 0)
}

#[cfg(test)]
#[path = "connect_status_tests.rs"]
mod status_tests;
