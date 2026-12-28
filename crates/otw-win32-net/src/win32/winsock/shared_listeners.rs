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
fn shares(entry: &SocketEntry) -> bool {
    entry.reuse == binds::Reuse::Shared && matches!(entry.kind, GuestSocket::TcpListener { .. })
}

/// Put the connections that came to listeners sharing an address in the
/// queue of the one they are for.
pub(super) fn gather(state: &mut WinSockState) {
    if state.sockets.values().filter(|entry| shares(entry)).count() < 2 {
        return;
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
    for (_, members) in groups {
        // (The first bound that listens.)
        let Some(&(_, owner, _)) = members.iter().filter(|member| member.2).min() else { continue };
        let mut came = Vec::new();
        for (_, socket, _) in members.into_iter().filter(|member| member.1 != owner) {
            let program = &state.program;
            let Some(SocketEntry { kind: GuestSocket::TcpListener { listener, pending }, .. }) = state.sockets.get_mut(&socket) else { continue };
            came.extend(pending.drain(..));
            let _ = listener.set_nonblocking(true);
            while let Ok(connection) = accept_allowed(listener, program) {
                came.push(connection);
            }
        }
        if let Some(GuestSocket::TcpListener { pending, .. }) = state.sockets.get_mut(&owner).map(|entry| &mut entry.kind) {
            pending.extend(came);
        }
    }
}

#[cfg(test)]
#[path = "shared_listeners_tests.rs"]
mod tests;
