//! AF_UNIX under the code every socket has its overlapped I/O by (#2199):
//! what `overlapped` (WSARecv and WSASend with an OVERLAPPED,
//! WSAGetOverlappedResult, CancelIoEx, the completion port's packets),
//! `ex` (AcceptEx, ConnectEx, DisconnectEx) and `file_handle` (ReadFile,
//! WriteFile) ask of a socket's transport, answered from `conn`'s
//! connections instead of a host socket. As `afunix2199.c` measured it
//! (Windows Server 2025 and 2022, x86 and x64 alike but for the layout of
//! AcceptEx's addresses; kept as `testdata/afunix2199-windows.txt` and
//! `afunix2199-x86-windows.txt`):
//!
//! - An overlapped WSARecv with nothing there pends and ends when data
//!   comes (receives under way end in the order made), when the peer shuts
//!   its sending side or closes (0 bytes, success), on a reset
//!   (STATUS_CONNECTION_RESET: ERROR_NETNAME_DELETED, WSAECONNRESET), when
//!   cancelled (STATUS_CANCELLED) or its socket is closed
//!   (STATUS_CONNECTION_ABORTED: ERROR_CONNECTION_ABORTED). One of no
//!   bytes ends when there is something to read, which stays; with data
//!   there it is done in the call. After a reset each call fails at once
//!   with WSAECONNRESET, its OVERLAPPED left STATUS_PENDING, no packet.
//! - After the socket's own shutdown(SD_RECEIVE) a receive under way
//!   stays under way (no packet) and ends cancelled when the socket is
//!   closed; a new one fails at once with WSAESHUTDOWN, as a send after
//!   shutdown(SD_SEND) does.
//! - An overlapped WSASend is done in the call while its peer has room
//!   (two of 64 KiB); one more pends and is done, whole, once the peer has
//!   read everything, in the order made. Cancelled: STATUS_CANCELLED; its
//!   socket closed under it: ERROR_NETNAME_DELETED. A send to a peer that
//!   closed is taken (a packet of its bytes), the next fails with
//!   WSAECONNRESET.
//! - AcceptEx pends (WSA_IO_PENDING), also with a connection waiting,
//!   which ends it at once; its packet has the listener's key and the
//!   bytes of first data, which it waits for when asked (0 when the client
//!   closes first). Room for an address short of sizeof(SOCKADDR_UN) + 16
//!   pends too and ends with STATUS_BUFFER_TOO_SMALL once a connection
//!   waits, which stays for the next accept. The local address is the
//!   listener's name and the remote one the client's (zeros for one not
//!   bound, a name that starts with a NUL as it is), each 110 bytes: in a
//!   64-bit process at its block's start, the length (a 16-bit 110) in the
//!   block's last two bytes; in a 32-bit one a TRANSPORT_ADDRESS (a count
//!   of 1, a 16-bit 108, then the address from its family on), four zero
//!   bytes before it in the local block. An accept socket bound or of
//!   another family, a listener not listening: WSAEINVAL. Until
//!   SO_UPDATE_ACCEPT_CONTEXT the accepted socket's getsockname is
//!   WSAEINVAL and its getpeername WSAENOTCONN (it sends and receives);
//!   after, its name is the listener's and its peer's the client's.
//! - ConnectEx of a socket not bound is WSAEINVAL (so is one of a socket
//!   connected); bound (to a path, or to no name: a 2-byte address) it
//!   pends and ends at once, its packet the socket's key and the bytes of
//!   the data sent first; to a path nobody listens on it fails in the call
//!   with WSAECONNREFUSED (no packet), and the socket connects after.
//!   getpeername is WSAENOTCONN until SO_UPDATE_CONNECT_CONTEXT.
//! - DisconnectEx pends and ends at once: the peer reads 0, sends after
//!   fail with WSAESHUTDOWN.
//! - ReadFile and WriteFile of a socket with overlapped I/O work without
//!   an OVERLAPPED too, done in the call (a TCP socket's fail with
//!   ERROR_INVALID_PARAMETER); with one they are WSARecv and WSASend.
//!
//! AcceptExes under way take a connection newest first; one with room too
//! short ends and the next newest tries it (`afunix2290.c` `accepts`).
//!
//! Not as Windows: an overlapped receive's MSG_WAITALL is not waited for,
//! and TransmitFile fails with WSAENOTCONN.
//!
//! Unexplained: getpeername after SO_UPDATE_ACCEPT_CONTEXT of a client
//! that was not bound gave family 0 after `afunix2199.c`'s first AcceptEx,
//! and 1 in `afunix2175.c`'s accept and in all of `afunix2290.c`'s
//! `peername` lines (AcceptEx with and without first data); here 1.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const STATUS_CANCELLED: u64 = 0xC000_0120;
const STATUS_CONNECTION_RESET: u64 = 0xC000_020D;
const STATUS_CONNECTION_ABORTED: u64 = 0xC000_0241;

