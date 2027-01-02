//! The control messages WSARecvMsg gives with a UDP datagram (#1550), as
//! `bind1246.c pk1550` (and `cm1785`, `rm1786`) saw them on Windows Server
//! 2025 and 2022, 32-bit and 64-bit:
//!
//! - setsockopt of IP_PKTINFO (19), IP_RECVECN (50) or IP_RECVTOS (40) at
//!   IPPROTO_IP asks for one message each; any value but 0 is on and
//!   getsockopt reads it back as 1 (4 bytes). IPV6_PKTINFO (19) and
//!   IPV6_RECVTCLASS (40) at IPPROTO_IPV6 are taken by an IPv4 socket and
//!   ask for the same as the IPv4 options of their number. IP_PKTINFO of a
//!   TCP socket is WSAEINVAL, set and get (the length 0). IP_DONTFRAGMENT
//!   (14) and IP_TOS (3) are kept and read back; IP_MTU_DISCOVER (71) is
//!   WSAEINVAL to set and reads 0.
//! - Each message is a WSACMSGHDR (the length, pointer-sized, then the
//!   level and the type) and its data, padded to the pointer size: the
//!   packet information (IN_PKTINFO: the address the datagram was sent to
//!   and the interface it came in on: loopback's 1 for 127.x, the adapter
//!   whose address it is for the machine's own), then the ECN bits and the
//!   type of service (an INT each, 0 on loopback whatever IP_TOS the
//!   sender set), in that order; Control.len their sum.
//! - Too little room (no buffer, too short): -1 WSAEMSGSIZE with the
//!   datagram taken and its count said, MSG_CTRUNC, Control.len the room
//!   needed; as many of the bytes as there is room for are written (a
//!   32-bit process's whole messages and then a header, [`fitted`]).
//!   Overlapped, it pends even with the datagram there and ends with
//!   STATUS_BUFFER_OVERFLOW (WSAGetOverlappedResult WSAEMSGSIZE), as a
//!   datagram longer than the buffers does (`pk-ov-room-8`).
//!
//! The address a datagram was sent to is the socket's own when it is bound
//! to one. Bound to the wildcard, OTW's sockets do not say it: a datagram
//! from the machine itself was sent to the address it came from (what
//! Windows and the host both pick as the source of a datagram to one of
//! the machine's addresses), one from another machine to the address of
//! the adapter on its network.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, SocketAddrV4};

use crate::win32::nt6::net::Adapter;

const IPPROTO_IP: u32 = 0;
const IPPROTO_IPV6: u32 = 41;
const IP_TOS: u32 = 3;
const IP_DONTFRAGMENT: u32 = 14;
const IP_PKTINFO: u32 = 19;
const IP_RECVTOS: u32 = 40;
const IP_RECVECN: u32 = 50;
const IP_MTU_DISCOVER: u32 = 71;
const WSAEINVAL: u32 = 10022;
/// The interface index of the loopback adapter.
const LOOPBACK_INDEX: u32 = 1;

/// What a socket asked for with setsockopt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Asked {
    pktinfo: bool,
    ecn: bool,
    tos: bool,
    dont_fragment: bool,
    /// IP_TOS as set (0 until then).
    tos_value: u32,
}

impl Asked {
    pub(super) fn new(tcp: bool) -> Self {
        Self { dont_fragment: tcp, ..Self::default() }
    }

    /// Whether any message is asked for.
    pub(super) fn any(&self) -> bool {
        self.pktinfo || self.ecn || self.tos
    }
}

/// The option `(level, name)` an IPv4 socket's setsockopt and getsockopt
/// answer here.
pub(super) fn is_known(level: u32, name: u32) -> bool {
    known(level, name)
}

fn known(level: u32, name: u32) -> bool {
    matches!((level, name), (IPPROTO_IP, IP_TOS | IP_DONTFRAGMENT | IP_PKTINFO | IP_RECVTOS | IP_RECVECN | IP_MTU_DISCOVER) | (IPPROTO_IPV6, IP_PKTINFO | IP_RECVTOS))
}

/// setsockopt(level, name) of a socket (`udp`: a datagram socket) with the
/// value's bytes (up to 4): `None` if the option is not one of these, else
/// the error it fails with.
pub(super) fn set_option(asked: &mut Asked, udp: bool, level: u32, name: u32, value: &[u8]) -> Option<Result<(), u32>> {
    if !known(level, name) {
        return None;
    }
    let number = value.iter().rev().fold(0u32, |n, &b| n << 8 | u32::from(b));
    let on = number != 0;
    match (level, name) {
        (_, IP_PKTINFO | IP_RECVTOS | IP_RECVECN) if !udp => return Some(Err(WSAEINVAL)),
        (IPPROTO_IP, IP_MTU_DISCOVER) => return Some(Err(WSAEINVAL)),
        (_, IP_PKTINFO) => asked.pktinfo = on,
        (_, IP_RECVTOS) => asked.tos = on,
        (_, IP_RECVECN) => asked.ecn = on,
        (_, IP_DONTFRAGMENT) => asked.dont_fragment = on,
        _ => asked.tos_value = number,
    }
    Some(Ok(()))
}

