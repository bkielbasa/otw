//! Which binds of a port in use Windows lets through (#1575), as
//! `bind1246.c ra1575` saw it (Server 2025 and 2022, 32-bit and 64-bit
//! alike; it is the table Microsoft documents for binds of one user):
//!
//! - Two sockets of a port conflict only when their addresses overlap:
//!   the same one, or one of them the wildcard. 127.0.0.1 and 127.0.0.2
//!   never do.
//! - The same address: refused unless both have SO_REUSEADDR; with it on
//!   the second only, WSAEACCES, else WSAEADDRINUSE.
//! - The first the wildcard, the second a specific address: let through,
//!   unless the first has SO_EXCLUSIVEADDRUSE (WSAEACCES).
//! - The first a specific address, the second the wildcard: let through,
//!   unless the second has SO_EXCLUSIVEADDRUSE (WSAEADDRINUSE).
//! - TCP and UDP alike; a socket only bound, listening, or connected from
//!   the port alike; another process's socket alike. A socket accepted on
//!   a listener closed since, and a connection in TIME_WAIT, hold the port
//!   for no bind.
//! - A socket bound to the port connects to another peer; to the peer of a
//!   connection of the port (live or in TIME_WAIT) it fails, WSAEADDRINUSE
//!   (ConnectEx: STATUS_ADDRESS_ALREADY_EXISTS).
//! - setsockopt: SO_EXCLUSIVEADDRUSE on a socket with SO_REUSEADDR, or the
//!   other way round, WSAEINVAL (clearing one first lets the other be set);
//!   SO_REUSEADDR is taken once bound, listening or connected too. Any
//!   value but 0 is TRUE (read back as 1); a length of 1 is taken.
//!
//! The table is OTW's, one for every process (`REGISTRY`): the host is
//! asked only to let the binds through (`std::shared_port`), so its own
//! meaning of SO_REUSEADDR never decides. On bare metal the kernel's
//! stack lets the binds through and gives a shared port's datagrams,
//! reports and connections to the socket Windows would (the one of the
//! address they came to over the wildcard's, else the first bound:
//! `otw-platform`'s `net_demux`, #1699). Not done: on a Unix host that
//! choice is the host's (Linux balances SO_REUSEPORT sockets); a socket
//! handed to another process gives up the port with its first holder's
//! closesocket.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::SocketAddrV4;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{WSAEACCES, WSAEADDRINUSE};

/// SO_REUSEADDR.
pub(super) const SO_REUSEADDR: u32 = 0x0004;
/// SO_EXCLUSIVEADDRUSE, `~SO_REUSEADDR`.
pub(super) const SO_EXCLUSIVEADDRUSE: u32 = !SO_REUSEADDR;

/// How long a connection this side closed first stays in TIME_WAIT: the
/// 120 seconds Microsoft documents as TcpTimedWaitDelay's default (not
/// measured: the run would wait two minutes).
const TIME_WAIT: Duration = Duration::from_secs(120);

/// What a socket asked of its port before it was bound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Reuse {
    #[default]
    Default,
    /// SO_REUSEADDR.
    Shared,
    /// SO_EXCLUSIVEADDRUSE.
    Exclusive,
}

/// Why Windows refuses a bind of `new` (with `new_reuse`) to the port of a
/// socket bound to `held` (with `held_reuse`): None when it lets it
/// through. The ports are taken to be the same.
pub(super) fn refusal(held: SocketAddrV4, held_reuse: Reuse, new: SocketAddrV4, new_reuse: Reuse) -> Option<u32> {
    let (held_any, new_any) = (held.ip().is_unspecified(), new.ip().is_unspecified());
    if !held_any && !new_any && held.ip() != new.ip() {
        return None;
    }
    if held_any == new_any {
        return match (held_reuse, new_reuse) {
            (Reuse::Shared, Reuse::Shared) => None,
            (_, Reuse::Shared) => Some(WSAEACCES),
            _ => Some(WSAEADDRINUSE),
        };
    }
    if held_any {
        (held_reuse == Reuse::Exclusive).then_some(WSAEACCES)
    } else {
        (new_reuse == Reuse::Exclusive).then_some(WSAEADDRINUSE)
    }
}

/// A socket's hold of its port.
struct Hold {
    id: u64,
    udp: bool,
    local: SocketAddrV4,
    reuse: Reuse,
    /// The peer it is connected to.
    remote: Option<SocketAddrV4>,
}

/// Every socket's port, and the connections in TIME_WAIT.
#[derive(Default)]
pub(super) struct Registry {
    next: u64,
    holds: Vec<Hold>,
    /// (local, remote, until).
    time_wait: Vec<(SocketAddrV4, SocketAddrV4, Instant)>,
}

/// Two local addresses of one port the same connection could have: the
/// same, or one the wildcard.
fn same_local(a: SocketAddrV4, b: SocketAddrV4) -> bool {
    a.port() == b.port() && (a.ip() == b.ip() || a.ip().is_unspecified() || b.ip().is_unspecified())
}

impl Registry {
    pub(super) const fn new() -> Self {
        Self { next: 0, holds: Vec::new(), time_wait: Vec::new() }
    }

