//! The firewall where frames come in from the network card and go out to
//! it (the bare-metal kernel's network stack asks this before its TCP/IP
//! sees a frame): a connection request (TCP SYN) to a listening port is
//! let through only when the listener's filter (`inbound_filter`) says
//! so, and in stealth (the firewall on, as on Windows) requests to ports
//! nobody listens on are dropped and no "port unreachable" goes out, so
//! another computer gets no answer from a blocked or closed port.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

use super::InboundFilter;

/// The TCP port and source of a connection request (SYN without ACK) in an
/// Ethernet frame; None for any other frame.
pub fn connection_request(frame: &[u8]) -> Option<(u16, SocketAddr)> {
    let ip = ipv4(frame)?;
    let header = usize::from(ip[0] & 0x0F) * 4;
    // TCP, and the first fragment (only it has the TCP header).
    if ip[9] != 6 || u16::from_be_bytes([ip[6], ip[7]]) & 0x1FFF != 0 {
        return None;
    }
    let tcp = ip.get(header..header + 20)?;
    let flags = tcp[13];
    if flags & 0x02 == 0 || flags & 0x10 != 0 {
        return None;
    }
    let source = Ipv4Addr::new(ip[12], ip[13], ip[14], ip[15]);
    let from = SocketAddr::V4(SocketAddrV4::new(source, u16::from_be_bytes([tcp[0], tcp[1]])));
    Some((u16::from_be_bytes([tcp[2], tcp[3]]), from))
}

/// Whether an Ethernet frame is an ICMP "port unreachable" (the answer to
/// a datagram for a port nobody has).
pub fn port_unreachable(frame: &[u8]) -> bool {
    let Some(ip) = ipv4(frame) else {
        return false;
    };
    let header = usize::from(ip[0] & 0x0F) * 4;
    ip[9] == 1 && ip.get(header..header + 2) == Some(&[3, 3])
}

/// The IPv4 packet in an Ethernet frame (its header checked for length).
fn ipv4(frame: &[u8]) -> Option<&[u8]> {
    if frame.len() < 14 + 20 || frame[12..14] != [0x08, 0x00] {
        return None;
    }
    let ip = &frame[14..];
    let header = usize::from(ip[0] & 0x0F) * 4;
    (ip[0] >> 4 == 4 && header >= 20 && ip.len() >= header).then_some(ip)
}

/// What the network card's frames go through.
pub struct FrameFilter {
    /// The ports listened on for other computers, each with the filter
    /// the firewall gave (None: not yet, all get through).
    listeners: BTreeMap<u16, Option<InboundFilter>>,
    /// Requests to closed ports go unanswered (the firewall is on).
    pub stealth: bool,
}

impl Default for FrameFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameFilter {
    /// The firewall is on until the policy says otherwise.
    pub fn new() -> Self {
        Self { listeners: BTreeMap::new(), stealth: true }
    }

    /// Something listens on `port` for other computers.
    pub fn listen(&mut self, port: u16) {
        self.listeners.entry(port).or_insert(None);
    }

    /// The firewall's filter for the listener on `port`.
    pub fn set_filter(&mut self, port: u16, filter: Option<InboundFilter>) {
        self.listeners.insert(port, filter);
    }

    /// Nothing listens on `port` any more.
    pub fn closed(&mut self, port: u16) {
        self.listeners.remove(&port);
    }

    /// Whether a frame from the card goes on to TCP/IP.
    pub fn admits(&self, frame: &[u8]) -> bool {
        let Some((port, from)) = connection_request(frame) else {
            return true;
        };
        match self.listeners.get(&port) {
            Some(filter) => filter.as_ref().is_none_or(|filter| filter(from)),
            None => !self.stealth,
        }
    }

