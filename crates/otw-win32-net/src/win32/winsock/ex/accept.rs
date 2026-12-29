//! AcceptEx and GetAcceptExSockaddrs (#1531), as `bind1246.c ex1531` saw
//! them: AcceptEx pends until a connection comes and, asked for first
//! data, until the peer sends some (or closes: 0 bytes); the connection is
//! the accept socket's as soon as it is made (SO_CONNECT_TIME 0 meanwhile).
//! A listener not listening, an accept socket bound, connected or of UDP
//! are WSAEINVAL. Room for an address short of sizeof(SOCKADDR_IN) + 16
//! pends, and the connection that comes ends it with
//! STATUS_BUFFER_TOO_SMALL (ERROR_INSUFFICIENT_BUFFER) and waits for the
//! next accept.
//!
//! The addresses follow the data, each in its block of the length the
//! program gave: in a 64-bit process the SOCKADDR_IN at the block's start
//! and its length (a 16-bit 16) in the block's last two bytes; in a 32-bit
//! one a TRANSPORT_ADDRESS (a count of 1, a 16-bit length of 14, then the
//! address from its family on), four zero bytes before it in the local
//! block. GetAcceptExSockaddrs reads them back from the lengths it is
//! given: pointers into the buffer and the lengths found there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const STATUS_BUFFER_TOO_SMALL: u64 = 0xC000_0023;
/// The room an address needs: sizeof(SOCKADDR_IN) + 16.
const ROOM: u32 = 32;

/// An AcceptEx under way.
pub(in super::super) struct Accept {
    accept: u32,
    /// Whole: a 64-bit program's may be above 4 GiB (#1979).
    buffer: u64,
    data: u32,
    local: u32,
    remote: u32,
    /// The connection is the accept socket's; first data is waited for.
    made: bool,
}

/// The accept socket of an AcceptEx.
pub(super) fn of(kind: &Kind) -> Option<u32> {
    match kind {
        Kind::Accept(accept) => Some(accept.accept),
        _ => None,
    }
}

/// AcceptEx(listener, accept socket, buffer, data length, local address
/// length, remote address length, &received, overlapped): FALSE.
pub(super) fn accept_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let (listener, accept, overlapped) = (args[0], args[1], whole_arg(ctx, args, 7));
    let (listening, fresh) = {
        let shared = ctx.shared.borrow();
        let sockets = &shared.ext.get::<WinSockState>().sockets;
        if !sockets.contains_key(&listener) || !sockets.contains_key(&accept) {
            drop(shared);
            return error(ctx, WSAENOTSOCK, 0, count);
        }
        // (An AF_UNIX listener's accept socket is an AF_UNIX one, neither
        // bound nor connected: `ax-bound-accept-socket`,
        // `ax-tcp-accept-socket`, #2199.)
        if unix::is_unix(&shared, listener) {
            unix::accept_ready(&shared, listener, accept)
        } else {
            let listening = matches!(sockets[&listener].kind, GuestSocket::TcpListener { .. })
                && shared.ext.find::<Ex>().is_some_and(|ex| ex.listening.contains(&listener));
            (listening, matches!(sockets[&accept].kind, GuestSocket::Unbound { kind: SOCK_STREAM, .. }) && sockets[&accept].local_addr.is_none())
        }
    };
    crate::win32::kernel32::start_handle_io(ctx, memory, overlapped);
    if !listening || !fresh {
        return error(ctx, WSAEINVAL, 0, count);
    }
    let accept = Accept { accept, buffer: whole_arg(ctx, args, 2), data: args[3], local: args[4], remote: args[5], made: false };
    let outcome = pends(ctx, Op { socket: listener, overlapped, kind: Kind::Accept(accept) }, 0, count);
    // (An AF_UNIX connection waiting already ends it at once, though the
    // call pended: `ax-waiting`.)
    if unix::is_unix(&ctx.shared.borrow(), listener) {
        super::poll(ctx, memory);
    }
    outcome
}

/// AF_UNIX AcceptExes under way take their turns newest first, one with
/// room too short too (`afunix2290.c` `accepts`, #2290): their places in
/// `ops` reversed among themselves. A second call puts them back.
pub(super) fn newest_first(shared: &SharedState, ops: &mut [Op]) {
    let places: Vec<usize> = (0..ops.len()).filter(|&at| of(&ops[at].kind).is_some() && unix::is_unix(shared, ops[at].socket)).collect();
    for at in 0..places.len() / 2 {
        ops.swap(places[at], places[places.len() - 1 - at]);
    }
}