    /// Whether a socket (UDP or TCP) may bind `local` (port 0: any free
    /// one, always).
    pub(super) fn check(&self, udp: bool, local: SocketAddrV4, reuse: Reuse) -> Result<(), u32> {
        if local.port() == 0 {
            return Ok(());
        }
        let refused = self.holds.iter().filter(|h| h.udp == udp && h.local.port() == local.port()).find_map(|h| refusal(h.local, h.reuse, local, reuse));
        refused.map_or(Ok(()), Err)
    }

    /// A socket now holds `local`: its number.
    pub(super) fn hold(&mut self, udp: bool, local: SocketAddrV4, reuse: Reuse) -> u64 {
        self.next += 1;
        self.holds.push(Hold { id: self.next, udp, local, reuse, remote: None });
        self.next
    }

    pub(super) fn release(&mut self, id: u64) {
        self.holds.retain(|h| h.id != id);
    }

    /// The socket `id` is connected to `remote` (None: no more). Its
    /// port is held as it was bound (a socket bound to the wildcard
    /// address holds it so connected too: `ra-bind tcp-conn`).
    pub(super) fn connected(&mut self, id: u64, remote: Option<SocketAddrV4>) {
        if let Some(hold) = self.holds.iter_mut().find(|h| h.id == id) {
            hold.remote = remote;
        }
    }

    /// The connection of `local` and `remote` was closed by this side
    /// first: it stays in TIME_WAIT.
    pub(super) fn closed_first(&mut self, local: SocketAddrV4, remote: SocketAddrV4, now: Instant) {
        self.time_wait.retain(|&(.., until)| until > now);
        self.time_wait.push((local, remote, now + TIME_WAIT));
    }

    /// Whether a TCP connection from `local` to `remote` would be one there
    /// is already (a live one, or one in TIME_WAIT).
    pub(super) fn pair_in_use(&self, local: SocketAddrV4, remote: SocketAddrV4, now: Instant) -> bool {
        self.holds.iter().any(|h| !h.udp && h.remote == Some(remote) && same_local(h.local, local))
            || self.time_wait.iter().any(|&(l, r, until)| r == remote && same_local(l, local) && until > now)
    }
}

/// The table of every process's sockets.
static REGISTRY: Mutex<Registry> = Mutex::new(Registry::new());

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A socket's hold of its port in [`REGISTRY`], let go when dropped.
pub(super) struct Claim(u64);

impl Drop for Claim {
    fn drop(&mut self) {
        registry().release(self.0);
    }
}

impl Claim {
    /// The sockets bound before it have a lower one.
    pub(super) fn order(&self) -> u64 {
        self.0
    }

    /// Its socket is connected to `remote` (None: its connection went,
    /// the socket kept for another: DisconnectEx or TransmitFile with
    /// TF_REUSE_SOCKET).
    pub(super) fn connected(&self, remote: Option<SocketAddrV4>) {
        registry().connected(self.0, remote);
    }
}

/// Whether a socket may bind `local`, as Windows decides.
pub(super) fn check(udp: bool, local: SocketAddrV4, reuse: Reuse) -> Result<(), u32> {
    registry().check(udp, local, reuse)
}

/// A socket bound to `local` (what the host gave) holds it.
pub(super) fn hold(udp: bool, local: SocketAddrV4, reuse: Reuse) -> Claim {
    Claim(registry().hold(udp, local, reuse))
}

/// A TCP connection this side ended first.
pub(super) fn closed_first(local: SocketAddrV4, remote: SocketAddrV4) {
    registry().closed_first(local, remote, Instant::now());
}

pub(super) fn pair_in_use(local: SocketAddrV4, remote: SocketAddrV4) -> bool {
    registry().pair_in_use(local, remote, Instant::now())
}

/// Whether the host must let others bind the port too: a port the
/// program chose (another socket may have it, or have had it), or one
/// whose socket asked to share it.
pub(super) fn host_shares(local: SocketAddrV4, reuse: Reuse) -> bool {
    local.port() != 0 || reuse == Reuse::Shared
}

/// setsockopt(SOL_SOCKET, SO_REUSEADDR or SO_EXCLUSIVEADDRUSE, value) of a
/// socket with `reuse`: what it has after, or the error.
pub(super) fn set_option(reuse: Reuse, option: u32, on: bool) -> Result<Reuse, u32> {
    use super::WSAEINVAL;
    match (option, on) {
        (SO_REUSEADDR, true) if reuse == Reuse::Exclusive => Err(WSAEINVAL),
        (SO_REUSEADDR, true) => Ok(Reuse::Shared),
        (SO_REUSEADDR, false) => Ok(if reuse == Reuse::Shared { Reuse::Default } else { reuse }),
        (_, true) if reuse == Reuse::Shared => Err(WSAEINVAL),
        (_, true) => Ok(Reuse::Exclusive),
        (_, false) => Ok(if reuse == Reuse::Exclusive { Reuse::Default } else { reuse }),
    }
}

/// getsockopt's value of `option` for a socket with `reuse`.
pub(super) fn get_option(reuse: Reuse, option: u32) -> u32 {
    let wanted = if option == SO_REUSEADDR { Reuse::Shared } else { Reuse::Exclusive };
    u32::from(reuse == wanted)
}

#[cfg(test)]
#[path = "binds_tests.rs"]
mod tests;