/// A connected socket's connection and side, or why it has none.
fn connection(shared: &SharedState, s: u32) -> Option<Result<(conn::Shared, usize, &Socket), u32>> {
    let socket = shared.ext.find::<Sockets>()?.sockets.get(&s)?;
    Some(match &socket.state {
        State::Connected { conn, side, .. } => Ok((conn.clone(), *side, socket)),
        _ => Err(WSAENOTCONN),
    })
}

/// An overlapped receive of `s` tried, without waiting: the bytes put in
/// `buffers` in order, WSAEWOULDBLOCK while there is nothing to read
/// (the socket's process is woken when there is), or the error it fails
/// with. `under_way`: it pended before (the socket's own shutdown of its
/// receiving side leaves it so). None: no AF_UNIX socket.
pub(in super::super) fn receive(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, buffers: &Buffers, flags: u32, under_way: bool) -> Option<Result<u32, u32>> {
    let (conn, side, shut) = match connection(&ctx.shared.borrow(), s)? {
        Ok((conn, side, socket)) => (conn, side, socket.shut_receive),
        Err(code) => return Some(Err(code)),
    };
    let wanted: usize = buffers.iter().map(|&(_, len)| len as usize).sum();
    let got = {
        let mut c = conn::lock(&conn);
        if c.reset[side] != 0 {
            return Some(Err(c.reset[side]));
        }
        if shut && !under_way {
            return Some(Err(WSAESHUTDOWN));
        }
        let there = c.waiting[side].len();
        if shut || (there == 0 && !c.fin[1 - side]) {
            c.watched[side] = true;
            return Some(Err(WSAEWOULDBLOCK));
        }
        c.take(side, wanted, flags & MSG_PEEK != 0)
    };
    Some(Ok(overlapped::scatter(memory, &got, buffers)))
}

/// What a new receive of `s`, made behind one under way, fails with at
/// once: its connection's reset, or its own shutdown of its receiving
/// side.
pub(in super::super) fn receive_refused(shared: &SharedState, s: u32) -> Option<u32> {
    let (conn, side, socket) = connection(shared, s)?.ok()?;
    let reset = conn::lock(&conn).reset[side];
    if reset != 0 {
        return Some(reset);
    }
    socket.shut_receive.then_some(WSAESHUTDOWN)
}

/// An overlapped WSASend of `bytes` with `overlapped`: done in the call
/// (`Some`: its outcome, the bytes or SOCKET_ERROR with the error set),
/// or kept until its peer has room (`None`: it pends). The outer None: no
/// AF_UNIX socket.
pub(in super::super) fn overlapped_send(ctx: &ApiContext, s: u32, overlapped: u64, bytes: &[u8], count: usize) -> Option<Option<ApiOutcome>> {
    let sent = {
        let mut shared = ctx.shared.borrow_mut();
        let socket = shared.ext.find_mut::<Sockets>()?.sockets.get_mut(&s)?;
        send_or_keep(socket, overlapped, bytes)
    };
    Some(match sent {
        Ok(Some(n)) => Some(finish(ctx, Ok(n), count)),
        Ok(None) => None,
        Err(code) => Some(finish(ctx, Err(code), count)),
    })
}

fn send_or_keep(socket: &mut Socket, overlapped: u64, bytes: &[u8]) -> Result<Option<u32>, u32> {
    let State::Connected { conn, side, .. } = &socket.state else { return Err(WSAENOTCONN) };
    let mut c = conn::lock(conn);
    if c.reset[*side] != 0 {
        return Err(c.reset[*side]);
    }
    if socket.shut_send {
        return Err(WSAESHUTDOWN);
    }
    if bytes.is_empty() {
        return Ok(Some(0));
    }
    // (Behind those under way already.)
    if socket.sends.is_empty() {
        if let Some(n) = c.send(*side, bytes) {
            return Ok(Some(n as u32));
        }
    }
    c.watched[*side] = true;
    socket.sends.push_back((overlapped, bytes.to_vec()));
    Ok(None)
}

