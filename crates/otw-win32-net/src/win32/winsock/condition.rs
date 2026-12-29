//! WSAAccept and its condition callback (#2265), as `ws2265.c acc-*` saw
//! them on Windows Server 2025 and 2022, 32-bit and 64-bit alike:
//!
//! - Without a callback it is accept.
//! - The callback runs once a connection waits, on the calling thread,
//!   and is given the caller's address (a WSABUF of 16 bytes), no caller
//!   data, no QoS (NULL each), the listener's address, no callee data, a
//!   group of 0 and the program's value. What it does to the last error
//!   is not seen after.
//! - CF_ACCEPT: the connection's socket. CF_REJECT: WSAECONNREFUSED, the
//!   client's connection reset, the next one is the next accept's.
//!   CF_DEFER: WSATRY_AGAIN, the connection waits as before (the next
//!   accept or WSAAccept has it again, FD_ACCEPT is not said again).
//!   Another answer: WSAEINVAL, the connection no accept's any more and
//!   its client told nothing. Failing, the address and its length are
//!   left as they were.
//! - Refused before a callback: no socket WSAENOTSOCK, a datagram socket
//!   WSAEOPNOTSUPP, one that does not listen WSAEINVAL, an address with a
//!   length under 16 WSAEFAULT (the connection waits on). An address
//!   without a length, or a length without an address, is taken.
//!
//! An AF_UNIX listener with a callback was not measured: WSAEOPNOTSUPP
//! (`unix`), not a connection its callback never saw.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const CF_ACCEPT: u32 = 0;
const CF_REJECT: u32 = 1;
const CF_DEFER: u32 = 2;

/// The connections a callback gave no known answer for, by their
/// listener: open until it is closed, their clients told nothing.
#[derive(Default)]
struct Unanswered(Vec<(u32, TcpStream)>);

/// WSAAccept(socket, address, &length, condition, data).
pub(super) fn wsa_accept(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], count: usize) -> Option<ApiOutcome> {
    // (The address, its length, the callback and its value whole: a 64-bit
    // program's may be above 4 GiB.)
    let whole = crate::win32::x64::whole_args(ctx, args);
    let failed = |code: u32| Some(fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), code, count));
    let listener = {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<WinSockState>();
        if !state.started {
            Err(WSANOTINITIALISED)
        } else {
            match state.sockets.get(&args[0]).map(|entry| (&entry.kind, entry.listens_tcp)) {
                None => Err(WSAENOTSOCK),
                Some((GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. }, _)) => Err(WSAEOPNOTSUPP),
                Some((GuestSocket::TcpListener { listener, .. }, true)) => Ok(listener.local_addr().ok().and_then(ipv4).unwrap_or(ANY)),
                Some(_) => Err(WSAEINVAL),
            }
        }
    };
    let listener = match listener {
        Ok(address) => address,
        Err(code) => return failed(code),
    };
    if whole[1] != 0 && whole[2] != 0 && memory.read_u32_at(whole[2]).is_none_or(|length| length < 16) {
        return failed(WSAEFAULT);
    }
    let accept = |ctx: &ApiContext, memory: &mut dyn GuestMemory| {
        let outcome = crate::win32::x64::as_call(ctx, &whole[..3], || waiting_call(ctx, memory, "accept", &args[..3], count));
        Some(outcome)
    };
    if whole[3] == 0 {
        return accept(ctx, memory);
    }
    // Wait for a connection as accept does; it stays the listener's.
    let waited = crate::win32::x64::as_call(ctx, &whole, || waiting_call(ctx, memory, "WSAAccept", args, count));
    if waited.value == SOCKET_ERROR {
        return Some(waited);
    }
    let caller = match front(&ctx.shared.borrow(), args[0]) {
        Some(caller) => caller,
        None => return failed(WSAEWOULDBLOCK),
    };
    let answer = ask(ctx, memory, whole[3], whole[4], ipv4(caller).unwrap_or(ANY), listener);
    if answer == Some(CF_DEFER) {
        return failed(WSATRY_AGAIN);
    }
    // (The callback may have closed the listener, and another thread may
    // have accepted the connection meanwhile.)
    let Some(connection) = take(&mut ctx.shared.borrow_mut(), args[0], caller) else {
        return failed(WSAECONNABORTED);
    };
    match answer {
        Some(CF_ACCEPT) => {
            let mut shared = ctx.shared.borrow_mut();
            Some(crate::win32::x64::as_call_in(&mut shared, &whole[..3], |shared| accepted(shared, memory, &args[..3], count, connection)))
        }
        Some(CF_REJECT) => {
            let _ = std::tcp_end::reset_on_close(&connection.0);
            drop(connection);
            failed(WSAECONNREFUSED)
        }
        _ => {
            ctx.shared.borrow_mut().ext.get_mut::<Unanswered>().0.push((args[0], connection.0));
            failed(WSAEINVAL)
        }
    }
}

