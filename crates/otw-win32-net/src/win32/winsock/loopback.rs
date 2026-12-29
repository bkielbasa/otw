//! A datagram sent or a stream connected to a socket of the same process
//! over loopback is there when the call returns (#1645, #2639), as on
//! Windows: a pending WSARecvFrom ends first, its completion routine queued
//! before the send's (`bind1246.c apc1530 recvfrom-pending`), a recvfrom
//! right after the send gets it, and a non-blocking accept or selection of
//! the listener right after a blocking connect sees the connection
//! (`ws2265.c acc-answer*`, `acc-event-*`).
//!
//! Linux's loopback hands both to the receiving socket inside the call;
//! macOS's later, from its network input thread: right after `send_to`
//! returned, 9851, 9999 and 9989 of 10000 datagrams were not yet readable
//! on the Mac (up to 131 µs later), 0 of 30000 on Linux, and a blocking
//! `connect`'s third packet reaches the listener's accept queue the same
//! way. So after such a send or connect OTW waits briefly for the
//! process's receiving socket to have it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// How long a send or connect waits for loopback delivery to reach the
/// process's socket.
const DELIVERY: Duration = Duration::from_millis(50);

/// Whether `address` is `to`'s port on `to` or the wildcard.
fn matches_loopback(address: Option<SocketAddrV4>, to: SocketAddrV4) -> bool {
    address.is_some_and(|a| a.port() == to.port() && (a.ip() == to.ip() || a.ip().is_unspecified()))
}

/// `socket` sent a datagram to `to`: if `to` is a loopback address of
/// another UDP socket of the process, wait until that socket has one.
pub(super) fn wait_delivered(state: &WinSockState, socket: u32, to: SocketAddrV4) {
    if !to.ip().is_loopback() {
        return;
    }
    let Some(receiver) = state.sockets.iter().find(|&(&s, entry)| s != socket && matches!(entry.kind, GuestSocket::Udp(_)) && matches_loopback(entry.local_addr, to)) else {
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
    crate::win32::kobj::socket_activity();
}

/// A stream socket of the process at `from` connected to `to`: if `to` is
/// a loopback address of an unshared listening socket of the process, wait
/// until that connection is in the listener's queue (#2639).
pub(super) fn wait_connected(state: &mut WinSockState, from: Option<SocketAddrV4>, to: SocketAddrV4) {
    if !to.ip().is_loopback() {
        return;
    }
    let Some(from) = from else { return };
    let listens = state.sockets.values().any(|entry| {
        matches_loopback(entry.local_addr, to)
            && entry.listens_tcp
            && matches!(&entry.kind, GuestSocket::TcpListener { listener, .. } if !listener.shared())
    });
    if !listens {
        return;
    }
    let wanted = SocketAddr::V4(from);
    let program = state.program.clone();
    let started = Instant::now();
    while started.elapsed() < DELIVERY {
        let mut done = false;
        for entry in state.sockets.values_mut() {
            if !matches_loopback(entry.local_addr, to) || !(entry.listens_tcp || shared_listeners::shares(entry)) {
                continue;
            }
            let nonblocking = entry.nonblocking;
            let GuestSocket::TcpListener { listener, pending } = &mut entry.kind else { continue };
            if listener.shared() {
                continue;
            }
            if pending.iter().any(|(_, peer)| *peer == wanted) {
                done = true;
                break;
            }
            let local = listener.local_addr().ok().and_then(ipv4);
            let _ = listener.set_nonblocking(true);
            while let Ok((stream, peer)) = listener.accept() {
                let ours = peer == wanted;
                if connection_allowed(&program, local, peer) {
                    pending.push_back((stream, peer));
                }
                if ours {
                    done = true;
                    break;
                }
            }
            let _ = listener.set_nonblocking(nonblocking);
            if done {
                break;
            }
        }
        if done {
            break;
        }
        std::thread::yield_now();
    }
    shared_listeners::gather(state);
    crate::win32::kobj::socket_activity();
}