/// The room an AF_UNIX address needs: sizeof(SOCKADDR_UN) + 16.
const UNIX_ROOM: u32 = 126;

/// An AF_UNIX listener's AcceptEx tried (#2199, `unix::transport`): the
/// connection that waits taken, then its first data; the addresses the
/// listener's name and the client's.
fn unix_step(ctx: &ApiContext, memory: &mut dyn GuestMemory, listener: u32, accept: &mut Accept) -> Step {
    if !accept.made {
        if !unix::connection_waits(&ctx.shared.borrow(), listener) {
            return Step::Waits;
        }
        // (The connection waits for the next accept.)
        if accept.local < UNIX_ROOM || accept.remote < UNIX_ROOM {
            return Step::Ends(STATUS_BUFFER_TOO_SMALL, 0);
        }
        match unix::accept_into(ctx, listener, accept.accept) {
            None => return Step::Waits,
            Some(false) => return Step::Ends(STATUS_CANCELLED, 0),
            Some(true) => {}
        }
        connected(ctx, accept.accept, true);
        accept.made = true;
    }
    let bytes = if accept.data == 0 {
        Vec::new()
    } else {
        match unix::first_data(&ctx.shared.borrow(), accept.accept, accept.data.min(16 * 1024 * 1024) as usize) {
            Ok(bytes) => bytes,
            Err(WSAEWOULDBLOCK) => return Step::Waits,
            Err(WSAENOTSOCK) => return Step::Ends(STATUS_CANCELLED, 0),
            Err(code) => return Step::Ends(status_of(code), 0),
        }
    };
    let _ = memory.write_bytes_at(accept.buffer, &bytes);
    let (local, remote) = unix::addresses(&ctx.shared.borrow(), accept.accept);
    let at = accept.buffer + u64::from(accept.data);
    write_block(memory, at, accept.local, &local, true);
    write_block(memory, at + u64::from(accept.local), accept.remote, &remote, false);
    Step::Ends(0, bytes.len() as u32)
}

/// The next connection the listener has, if one came.
fn next_connection(ctx: &ApiContext, listener: u32) -> Option<io::Result<(TcpStream, SocketAddr)>> {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<WinSockState>();
    shared_listeners::gather(state);
    if shared_listeners::suppressed(state, listener) {
        return None;
    }
    let program = state.program.clone();
    let GuestSocket::TcpListener { listener, pending } = &mut state.sockets.get_mut(&listener)?.kind else {
        return None;
    };
    if let Some(connection) = pending.pop_front() {
        return Some(Ok(connection));
    }
    let _ = listener.set_nonblocking(true);
    match accept_allowed(listener, &program) {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => None,
        result => Some(result),
    }
}

/// An AcceptEx tried: a connection taken, then its first data.
pub(super) fn step(ctx: &ApiContext, memory: &mut dyn GuestMemory, listener: u32, accept: &mut Accept) -> Step {
    if unix::is_unix(&ctx.shared.borrow(), listener) {
        return unix_step(ctx, memory, listener, accept);
    }
    if !accept.made {
        let (stream, from) = match next_connection(ctx, listener) {
            None => return Step::Waits,
            Some(Err(error)) => return Step::Ends(status_of(io_error_code(&error)), 0),
            Some(Ok(connection)) => connection,
        };
        if accept.local < ROOM || accept.remote < ROOM {
            // (The connection waits for the next accept.)
            if let Some(GuestSocket::TcpListener { pending, .. }) = ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().sockets.get_mut(&listener).map(|entry| &mut entry.kind) {
                pending.push_front((stream, from));
            }
            return Step::Ends(STATUS_BUFFER_TOO_SMALL, 0);
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            let state = shared.ext.get_mut::<WinSockState>();
            let local = state.sockets.get(&listener).and_then(|entry| entry.local_addr);
            let Some(entry) = state.sockets.get_mut(&accept.accept) else {
                return Step::Ends(STATUS_CANCELLED, 0);
            };
            let _ = stream.set_nonblocking(entry.nonblocking);
            entry.kind = GuestSocket::TcpStream(Host::new(stream));
            entry.local_addr = local;
            entry.remote_addr = ipv4(from);
        }
        connected(ctx, accept.accept, true);
        accept.made = true;
    }
    let mut bytes = Vec::new();
    if accept.data != 0 {
        let mut shared = ctx.shared.borrow_mut();
        let Some(entry) = shared.ext.get_mut::<WinSockState>().sockets.get_mut(&accept.accept) else {
            return Step::Ends(STATUS_CANCELLED, 0);
        };
        let GuestSocket::TcpStream(stream) = &mut entry.kind else {
            return Step::Ends(STATUS_CANCELLED, 0);
        };
        let _ = stream.set_nonblocking(true);
        bytes.resize(accept.data.min(16 * 1024 * 1024) as usize, 0);
        let read = stream.read(&mut bytes);
        let _ = stream.set_nonblocking(entry.nonblocking);
        match read {
            Ok(read) => bytes.truncate(read),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Step::Waits,
            Err(error) => return Step::Ends(status_of(io_error_code(&error)), 0),
        }
    }
    let _ = memory.write_bytes_at(accept.buffer, &bytes);
    let (local, remote) = {
        let shared = ctx.shared.borrow();
        let entry = shared.ext.get::<WinSockState>().sockets.get(&accept.accept);
        (entry.and_then(|e| e.local_addr).unwrap_or(ANY), entry.and_then(|e| e.remote_addr).unwrap_or(ANY))
    };
    let at = accept.buffer + u64::from(accept.data);
    write_address(memory, at, accept.local, local, true);
    write_address(memory, at + u64::from(accept.local), accept.remote, remote, false);
    Step::Ends(0, bytes.len() as u32)
}