    /// Whether a frame TCP/IP made goes out to the card.
    pub fn sends(&self, frame: &[u8]) -> bool {
        !(self.stealth && port_unreachable(frame))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::sync::Arc;

    /// An Ethernet frame with an IPv4 TCP segment from 10.0.2.2:`from` to
    /// port `to` with `flags`.
    fn tcp(from: u16, to: u16, flags: u8) -> Vec<u8> {
        let mut frame = vec![0u8; 14];
        frame[12..14].copy_from_slice(&[0x08, 0x00]);
        let mut ip = vec![0x45, 0, 0, 40, 0, 0, 0x40, 0, 64, 6, 0, 0, 10, 0, 2, 2, 10, 0, 2, 15];
        let mut segment = vec![0u8; 20];
        segment[0..2].copy_from_slice(&from.to_be_bytes());
        segment[2..4].copy_from_slice(&to.to_be_bytes());
        segment[12] = 0x50;
        segment[13] = flags;
        ip.extend(segment);
        frame.extend(ip);
        frame
    }

    fn icmp(kind: u8, code: u8) -> Vec<u8> {
        let mut frame = vec![0u8; 14];
        frame[12..14].copy_from_slice(&[0x08, 0x00]);
        frame.extend([0x45, 0, 0, 56, 0, 0, 0, 0, 64, 1, 0, 0, 10, 0, 2, 15, 10, 0, 2, 2]);
        frame.extend([kind, code, 0, 0, 0, 0, 0, 0]);
        frame
    }

    const SYN: u8 = 0x02;
    const ACK: u8 = 0x10;

    #[test]
    fn connection_requests_are_told_apart() {
        assert_eq!(connection_request(&tcp(40000, 8081, SYN)), Some((8081, "10.0.2.2:40000".parse().unwrap())));
        // The other computer's SYN-ACK (an answer to our connection) and
        // plain segments are not requests.
        assert_eq!(connection_request(&tcp(80, 49152, SYN | ACK)), None);
        assert_eq!(connection_request(&tcp(40000, 8081, ACK)), None);
        // A later fragment, ARP, a cut-off frame: not requests.
        let mut fragment = tcp(40000, 8081, SYN);
        fragment[14 + 6] = 0x00;
        fragment[14 + 7] = 0x10;
        assert_eq!(connection_request(&fragment), None);
        let mut arp = tcp(40000, 8081, SYN);
        arp[12..14].copy_from_slice(&[0x08, 0x06]);
        assert_eq!(connection_request(&arp), None);
        assert_eq!(connection_request(&tcp(40000, 8081, SYN)[..40]), None);
    }

    #[test]
    fn listeners_filters_decide_connection_requests() {
        let mut filter = FrameFilter::new();
        filter.listen(8081);
        filter.listen(8082);
        // Listening, no filter yet: through.
        assert!(filter.admits(&tcp(40000, 8081, SYN)));
        filter.set_filter(8081, Some(Arc::new(|_| true)));
        filter.set_filter(8082, Some(Arc::new(|from: SocketAddr| from.port() == 1)));
        assert!(filter.admits(&tcp(40000, 8081, SYN)));
        assert!(!filter.admits(&tcp(40000, 8082, SYN)), "turned down: dropped, no answer");
        assert!(filter.admits(&tcp(1, 8082, SYN)));
        // What belongs to a connection made goes through whatever the
        // filter says (replies to the program's own connections, too).
        assert!(filter.admits(&tcp(40000, 8082, ACK)));
        assert!(filter.admits(&tcp(443, 49152, SYN | ACK)));
    }

    #[test]
    fn stealth_hides_closed_ports() {
        let mut filter = FrameFilter::new();
        assert!(!filter.admits(&tcp(40000, 8083, SYN)), "no reset from a closed port");
        assert!(!filter.sends(&icmp(3, 3)), "no port unreachable");
        assert!(filter.sends(&icmp(0, 0)), "echo replies go out");
        assert!(filter.sends(&icmp(3, 1)));
        filter.listen(8083);
        assert!(filter.admits(&tcp(40000, 8083, SYN)));
        filter.closed(8083);
        assert!(!filter.admits(&tcp(40000, 8083, SYN)));
        // The firewall off: closed ports answer as TCP/IP says.
        filter.stealth = false;
        assert!(filter.admits(&tcp(40000, 8083, SYN)));
        assert!(filter.sends(&icmp(3, 3)));
    }
}