/// getsockopt(level, name): `None` if not one of these, else the value
/// (4 bytes) or the error.
pub(super) fn get_option(asked: &Asked, udp: bool, level: u32, name: u32) -> Option<Result<u32, u32>> {
    if !known(level, name) {
        return None;
    }
    Some(match (level, name) {
        (_, IP_PKTINFO | IP_RECVTOS | IP_RECVECN) if !udp => Err(WSAEINVAL),
        (IPPROTO_IP, IP_MTU_DISCOVER) => Ok(0),
        (_, IP_PKTINFO) => Ok(u32::from(asked.pktinfo)),
        (_, IP_RECVTOS) => Ok(u32::from(asked.tos)),
        (_, IP_RECVECN) => Ok(u32::from(asked.ecn)),
        (_, IP_DONTFRAGMENT) => Ok(u32::from(asked.dont_fragment)),
        _ => Ok(asked.tos_value),
    })
}

/// One message: its header (`wide`: 64-bit) and data, padded.
fn push(out: &mut Vec<u8>, wide: bool, kind: u32, data: &[u8]) {
    let header = if wide { 16 } else { 12 };
    let length = header + data.len();
    if wide {
        out.extend((length as u64).to_le_bytes());
    } else {
        out.extend((length as u32).to_le_bytes());
    }
    out.extend(IPPROTO_IP.to_le_bytes());
    out.extend(kind.to_le_bytes());
    out.extend(data);
    let align = if wide { 8 } else { 4 };
    out.resize(out.len().next_multiple_of(align), 0);
}

/// The control messages of a datagram sent to `to` that came in on the
/// interface `interface`, in a 64-bit (`wide`) or 32-bit process's layout.
pub(super) fn messages(asked: &Asked, wide: bool, to: Ipv4Addr, interface: u32) -> Vec<u8> {
    let mut out = Vec::new();
    if asked.pktinfo {
        let mut data = to.octets().to_vec();
        data.extend(interface.to_le_bytes());
        push(&mut out, wide, IP_PKTINFO, &data);
    }
    // (The ECN bits and the type of service: 0 on loopback, as Windows
    // gave them whatever the sender set.)
    if asked.ecn {
        push(&mut out, wide, IP_RECVECN, &0u32.to_le_bytes());
    }
    if asked.tos {
        push(&mut out, wide, IP_TOS, &0u32.to_le_bytes());
    }
    out
}

/// Where a datagram from `from` was sent to, and the interface it came in
/// on, for a socket bound to `local`, on a machine with `adapters`.
pub(super) fn destination(adapters: &[Adapter], local: Option<SocketAddrV4>, from: SocketAddrV4) -> (Ipv4Addr, u32) {
    let index_of = |address: Ipv4Addr| {
        if address.is_loopback() {
            return Some(LOOPBACK_INDEX);
        }
        adapters.iter().find(|adapter| adapter.address.is_some_and(|(own, _)| own == address)).map(|adapter| adapter.index)
    };
    let bound = local.map(|local| *local.ip()).filter(|ip| !ip.is_unspecified());
    if let Some(to) = bound {
        return (to, index_of(to).unwrap_or(0));
    }
    // From the machine itself: to the address it came from.
    if let Some(index) = index_of(*from.ip()) {
        return (*from.ip(), index);
    }
    // From another machine: to the adapter on its network, or the first
    // with an address.
    let on_network = |adapter: &&Adapter| {
        adapter.address.is_some_and(|(own, prefix)| {
            let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - u32::from(prefix.min(32))) };
            !adapter.loopback() && u32::from(own) & mask == u32::from(*from.ip()) & mask
        })
    };
    let card = adapters.iter().find(on_network).or_else(|| adapters.iter().find(|adapter| !adapter.loopback() && adapter.address.is_some()));
    card.and_then(|adapter| adapter.address.map(|(own, _)| (own, adapter.index))).unwrap_or((Ipv4Addr::UNSPECIFIED, 0))
}

/// What of `messages` goes into a control buffer of `room` bytes (`wide`:
/// a 64-bit process), and whether all fit. Short of room a 64-bit process
/// gets the first `room` bytes, a 32-bit one each message whole while it
/// fits and then the header of the next if that fits (`pk-room-mid`:
/// 16 bytes, the 12 of the first header; `pk-room-4`: none).
pub(super) fn fitted(messages: &[u8], room: u32, wide: bool) -> (&[u8], bool) {
    let room = room as usize;
    if room >= messages.len() {
        return (messages, true);
    }
    if wide {
        return (&messages[..room], false);
    }
    let mut at = 0;
    while at + 12 <= room {
        let length = u32::from_le_bytes(messages[at..at + 4].try_into().unwrap_or([0; 4])) as usize;
        if at + length > room {
            return (&messages[..at + 12], false);
        }
        at += length.next_multiple_of(4);
    }
    (&messages[..at.min(room)], false)
}

#[cfg(test)]
#[path = "cmsg_tests.rs"]
mod cmsg_tests;