/// The sends under way that end now, in the order made: each socket's,
/// its OVERLAPPED, status and bytes.
fn ended_sends(shared: &mut SharedState) -> Vec<(u32, u64, u64, u32)> {
    let mut ended = Vec::new();
    let Some(sockets) = shared.ext.find_mut::<Sockets>() else { return ended };
    for (&s, socket) in sockets.sockets.iter_mut().filter(|(_, socket)| !socket.sends.is_empty()) {
        let State::Connected { conn, side, .. } = &socket.state else { continue };
        let mut c = conn::lock(conn);
        while let Some((overlapped, bytes)) = socket.sends.front() {
            if c.reset[*side] != 0 {
                ended.push((s, *overlapped, status_of(c.reset[*side]), 0));
            } else if let Some(n) = c.send(*side, bytes) {
                ended.push((s, *overlapped, 0, n as u32));
            } else {
                break;
            }
            socket.sends.pop_front();
        }
    }
    ended
}

/// The NTSTATUS of an operation a WinSock error ended.
fn status_of(error: u32) -> u64 {
    if error == conn::WSAECONNRESET {
        STATUS_CONNECTION_RESET
    } else {
        STATUS_CONNECTION_ABORTED
    }
}

/// The leaf's poll: the sends under way whose peer has room now end.
pub(super) fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if !ctx.shared.borrow().ext.find::<Sockets>().is_some_and(|sockets| sockets.sockets.values().any(|socket| !socket.sends.is_empty())) {
        return;
    }
    let ended = ended_sends(&mut ctx.shared.borrow_mut());
    for (s, overlapped, status, bytes) in ended {
        crate::win32::kernel32::end_handle_io(ctx, memory, s, overlapped, status, bytes, false, true);
    }
}

/// Whether `s`'s send with `overlapped` is under way.
pub(in super::super) fn send_pending(ctx: &ApiContext, s: u32, overlapped: u64) -> bool {
    ctx.shared.borrow().ext.find::<Sockets>().and_then(|sockets| sockets.sockets.get(&s)).is_some_and(|socket| socket.sends.iter().any(|&(o, _)| o == overlapped))
}

/// `s`'s sends under way (that of `overlapped` only, if given) taken out
/// and ended with `status`: whether there were any.
fn end_sends(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, overlapped: Option<u64>, status: u64) -> bool {
    let ended: Vec<u64> = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(socket) = shared.ext.find_mut::<Sockets>().and_then(|sockets| sockets.sockets.get_mut(&s)) else { return false };
        let ours = |o: u64| overlapped.is_none_or(|wanted| wanted == o);
        let ended = socket.sends.iter().map(|&(o, _)| o).filter(|&o| ours(o)).collect();
        socket.sends.retain(|&(o, _)| !ours(o));
        ended
    };
    for &overlapped in &ended {
        crate::win32::kernel32::end_handle_io(ctx, memory, s, overlapped, status, 0, false, true);
    }
    !ended.is_empty()
}

/// CancelIo or CancelIoEx of `s`: its sends under way end cancelled.
pub(in super::super) fn cancel_sends(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, overlapped: Option<u64>) -> bool {
    end_sends(ctx, memory, s, overlapped, STATUS_CANCELLED)
}

/// closesocket of `s`, before it goes: its sends under way end as a reset
/// connection's (`fill-closed-packet`), and the receives under way of a
/// socket that shut its receiving side end cancelled
/// (`shut-closed-packet`; the others aborted, as a TCP socket's).
pub(super) fn closing(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32) {
    end_sends(ctx, memory, s, None, STATUS_CONNECTION_RESET);
    let shut = ctx.shared.borrow().ext.find::<Sockets>().and_then(|sockets| sockets.sockets.get(&s)).is_some_and(|socket| socket.shut_receive);
    if shut {
        overlapped::cancel(ctx, memory, s, None);
    }
}

/// AcceptEx's sockets: whether `listener` listens, and whether `accept`
/// is an AF_UNIX socket neither bound nor connected.
pub(in super::super) fn accept_ready(shared: &SharedState, listener: u32, accept: u32) -> (bool, bool) {
    let sockets = shared.ext.find::<Sockets>();
    let socket = |s: u32| sockets.and_then(|sockets| sockets.sockets.get(&s));
    (
        socket(listener).is_some_and(|socket| matches!(socket.state, State::Listening(_))),
        socket(accept).is_some_and(|socket| matches!(socket.state, State::Fresh) && socket.local.is_none()),
    )
}

