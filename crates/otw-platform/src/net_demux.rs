//! What the bare-metal kernel's network stack decides itself about its
//! sockets (it is not smoltcp's to decide), here to be tested on a host:
//!
//! - Which socket of a port shared by several (#1699: Windows lets
//!   SO_REUSEADDR binds and a wildcard and a specific address side by
//!   side, WinSock's `binds` table says which) gets a datagram or a
//!   connection: as `bind1246.c ra1575` saw on Windows (run 51343447978,
//!   its `gets=` and `accepts=`), the socket of the address it came to
//!   over the wildcard's, else the first bound ([`receiver`]).
//! - A UDP socket's ICMP port unreachable reports (#1697): the report
//!   another computer sends ([`port_unreachable`]), and a socket's
//!   datagrams and reports in the order they came ([`Inbox`]: a receive at
//!   a report fails once, as on Windows, `ra1575`'s `ra-udp`). Of a shared
//!   port, Windows gives the report not to the socket that sent the
//!   datagram but to the one a datagram to its sender's address would go
//!   to ([`receiver`] of the datagram's source: `bind1246.c sp1699`, run
//!   51389575045, `testdata/sp1699-windows.txt`).

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

use core::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::collections::VecDeque;

/// Of `sockets` (each with the address it is bound to, in the order they
/// were bound), the one a datagram or connection to `to` goes to: one
/// bound to `to`'s address, the first such; else the first bound to the
/// wildcard; None when no socket has the port at that address.
pub fn receiver<I>(sockets: impl IntoIterator<Item = (I, SocketAddrV4)>, to: SocketAddrV4) -> Option<I> {
    let mut wildcard = None;
    for (id, at) in sockets {
        if at.port() != to.port() {
            continue;
        }
        if at.ip().is_unspecified() {
            wildcard = wildcard.or(Some(id));
        } else if at.ip() == to.ip() {
            return Some(id);
        }
    }
    wildcard
}

/// Whether two binds of one port would take the same datagrams or
/// connections (the same address, or one of them the wildcard): what a
/// bind that does not share its port is refused for.
pub fn overlap(a: SocketAddrV4, b: SocketAddrV4) -> bool {
    a.port() == b.port() && (a.ip() == b.ip() || a.ip().is_unspecified() || b.ip().is_unspecified())
}

/// The datagram an Ethernet frame's ICMP port unreachable (type 3, code
/// 3) is about, when it was a UDP one: where it went from (an address and
/// port of this computer's) and where to; None for any other frame.
pub fn port_unreachable(frame: &[u8]) -> Option<(SocketAddrV4, SocketAddrV4)> {
    if frame.get(12..14)? != [0x08, 0x00] {
        return None;
    }
    let ip = ipv4(&frame[14..])?;
    // ICMP, the whole packet (no later fragment).
    if ip[9] != 1 || u16::from_be_bytes([ip[6], ip[7]]) & 0x1FFF != 0 {
        return None;
    }
    let icmp = &ip[header_length(ip)..];
    if icmp.get(..2)? != [3, 3] {
        return None;
    }
    // The datagram's IP header and its first eight bytes, as sent.
    let sent = ipv4(icmp.get(8..)?)?;
    if sent[9] != 17 {
        return None;
    }
    let udp = sent.get(header_length(sent)..header_length(sent) + 4)?;
    let from = SocketAddrV4::new(Ipv4Addr::new(sent[12], sent[13], sent[14], sent[15]), u16::from_be_bytes([udp[0], udp[1]]));
    let to = SocketAddrV4::new(Ipv4Addr::new(sent[16], sent[17], sent[18], sent[19]), u16::from_be_bytes([udp[2], udp[3]]));
    Some((from, to))
}

fn header_length(ip: &[u8]) -> usize {
    usize::from(ip[0] & 0x0F) * 4
}

/// An IPv4 header (version 4, its length there).
fn ipv4(ip: &[u8]) -> Option<&[u8]> {
    let first = *ip.first()?;
    let length = usize::from(first & 0x0F) * 4;
    (first >> 4 == 4 && length >= 20 && ip.len() >= length).then_some(ip)
}

enum Arrival {
    Datagram(Vec<u8>, SocketAddr),
    /// A report of a datagram to this address.
    Unreachable(SocketAddr),
}

/// What a receive got from an [`Inbox`].
#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    /// A datagram: the bytes put in the buffer (the rest of a longer one
    /// is gone, unless peeked at), and its sender.
    Datagram { copied: usize, from: SocketAddr },
    /// A report: the receive fails (its address handed over, [`Inbox::reports`]).
    Unreachable,
    Empty,
}

/// A UDP socket's datagrams and reports, in the order they came.
#[derive(Default)]
pub struct Inbox {
    arrivals: VecDeque<Arrival>,
    /// The datagrams' bytes.
    bytes: usize,
    /// The reports receives came to, not taken yet.
    told: VecDeque<SocketAddr>,
}

impl Inbox {
    /// The bytes of datagrams a socket holds at most: those that come
    /// beyond are dropped.
    pub const BYTES: usize = 256 * 1024;
    /// The reports a socket holds at most (each of the queue and of those
    /// handed over).
    const REPORTS: usize = 64;

    /// A datagram came: false when it is dropped (no room).
    pub fn datagram(&mut self, data: &[u8], from: SocketAddr) -> bool {
        if self.bytes + data.len() > Self::BYTES {
            return false;
        }
        self.bytes += data.len();
        self.arrivals.push_back(Arrival::Datagram(data.to_vec(), from));
        true
    }

    /// A report of a datagram to `to` came.
    pub fn unreachable(&mut self, to: SocketAddr) {
        if self.arrivals.iter().filter(|a| matches!(a, Arrival::Unreachable(_))).count() < Self::REPORTS {
            self.arrivals.push_back(Arrival::Unreachable(to));
        }
    }

    /// The next datagram into `buffer` (`peek`: it stays), or a report:
    /// the receive fails and the report is handed over, peek or not (the
    /// library keeps it for the receive that takes it).
    pub fn receive(&mut self, buffer: &mut [u8], peek: bool) -> Received {
        match self.arrivals.front() {
            None => Received::Empty,
            Some(Arrival::Datagram(data, from)) => {
                let (copied, from, length) = (buffer.len().min(data.len()), *from, data.len());
                buffer[..copied].copy_from_slice(&data[..copied]);
                if !peek {
                    self.arrivals.pop_front();
                    self.bytes -= length;
                }
                Received::Datagram { copied, from }
            }
            Some(&Arrival::Unreachable(to)) => {
                self.arrivals.pop_front();
                if self.told.len() == Self::REPORTS {
                    self.told.pop_front();
                }
                self.told.push_back(to);
                Received::Unreachable
            }
        }
    }

    /// The reports receives came to, oldest first, taken.
    pub fn reports(&mut self) -> Vec<SocketAddr> {
        self.told.drain(..).collect()
    }
}

#[cfg(test)]
#[path = "net_demux_tests.rs"]
mod tests;