/// An address in its block of `length` bytes at `at` (`local`: the first).
fn write_address(memory: &mut dyn GuestMemory, at: u64, length: u32, address: SocketAddrV4, local: bool) {
    let mut sockaddr = [0u8; 16];
    sockaddr[0..2].copy_from_slice(&AF_INET.to_le_bytes());
    sockaddr[2..4].copy_from_slice(&address.port().to_be_bytes());
    sockaddr[4..8].copy_from_slice(&address.ip().octets());
    write_block(memory, at, length, &sockaddr, local);
}

/// A SOCKADDR (`sockaddr`: a SOCKADDR_IN's 16 bytes, a SOCKADDR_UN's 110)
/// in its block of `length` bytes at `at` (`local`: the first): in a
/// 64-bit process at the block's start, its length in the block's last
/// two bytes; in a 32-bit one a TRANSPORT_ADDRESS (a count of 1, the
/// 16-bit length of what follows the family, then the address from its
/// family on), four zero bytes before it in the local block.
fn write_block(memory: &mut dyn GuestMemory, at: u64, length: u32, sockaddr: &[u8], local: bool) {
    let size = sockaddr.len() as u16;
    if memory.ptr_size() == 8 {
        let _ = memory.write_bytes_at(at, sockaddr);
        let _ = memory.write_bytes_at(at + u64::from(length) - 2, &size.to_le_bytes());
    } else {
        let start = if local {
            let _ = memory.write_u32_at(at, 0);
            at + 4
        } else {
            at
        };
        let _ = memory.write_u32_at(start, 1);
        let _ = memory.write_bytes_at(start + 4, &(size - 2).to_le_bytes());
        let _ = memory.write_bytes_at(start + 6, sockaddr);
    }
}

/// An address's place and length in its block of `length` at `at`.
fn read_address(memory: &mut dyn GuestMemory, at: u64, length: u32, local: bool) -> (u64, u32) {
    let u16_at = |memory: &mut dyn GuestMemory, va: u64| memory.read_u16_at(va).map_or(0, u32::from);
    if memory.ptr_size() == 8 {
        (at, u16_at(memory, at + u64::from(length.max(2)) - 2))
    } else {
        let start = if local { at + 4 } else { at };
        (start + 6, u16_at(memory, start + 4) + 2)
    }
}

/// GetAcceptExSockaddrs(buffer, data length, local length, remote length,
/// &local, &its length, &remote, &its length), the buffer and the outs
/// whole (#1979).
pub(super) fn sockaddrs(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> ApiOutcome {
    let w = |i: usize| whole_arg(ctx, args, i);
    let at = w(0) + u64::from(args[1]);
    let (local, local_length) = read_address(memory, at, args[2], true);
    let (remote, remote_length) = read_address(memory, at + u64::from(args[2]), args[3], false);
    for (pointer, length, value, size) in [(w(4), w(5), local, local_length), (w(6), w(7), remote, remote_length)] {
        if pointer != 0 {
            let _ = memory.write_ptr_at(pointer, value);
        }
        if length != 0 {
            let _ = memory.write_u32_at(length, size);
        }
    }
    ApiOutcome::new(0, count)
}