/// Whether a connection waits for `listener`'s accept; its process is
/// woken when one comes.
pub(in super::super) fn connection_waits(shared: &SharedState, listener: u32) -> bool {
    let Some(State::Listening(listener)) = shared.ext.find::<Sockets>().and_then(|sockets| sockets.sockets.get(&listener)).map(|socket| &socket.state) else { return false };
    let mut queue = listener.queue();
    queue.watched = true;
    !queue.pending.is_empty()
}

/// The connection that waits for `listener`'s accept becomes `accept`'s
/// (AcceptEx): None when none waits; false when `accept` is no socket
/// that can take one (the connection waits on).
pub(in super::super) fn accept_into(ctx: &ApiContext, listener: u32, accept: u32) -> Option<bool> {
    let mut shared = ctx.shared.borrow_mut();
    let pid = shared.pid;
    let sockets = shared.ext.find_mut::<Sockets>()?;
    let State::Listening(listening) = &sockets.sockets.get(&listener)?.state else { return None };
    let listening = listening.clone();
    let fresh = sockets.sockets.get(&accept).is_some_and(|socket| matches!(socket.state, State::Fresh));
    if !fresh {
        return (!listening.queue().pending.is_empty()).then_some(false);
    }
    let pending = listening.queue().pending.pop_front()?;
    sockets.sockets.get_mut(&accept)?.adopt(pending, &listening, pid);
    Some(true)
}

/// The first data of the connection AcceptEx gave `s`, up to `length`
/// bytes: taken once there is some, none (empty) when the client shut its
/// sending side or closed first; WSAEWOULDBLOCK while it waits (the
/// socket's process is woken), or the error the connection ended with.
pub(in super::super) fn first_data(shared: &SharedState, s: u32, length: usize) -> Result<Vec<u8>, u32> {
    let (conn, side, _) = connection(shared, s).unwrap_or(Err(WSAENOTSOCK))?;
    let mut c = conn::lock(&conn);
    if c.reset[side] != 0 {
        return Err(c.reset[side]);
    }
    if c.waiting[side].is_empty() && !c.fin[1 - side] {
        c.watched[side] = true;
        return Err(WSAEWOULDBLOCK);
    }
    Ok(c.take(side, length, false))
}

/// The SOCKADDR_UNs of AcceptEx's blocks for the socket `s` it connected:
/// its own name and its peer's, 110 bytes each.
pub(in super::super) fn addresses(shared: &SharedState, s: u32) -> (Vec<u8>, Vec<u8>) {
    let socket = shared.ext.find::<Sockets>().and_then(|sockets| sockets.sockets.get(&s));
    let local = socket.and_then(|socket| socket.local.clone()).unwrap_or_else(Name::unnamed);
    let peer = match socket.map(|socket| &socket.state) {
        Some(State::Connected { peer, .. }) => peer.clone(),
        _ => Name::unnamed(),
    };
    (local.whole(), peer.whole())
}

/// Whether ConnectEx takes `s`: bound, and neither connected nor
/// listening (else WSAEINVAL: `cx-unbound`, `cx-connected-again`).
pub(in super::super) fn connect_ex_ready(shared: &SharedState, s: u32) -> bool {
    shared.ext.find::<Sockets>().and_then(|sockets| sockets.sockets.get(&s)).is_some_and(|socket| matches!(socket.state, State::Fresh) && socket.local.is_some())
}

/// ConnectEx's connection of `s` to the SOCKADDR_UN at `name`: made at
/// once, or the error it is refused with in the call.
pub(in super::super) fn connect_now(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: u32, name: u64, length: u32) -> Result<(), u32> {
    connect_to(ctx, memory, s, name, length)
}

/// ConnectEx's first data sent on `s`'s new connection: the bytes taken.
pub(in super::super) fn send_first(shared: &SharedState, s: u32, bytes: &[u8]) -> Result<u32, u32> {
    let (conn, side, _) = connection(shared, s).unwrap_or(Err(WSAENOTSOCK))?;
    let mut c = conn::lock(&conn);
    if c.reset[side] != 0 {
        return Err(c.reset[side]);
    }
    if bytes.is_empty() {
        return Ok(0);
    }
    // (A new connection's peer has room for what one call sends.)
    Ok(c.send(side, bytes).map_or(0, |n| n as u32))
}

/// DisconnectEx of `s`: its sending side shut; false when it is not
/// connected.
pub(in super::super) fn shut_send(ctx: &ApiContext, s: u32) -> bool {
    shutdown(ctx, s, 1).is_ok()
}

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
