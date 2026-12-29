//! Listeners bound to one address and port with SO_REUSEADDR (#2265), as
//! `ws2265.c share-*` saw them on Windows Server 2025 and 2022, 32-bit and
//! 64-bit alike:
//!
//! - Every connection goes to the first bound of those that listen,
//!   whichever listened first; the others get none while it is there.
//! - That one closed, they all go to the next bound. A socket only bound
//!   gets none, bound first or last.
//!
//! On a Unix host each of them is a host socket of its own (SO_REUSEPORT),
//! listening since its bind, and the host spreads the connections over
//! them: an accept of the one Windows gives them to waited for ever for a
//! connection another held, one that never listened too. So before a look
//! at a listener the connections the host gave any of the process's
//! sockets of its address are put in the queue of the one Windows gives
//! them to. (Bare metal picks the first bound itself, `net_demux`.)
//!
//! Not done: listeners of one port in two processes (the host's choice).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Whether `entry` may have its address with another listener.
pub(super) fn shares(entry: &SocketEntry) -> bool {
    entry.reuse == binds::Reuse::Shared && matches!(entry.kind, GuestSocket::TcpListener { .. })
}

/// Whether `socket` shares its address with listeners and is not the one
/// Windows gives connections to (another bound before it listens, or it
/// does not listen itself, #2639).
pub(super) fn suppressed(state: &WinSockState, socket: u32) -> bool {
    let Some(entry) = state.sockets.get(&socket).filter(|entry| shares(entry)) else {
        return false;
    };
    if !entry.listens_tcp {
        return true;
    }
    let (Some(address), Some(claim)) = (entry.local_addr, &entry.claim) else {
        return false;
    };
    state.sockets.iter().any(|(&other, other_entry)| {
        other != socket
            && shares(other_entry)
            && other_entry.listens_tcp
            && other_entry.local_addr == Some(address)
            && other_entry.claim.as_ref().is_some_and(|c| c.order() < claim.order())
    })
}

/// Put the connections that came to listeners sharing an address in the
/// queue of the one they are for: whether any were moved.
pub(super) fn gather(state: &mut WinSockState) -> bool {
    if state.sockets.values().filter(|entry| shares(entry)).count() < 2 {
        return false;
    }
    let mut groups: Vec<(SocketAddrV4, Vec<(u64, u32, bool)>)> = Vec::new();
    for (&socket, entry) in state.sockets.iter().filter(|(_, entry)| shares(entry)) {
        let (Some(address), Some(claim)) = (entry.local_addr, &entry.claim) else { continue };
        let member = (claim.order(), socket, entry.listens_tcp);
        match groups.iter_mut().find(|(at, _)| *at == address) {
            Some((_, members)) => members.push(member),
            None => groups.push((address, vec![member])),
        }
    }
    let mut moved = false;
    for (_, members) in groups {
        // (The first bound that listens.)
        let Some(&(_, owner, _)) = members.iter().filter(|member| member.2).min() else { continue };
        let mut came = Vec::new();
        for (_, socket, _) in members.into_iter().filter(|member| member.1 != owner) {
            let program = &state.program;
            let Some(SocketEntry { nonblocking, kind: GuestSocket::TcpListener { listener, pending }, .. }) = state.sockets.get_mut(&socket) else { continue };
            came.extend(pending.drain(..));
            let nonblocking = *nonblocking;
            let _ = listener.set_nonblocking(true);
            while let Ok(connection) = accept_allowed(listener, program) {
                came.push(connection);
            }
            let _ = listener.set_nonblocking(nonblocking);
        }
        if !came.is_empty() {
            moved = true;
            if let Some(GuestSocket::TcpListener { pending, .. }) = state.sockets.get_mut(&owner).map(|entry| &mut entry.kind) {
                pending.extend(came);
            }
        }
    }
    moved
}

#[cfg(test)]
#[path = "shared_listeners_tests.rs"]
mod tests;
