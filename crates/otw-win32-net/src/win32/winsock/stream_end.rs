//! How a stream socket's connection ends: gracefully (FIN) or by a reset
//! (#1649), as `bind1246.c rd1618` saw it on Windows Server 2025 and 2022,
//! 32-bit and 64-bit alike (run 51329810151):
//!
//! - SO_LINGER reads as {onoff, linger} (two u_shorts), {0, 0} at first;
//!   SO_DONTLINGER as a BOOL, the inverse of onoff (TRUE at first).
//!   SO_DONTLINGER FALSE turns onoff on (the timeout kept), TRUE off.
//!   SO_LINGER given fewer than 4 bytes fails with WSAEFAULT.
//! - closesocket resets the connection with SO_LINGER on ({1, 0} and
//!   {1, 1} alike; after SO_DONTLINGER FALSE too), and with data received
//!   and not read: the peer's recv fails with WSAECONNRESET, none of what
//!   was sent read though it had come, its send too. With SO_LINGER off,
//!   nothing left unread, or the socket shut for sending first, the peer
//!   reads the data and the end.
//! - A synchronous TransmitFile that CancelIoEx ended (`bind1246.c tf1646`
//!   and `rd1618`) resets the connection at once and leaves the socket
//!   aborted: every send and recv fails with WSAECONNABORTED, WSAPoll says
//!   POLLHUP|POLLERR|POLLWRNORM, select readable and writable, an event
//!   selection records FD_WRITE and FD_CLOSE with WSAECONNABORTED;
//!   getpeername and shutdown succeed. The peer's recv fails with
//!   WSAECONNRESET.
//!
//! A reset is the host socket closed abortively (`tcp_end::reset_on_close`:
//! SO_LINGER 0 on a host, the bare-metal stack's RST); the aborted socket
//! keeps its names and loses its host socket. A peer's reset the host says
//! (SO_ERROR) stays the socket's: what it had not read is gone, as on
//! Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) const SO_LINGER: u32 = 0x0080;
pub(super) const SO_DONTLINGER: u32 = !SO_LINGER;

/// How a stream socket's connection is to end, and how it did.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct End {
    /// SO_LINGER's onoff and linger.
    pub(super) linger_on: bool,
    pub(super) linger: u16,
    /// shutdown for sending asked (a FIN sent or to be).
    pub(super) shut_sending: bool,
    /// shutdown for receiving asked (SD_RECEIVE, SD_BOTH; #2033): FIONREAD
    /// says 0, a recv fails (`receive_shut`). The host's read side is left
    /// open, so the data that came stays there to be told from none.
    pub(super) shut_receiving: bool,
    /// Reset under it (a cancelled synchronous TransmitFile): its calls
    /// fail with WSAECONNABORTED.
    pub(super) aborted: bool,
}

/// setsockopt(SOL_SOCKET, `option`) of SO_LINGER or SO_DONTLINGER, the
/// value at `at`, `length` bytes: `None` for another option, else Ok or
/// the WinSock error.
pub(super) fn set_option(entry: &mut SocketEntry, memory: &mut dyn GuestMemory, option: u32, at: u64, length: u32) -> Option<Result<(), u32>> {
    match option {
        SO_LINGER => {
            if length < 4 {
                return Some(Err(WSAEFAULT));
            }
            let Some(value) = memory.read_u32_at(at) else { return Some(Err(WSAEFAULT)) };
            entry.end.linger_on = value & 0xffff != 0;
            entry.end.linger = (value >> 16) as u16;
            Some(Ok(()))
        }
        SO_DONTLINGER => {
            let Some(value) = memory.read_u32_at(at) else { return Some(Err(WSAEFAULT)) };
            entry.end.linger_on = value == 0;
            Some(Ok(()))
        }
        _ => None,
    }
}

