//! WSAConnectByNameA (#2265), as `ws2265.c cbn-*` saw it on Windows
//! Server 2025 and 2022, 32-bit and 64-bit alike:
//!
//! - The node's addresses are tried in turn with the service's port; one
//!   that connects gives TRUE and the last error 0, the two address
//!   buffers (both may be NULL) the socket's address with the port 0 (its
//!   port is getsockname's) and the peer's name, 16 bytes each. The call
//!   waits, of a non-blocking socket too. getpeername is WSAENOTCONN until
//!   SO_UPDATE_CONNECT_CONTEXT, as after ConnectEx.
//! - FALSE, the buffers and their lengths left: no socket WSAENOTSOCK, a
//!   connected one WSAEISCONN, a datagram one, no node, no service or
//!   something in the reserved argument WSAEINVAL, a buffer too small
//!   WSAEFAULT, a service there is none of WSATYPE_NOT_FOUND, a node
//!   there is none of WSAHOST_NOT_FOUND, no one listening the connect's
//!   error.
//!
//! OTW's sockets are of IPv4, so its addresses are the node's IPv4 ones.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// WSAConnectByNameA(socket, node, service, &local length, local, &remote
/// length, remote, timeout, reserved), the node looked up already
/// (`looked`).
pub(super) fn connect_by_name(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize, looked: Option<&names::Looked>) -> ApiOutcome {
    // (Every pointer whole: a 64-bit program's may be above 4 GiB.)
    let whole = crate::win32::x64::whole_args(ctx, args);
    match connected(ctx, memory, args[0], &whole, looked) {
        Ok(()) => {
            set_last_error(ctx, 0);
            ApiOutcome::new(1, count)
        }
        Err(code) => {
            set_last_error(ctx, code);
            ApiOutcome::new(0, count)
        }
    }
}

fn connected(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, whole: &[u64], looked: Option<&names::Looked>) -> Result<(), u32> {
    {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<WinSockState>();
        if !state.started {
            return Err(WSANOTINITIALISED);
        }
        match state.sockets.get(&socket).map(|entry| &entry.kind) {
            None => return Err(WSAENOTSOCK),
            Some(GuestSocket::TcpStream(_)) => return Err(WSAEISCONN),
            Some(GuestSocket::Unbound { kind: SOCK_STREAM, .. } | GuestSocket::TcpListener { .. }) => {}
            Some(_) => return Err(WSAEINVAL),
        }
    }
    let (node_at, service_at) = (whole[1], whole[2]);
    if node_at == 0 || service_at == 0 || whole[8] != 0 {
        return Err(WSAEINVAL);
    }
    for (length_at, name_at) in [(whole[3], whole[4]), (whole[5], whole[6])] {
        if name_at != 0 && memory.read_u32_at(length_at).is_none_or(|length| length < 16) {
            return Err(WSAEFAULT);
        }
    }
    let service = names::ansi_name(memory, service_at);
    let port = addrinfo_port(&service).filter(|_| !service.is_empty()).ok_or(WSATYPE_NOT_FOUND)?;
    let limit = timeout(memory, whole[7]).unwrap_or(CONNECT_TIMEOUT).min(CONNECT_TIMEOUT);
    let node = names::ansi_name(memory, node_at);
    let addresses = lookup_handed(looked, &node).map_err(|_| WSATRY_AGAIN)?;
    let started = Instant::now();
    let mut failed = WSAHOST_NOT_FOUND;
    for address in addresses {
        let left = limit.saturating_sub(started.elapsed());
        match connect_to(ctx, memory, socket, SocketAddrV4::new(address, port), left) {
            Ok(()) => {
                ex::connected(ctx, socket, false);
                names_out(ctx, memory, socket, whole);
                return Ok(());
            }
            Err(code) => failed = code,
        }
        if started.elapsed() >= limit {
            return Err(WSAETIMEDOUT);
        }
    }
    Err(failed)
}

/// The timeval at `at`: two 32-bit numbers, seconds and microseconds.
fn timeout(memory: &mut dyn GuestMemory, at: u64) -> Option<Duration> {
    if at == 0 {
        return None;
    }
    let (seconds, micros) = (memory.read_u32_at(at)?, memory.read_u32_at(at + 4)?);
    Some(Duration::from_secs(u64::from(seconds)) + Duration::from_micros(u64::from(micros)))
}

/// Connect `socket` to `address` and wait for it, at most `limit`, its own
/// blocking mode kept.
fn connect_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, address: SocketAddrV4, limit: Duration) -> Result<(), u32> {
    let block = ctx.shared.borrow_mut().heap.alloc(16).ok_or(WSAENOBUFS)?;
    let _ = write_sockaddr(memory, block, address);
    let mode = |ctx: &ApiContext, nonblocking: bool| -> bool {
        let mut shared = ctx.shared.borrow_mut();
        let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else { return nonblocking };
        let was = std::mem::replace(&mut entry.nonblocking, nonblocking);
        set_system_nonblocking(entry, nonblocking);
        was
    };
    let was = mode(ctx, true);
    let args = [socket, block, 16];
    let started = crate::win32::x64::as_call(ctx, &args.map(u64::from), || dispatch_once(ctx, memory, &"connect".to_owned(), &args, 3));
    let mut error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
    let mut made = started.is_some_and(|outcome| outcome.value == 0);
    if !made && error == WSAEWOULDBLOCK {
        blocking::enter(ctx, memory, socket);
        made = connect_wait(ctx, memory, &args, 3, limit).value == 0;
        blocking::leave(ctx, memory);
        error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
    }
    mode(ctx, was);
    ctx.shared.borrow_mut().heap.free(block);
    if made {
        Ok(())
    } else {
        Err(error)
    }
}

/// The socket's address (its port left 0, as on Windows) and its peer's
/// name, into the program's buffers.
fn names_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, whole: &[u64]) {
    let (local, remote) = match ctx.shared.borrow().ext.get::<WinSockState>().sockets.get(&socket) {
        Some(entry) => (entry.local_addr.unwrap_or(ANY), entry.remote_addr.unwrap_or(ANY)),
        None => return,
    };
    let local = SocketAddrV4::new(*local.ip(), 0);
    for (length_at, name_at, address) in [(whole[3], whole[4], local), (whole[5], whole[6], remote)] {
        if name_at != 0 {
            let _ = write_sockaddr(memory, name_at, address);
            let _ = memory.write_u32_at(length_at, 16);
        }
    }
}

#[cfg(test)]
#[path = "by_name_tests.rs"]
mod tests;
