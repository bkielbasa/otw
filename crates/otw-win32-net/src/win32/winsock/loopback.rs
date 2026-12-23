//! A datagram sent to a socket of the same process over loopback is there
//! when the send returns (#1645), as on Windows: a pending WSARecvFrom of
//! it ends first, its completion routine queued before the send's
//! (`bind1246.c apc1530 recvfrom-pending`), and a recvfrom right after
//! the send gets it.
//!
//! Linux's loopback hands the datagram to the receiving socket inside the
//! send; macOS's later, from its network input thread: right after
//! `send_to` returned, 9851, 9999 and 9989 of 10000 datagrams were not yet
//! readable on the Mac (up to 131 µs later), 0 of 30000 on Linux. So after
//! such a send OTW waits for the receiving socket to have a datagram,
//! briefly (a datagram the full buffer dropped never comes).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// How long a send waits for its datagram to reach the process's socket.
const DELIVERY: Duration = Duration::from_millis(50);

/// `socket` sent a datagram to `to`: if `to` is a loopback address of
/// another UDP socket of the process, wait until that socket has one.
pub(super) fn wait_delivered(state: &WinSockState, socket: u32, to: SocketAddrV4) {
    if !to.ip().is_loopback() {
        return;
    }
    let ours = |address: Option<SocketAddrV4>| address.is_some_and(|a| a.port() == to.port() && (a.ip() == to.ip() || a.ip().is_unspecified()));
    let Some(receiver) = state.sockets.iter().find(|&(&s, entry)| s != socket && matches!(entry.kind, GuestSocket::Udp(_)) && ours(entry.local_addr)) else {
        return;
    };
    let entry = receiver.1;
    let GuestSocket::Udp(udp) = &entry.kind else { return };
    // (A peek that blocks until one is there; a socket shared with another
    // process stays non-blocking on the host and does not wait.)
    let _ = udp.set_nonblocking(false);
    let _ = udp.set_read_timeout(Some(DELIVERY));
    let _ = udp.peek_from(&mut [0; 1]);
    let _ = udp.set_read_timeout(None);
    let _ = udp.set_nonblocking(entry.nonblocking);
}