/// getsockopt(SOL_SOCKET, `option`) of SO_LINGER or SO_DONTLINGER: its
/// value as 4 bytes.
pub(super) fn get_option(entry: &SocketEntry, option: u32) -> Option<u32> {
    match option {
        SO_LINGER => Some(u32::from(entry.end.linger_on) | u32::from(entry.end.linger) << 16),
        SO_DONTLINGER => Some(u32::from(!entry.end.linger_on)),
        _ => None,
    }
}

/// Whether `stream` has data received and not read (it waits for none).
fn unread(stream: &Host<TcpStream>, nonblocking: bool) -> bool {
    let _ = stream.set_nonblocking(true);
    let there = stream.peek(&mut [0u8; 1]).is_ok_and(|n| n > 0);
    let _ = stream.set_nonblocking(nonblocking);
    there
}

/// closesocket of `entry` (its last handle): whether it resets the
/// connection; if so its host socket is made to (what its sends took and
/// the host's socket did not is the caller's to drop). Not a socket
/// another process has too: closing it here closes nothing.
pub(super) fn close_resets(entry: &mut SocketEntry) -> bool {
    let nonblocking = entry.nonblocking;
    let GuestSocket::TcpStream(stream) = &entry.kind else { return false };
    if stream.shared() {
        return false;
    }
    let resets = (entry.end.linger_on && !entry.end.shut_sending) || unread(stream, nonblocking);
    resets && std::tcp_end::reset_on_close(stream).is_ok()
}

/// Reset the connection under `entry` now (a cancelled synchronous
/// TransmitFile): its host socket closed abortively, the socket aborted.
pub(super) fn abort(entry: &mut SocketEntry) {
    if let GuestSocket::TcpStream(stream) = &entry.kind {
        let _ = std::tcp_end::reset_on_close(stream);
        entry.kind = GuestSocket::Unbound { af: AF_INET as i32, kind: SOCK_STREAM, protocol: 6 };
    }
    super::stream_send::abort(entry);
    entry.end.aborted = true;
}

/// `entry`'s connection is gone and the socket may connect again
/// (TF_REUSE_SOCKET): how that connection ended goes with it, or the next
/// one's sends fail with WSAESHUTDOWN (#2639). Its SO_LINGER stays.
pub(super) fn reused(entry: &mut SocketEntry) {
    let End { linger_on, linger, .. } = entry.end;
    entry.end = End { linger_on, linger, ..End::default() };
    entry.reset = false;
}

/// The error a send or receive of `entry` fails with at once: its
/// connection reset under it (WSAECONNABORTED) or by the peer
/// (WSAECONNRESET, its own reads too: `rd-linger0-peer-send`).
pub(super) fn failed(entry: &mut SocketEntry) -> Option<u32> {
    if entry.end.aborted {
        return Some(WSAECONNABORTED);
    }
    reset_seen(entry).then_some(WSAECONNRESET)
}

/// The error a receive of `entry` fails with once its receive side was
/// shut down locally (`fion2022.c sd2033`, #2033): WSAECONNABORTED when
/// data was waiting or came after (Windows resets the connection), else
/// WSAESHUTDOWN; a datagram socket's always WSAESHUTDOWN.
pub(super) fn receive_shut(entry: &SocketEntry) -> Option<u32> {
    if !entry.end.shut_receiving {
        return None;
    }
    let data = matches!(&entry.kind, GuestSocket::TcpStream(stream) if unread(stream, entry.nonblocking));
    Some(if data { WSAECONNABORTED } else { WSAESHUTDOWN })
}

/// Whether the host says `entry`'s connection was reset (the peer's RST):
/// so it stays (`SocketEntry::reset`).
pub(super) fn reset_seen(entry: &mut SocketEntry) -> bool {
    if !entry.reset {
        if let GuestSocket::TcpStream(stream) = &entry.kind {
            entry.reset = std::tcp_end::reset_seen(stream);
        }
    }
    entry.reset
}

#[cfg(test)]
#[path = "stream_end_tests.rs"]
mod tests;