/// `dispatch_answered`'s WSAAccept: 0 once a connection waits at the
/// listener (taken in from the host), else WSAEWOULDBLOCK.
pub(super) fn arrived(shared: &mut SharedState, args: &[u32], count: usize) -> ApiOutcome {
    let state = shared.ext.get_mut::<WinSockState>();
    shared_listeners::gather(state);
    if shared_listeners::suppressed(state, args[0]) {
        return fail(state, WSAEWOULDBLOCK, count);
    }
    let result = match state.sockets.get_mut(&args[0]).map(|entry| &mut entry.kind) {
        Some(GuestSocket::TcpListener { listener, pending }) => {
            if pending.is_empty() {
                let _ = listener.set_nonblocking(true);
                accept_allowed(listener, &state.program).map(|connection| pending.push_back(connection))
            } else {
                Ok(())
            }
        }
        _ => return fail(state, WSAENOTSOCK, count),
    };
    match result {
        Ok(()) => ok(state, 0, count),
        Err(error) => io_failure(state, &error, count),
    }
}

/// The client whose connection is next at `socket`.
fn front(shared: &SharedState, socket: u32) -> Option<SocketAddr> {
    match &shared.ext.get::<WinSockState>().sockets.get(&socket)?.kind {
        GuestSocket::TcpListener { pending, .. } => pending.front().map(|connection| connection.1),
        _ => None,
    }
}

/// `caller`'s connection, off `socket`'s queue.
fn take(shared: &mut SharedState, socket: u32, caller: SocketAddr) -> Option<(TcpStream, SocketAddr)> {
    match &mut shared.ext.get_mut::<WinSockState>().sockets.get_mut(&socket)?.kind {
        GuestSocket::TcpListener { pending, .. } => {
            let at = pending.iter().position(|connection| connection.1 == caller)?;
            pending.remove(at)
        }
        _ => None,
    }
}

/// Call the condition callback: its answer (None: it could not be called).
fn ask(ctx: &ApiContext, memory: &mut dyn GuestMemory, condition: u64, data: u64, caller: SocketAddrV4, callee: SocketAddrV4) -> Option<u32> {
    // Two WSABUFs, the group, the two addresses.
    const ROOM: u32 = 80;
    let block = ctx.shared.borrow_mut().heap.alloc(ROOM)?;
    let size = memory.ptr_size();
    let (caller_id, callee_id, group) = (block, block + 16, block + 32);
    let _ = memory.write_bytes(block, &[0; ROOM as usize]);
    for (id, name, address) in [(caller_id, block + 48, caller), (callee_id, block + 64, callee)] {
        let _ = memory.write_u32(id, 16);
        let _ = memory.write_ptr(id + size, u64::from(name));
        let _ = write_sockaddr(memory, name, address);
    }
    // (caller id, caller data, QoS, group QoS, callee id, callee data,
    // group, the program's value.)
    let answer = memory.call_guest_at(condition, &[u64::from(caller_id), 0, 0, 0, u64::from(callee_id), 0, u64::from(group), data]);
    ctx.shared.borrow_mut().heap.free(block);
    answer.map(|answer| answer as u32)
}

/// closesocket of `socket`: what its callbacks left unanswered goes.
pub(super) fn closed(ctx: &ApiContext, socket: u32) {
    if let Some(unanswered) = ctx.shared.borrow_mut().ext.find_mut::<Unanswered>() {
        unanswered.0.retain(|(listener, _)| *listener != socket);
    }
}

/// The process ends (`Dll::reset_for_process`).
pub(super) fn reset(shared: &mut SharedState) {
    shared.ext.reset::<Unanswered>();
}

#[cfg(test)]
#[path = "condition_tests.rs"]
mod tests;
