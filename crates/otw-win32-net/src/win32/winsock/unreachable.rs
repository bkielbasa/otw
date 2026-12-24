//! A UDP socket told a datagram it sent found no one (an ICMP port
//! unreachable, #1546), as `bind1246.c ra1575` saw it on Windows Server
//! 2025 and 2022, 32-bit and 64-bit alike:
//!
//! - Each report is one receive's failure, connected socket or not:
//!   recvfrom, recv and WSARecvFrom fail with WSAECONNRESET (recvfrom
//!   writing the address the datagram went to, its length 16), a blocking
//!   one at once, one waiting when it comes too; an overlapped one under
//!   way ends with STATUS_PORT_UNREACHABLE. Two datagrams, two reports.
//!   MSG_PEEK reports it and leaves it. Datagrams that came before it
//!   come before it, those after it after.
//! - Sends are not refused for it. It makes the socket readable (select,
//!   WSAPoll POLLRDNORM, FD_READ with no error); FIONREAD is 1 with no
//!   datagram there; SO_ERROR stays 0.
//! - WSAIoctl(SIO_UDP_CONNRESET, FALSE) drops reports that come from then
//!   on (those there already stay); TRUE (any value but 0) keeps them
//!   again. Its input is a BOOL: none, or a length of 0, WSAEFAULT; a
//!   length of 1 or 8 is taken; nothing is written to the count of bytes
//!   returned. Of a TCP socket WSAEINVAL.
//!
//! The host says so as an error of a receive (or of a send) of its socket,
//! the reports and their addresses in its queue (`std::udp_reports`,
//! #1697: Linux's IP_RECVERR error queue, the bare-metal kernel's own;
//! macOS tells a connected socket only, its peer the address). Here the
//! report goes behind the datagrams held already (`hold_datagrams`) only
//! when it was seen after them; one the host says while datagrams are
//! still in its socket comes first, as the host gives it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

use super::{GuestSocket, SocketEntry, WinSockState, SOCK_DGRAM};
use crate::win32::{ApiContext, GuestMemory};

/// SIO_UDP_CONNRESET, `_WSAIOW(IOC_VENDOR, 12)`.
pub(crate) const SIO_UDP_CONNRESET: u32 = 0x9800_000C;

/// A UDP host socket's reports not yet taken (every process with the
/// socket sees the same).
#[derive(Default)]
pub(super) struct Reports {
    /// Where each datagram went that found no one, in order.
    queue: Mutex<VecDeque<SocketAddr>>,
    /// SIO_UDP_CONNRESET FALSE: reports that come are dropped.
    off: AtomicBool,
    /// The address of the report a receive last failed for.
    last: Mutex<Option<SocketAddr>>,
}

impl Reports {
    fn queue(&self) -> std::sync::MutexGuard<'_, VecDeque<SocketAddr>> {
        self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A report came (for a datagram to `to`).
    pub(super) fn came(&self, to: SocketAddr) {
        if !self.off.load(Relaxed) {
            self.queue().push_back(to);
        }
    }

    /// The next report, for a receive (`peek`: left there).
    pub(super) fn take(&self, peek: bool) -> Option<SocketAddr> {
        let mut queue = self.queue();
        let to = if peek { queue.front().copied() } else { queue.pop_front() }?;
        *self.last.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(to);
        Some(to)
    }

    pub(super) fn pending(&self) -> bool {
        !self.queue().is_empty()
    }

    /// Where the datagram went whose report a receive last failed for.
    pub(super) fn last(&self) -> Option<SocketAddr> {
        *self.last.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// SIO_UDP_CONNRESET.
    pub(super) fn set_reporting(&self, on: bool) {
        self.off.store(!on, Relaxed);
    }
}

/// What a receive fails with for a report (WSAECONNRESET).
pub(super) fn error() -> std::io::Error {
    std::io::Error::from(std::io::ErrorKind::ConnectionReset)
}

/// Whether a host socket's error is its system's sign of reports of
/// datagrams that found no one (a UDP socket's ECONNREFUSED; on Linux the
/// errno of any ICMP error, its queue read for the reports by
/// [`host_said`]).
pub(super) fn is_report(error: &std::io::Error) -> bool {
    std::udp_reports::is_icmp_error(error)
}

/// The host socket's error said it has reports: each is kept, with where
/// its datagram went (Linux, bare metal: the system's queue of them, none
/// when the error was the leftover of reports taken already); where the
/// system keeps none (macOS) the error is one report, of `peer` (a
/// connected socket's).
pub(super) fn host_said(socket: &super::Host<super::UdpSocket>, peer: SocketAddr) {
    match std::udp_reports::take(socket) {
        Some(reports) => reports.into_iter().for_each(|to| socket.reports().came(to)),
        None => socket.reports().came(peer),
    }
}

/// What WSAIoctl(SIO_UDP_CONNRESET) asks, from its input (the BOOL's
/// bytes, None for no buffer): to report, or the error.
pub(super) fn wanted(input: Option<Vec<u8>>) -> Result<bool, u32> {
    let input = input.filter(|bytes| !bytes.is_empty()).ok_or(super::WSAEFAULT)?;
    Ok(input.iter().any(|&b| b != 0))
}

/// WSAIoctl(socket, SIO_UDP_CONNRESET, input, its length): 0 or the
/// error. A socket not bound yet keeps it for the host socket it gets
/// ([`adopt`]).
pub(crate) fn control(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: u32, input: u64, length: u32) -> Result<(), u32> {
    let mut shared = ctx.shared.borrow_mut();
    let Some(entry) = shared.ext.get_mut::<WinSockState>().entry(socket) else {
        return Err(super::WSAENOTSOCK);
    };
    if !matches!(entry.kind, GuestSocket::Udp(_) | GuestSocket::Unbound { kind: SOCK_DGRAM, .. }) {
        return Err(super::WSAEINVAL);
    }
    let bytes = (input != 0).then(|| memory.read_bytes_at(input, length.min(4) as usize).unwrap_or_default());
    let on = wanted(bytes)?;
    entry.reports_off = !on;
    adopt(entry);
    Ok(())
}

/// A UDP socket's host socket reports as SIO_UDP_CONNRESET asked, the
/// host keeping its reports (`udp_reports::watch`, #1697).
pub(super) fn adopt(entry: &SocketEntry) {
    if let GuestSocket::Udp(socket) = &entry.kind {
        std::udp_reports::watch(socket);
        socket.reports().set_reporting(!entry.reports_off);
    }
}

#[cfg(test)]
#[path = "unreachable_tests.rs"]
mod tests;
