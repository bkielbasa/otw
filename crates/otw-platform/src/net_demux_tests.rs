#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

use super::*;

/// `bind1246.c ra1575` on Windows (run 51343447978): its `ra-bind` lines
/// say which of two sockets of a port gets a datagram to 127.0.0.1
/// (`gets=`) or a connection (`accepts=`).
const WINDOWS: &str = include_str!("../../otw-win32-net/src/win32/winsock/testdata/ra1575-windows.txt");

fn address(name: &str, port: u16) -> SocketAddrV4 {
    let ip = match name {
        "any" => Ipv4Addr::UNSPECIFIED,
        "lo" => Ipv4Addr::LOCALHOST,
        "lo2" => Ipv4Addr::new(127, 0, 0, 2),
        other => panic!("{other}"),
    };
    SocketAddrV4::new(ip, port)
}

/// Every pair of binds Windows let through and sent to: the socket it
/// chose is the one `receiver` chooses, the second bound after the first.
#[test]
fn the_socket_a_shared_ports_datagram_or_connection_goes_to_is_windows_choice() {
    let mut replayed = 0;
    for line in WINDOWS.lines().filter(|line| line.starts_with("ra-bind ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let Some(chosen) = words.iter().find_map(|w| w.strip_prefix("gets=").or_else(|| w.strip_prefix("accepts="))) else {
            continue;
        };
        let (first, second) = (words[2].split('/').nth(1).unwrap(), words[3].split('/').nth(1).unwrap());
        let sockets = [("first", address(first, 5000)), ("second", address(second, 5000))];
        let to = address("lo", 5000);
        assert_eq!(receiver(sockets, to), Some(chosen), "{line}");
        replayed += 1;
    }
    assert!(replayed >= 40, "{replayed}");
}

#[test]
fn no_socket_has_a_port_at_an_address_it_is_not_bound_to() {
    let lo2 = address("lo2", 5000);
    assert_eq!(receiver([(1, address("lo", 5000))], lo2), None);
    assert_eq!(receiver([(1, address("lo", 5000))], address("lo", 5001)), None);
    assert_eq!(receiver([(1, address("lo", 5000)), (2, address("any", 5000))], lo2), Some(2));
    // Another computer's datagram to this one's address.
    let own = SocketAddrV4::new(Ipv4Addr::new(10, 0, 2, 15), 5000);
    assert_eq!(receiver([(1, address("any", 5000)), (2, own), (3, own)], own), Some(2));
    assert_eq!(receiver([(1, address("lo", 5000)), (2, address("any", 5000))], own), Some(2));
}

#[test]
fn binds_overlap_at_one_address_or_beside_the_wildcard() {
    assert!(overlap(address("any", 1), address("lo", 1)));
    assert!(overlap(address("lo", 1), address("lo", 1)));
    assert!(!overlap(address("lo", 1), address("lo2", 1)));
    assert!(!overlap(address("any", 1), address("any", 2)));
}

/// `bind1246.c sp1699` (run 51389575045, Server 2025 and 2022, x64 and
/// x86 alike): two SO_REUSEADDR UDP sockets of a port, one of them (or
/// both) sending to a loopback port no one has; the report goes to the
/// socket a datagram to the sender's address (127.0.0.1 and the port)
/// would go to, whichever sent: `receiver` of that address.
#[test]
fn a_shared_ports_report_goes_where_a_datagram_to_its_sender_would() {
    const SP1699: &str = include_str!("testdata/sp1699-windows.txt");
    let mut replayed = 0;
    for line in SP1699.lines().filter(|line| line.starts_with("sp-report ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let addresses: Vec<&str> = words[1].split('-').collect();
        let sockets = [("first", address(addresses[0], 5000)), ("second", address(addresses[1], 5000))];
        let count = |name: &str| words.iter().find_map(|w| w.strip_prefix(&format!("{name}="))).unwrap();
        let chosen = receiver(sockets, address("lo", 5000)).unwrap();
        let other = if chosen == "first" { "second" } else { "first" };
        let sent = if words[1].ends_with("both") || words[1].ends_with("rev") { "2" } else { "1" };
        assert_eq!((count(chosen), count(other)), (sent, "0"), "{line}");
        replayed += 1;
    }
    assert_eq!(replayed, 10);
}

/// An Ethernet frame from 10.0.2.2 to 10.0.2.15 with an ICMP message of
/// `kind` and `code` about a datagram of `protocol` from 10.0.2.15:`from`
/// to 192.0.2.7:`to`.
fn icmp(kind: u8, code: u8, protocol: u8, from: u16, to: u16) -> Vec<u8> {
    let mut frame = vec![0u8; 12];
    frame.extend([0x08, 0x00]);
    frame.extend([0x45, 0, 0, 56, 0, 0, 0, 0, 64, 1, 0, 0, 10, 0, 2, 2, 10, 0, 2, 15]);
    frame.extend([kind, code, 0, 0, 0, 0, 0, 0]);
    frame.extend([0x45, 0, 0, 29, 0, 0, 0x40, 0, 64, protocol, 0, 0, 10, 0, 2, 15, 192, 0, 2, 7]);
    frame.extend(from.to_be_bytes());
    frame.extend(to.to_be_bytes());
    frame.extend([0, 9, 0, 0]);
    frame
}

#[test]
fn a_port_unreachable_of_a_datagram_names_where_it_went_from_and_to() {
    let from = SocketAddrV4::new(Ipv4Addr::new(10, 0, 2, 15), 49200);
    let to = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 53);
    assert_eq!(port_unreachable(&icmp(3, 3, 17, 49200, 53)), Some((from, to)));
    // Another code, another message, a TCP segment's: none.
    assert_eq!(port_unreachable(&icmp(3, 1, 17, 49200, 53)), None);
    assert_eq!(port_unreachable(&icmp(11, 0, 17, 49200, 53)), None);
    assert_eq!(port_unreachable(&icmp(3, 3, 6, 49200, 53)), None);
    // Cut short before the ports, an ARP frame, a later fragment: none.
    let frame = icmp(3, 3, 17, 49200, 53);
    assert_eq!(port_unreachable(&frame[..frame.len() - 6]), None);
    let mut arp = frame.clone();
    arp[13] = 0x06;
    assert_eq!(port_unreachable(&arp), None);
    let mut fragment = frame.clone();
    fragment[14 + 7] = 0x08;
    assert_eq!(port_unreachable(&fragment), None);
    assert_eq!(port_unreachable(&[]), None);
}

fn v4(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// Datagrams and reports come out in the order they came; a report fails
/// one receive, peek or not, and is handed over once.
#[test]
fn an_inboxs_datagrams_and_reports_keep_their_order() {
    let mut inbox = Inbox::default();
    let (peer, nobody) = (v4("127.0.0.1:4000"), v4("127.0.0.1:1"));
    assert!(inbox.datagram(b"one", peer));
    inbox.unreachable(nobody);
    assert!(inbox.datagram(b"three", peer));
    let mut buffer = [0u8; 2];
    assert_eq!(inbox.receive(&mut buffer, true), Received::Datagram { copied: 2, from: peer });
    assert_eq!(&buffer, b"on");
    assert_eq!(inbox.receive(&mut buffer, false), Received::Datagram { copied: 2, from: peer });
    assert_eq!(inbox.receive(&mut buffer, true), Received::Unreachable);
    assert_eq!(inbox.reports(), [nobody]);
    assert_eq!(inbox.reports(), Vec::<SocketAddr>::new());
    let mut buffer = [0u8; 8];
    assert_eq!(inbox.receive(&mut buffer, false), Received::Datagram { copied: 5, from: peer });
    assert_eq!(inbox.receive(&mut buffer, false), Received::Empty);
}

#[test]
fn an_inbox_drops_datagrams_beyond_its_room() {
    let mut inbox = Inbox::default();
    let big = vec![0u8; Inbox::BYTES / 2];
    let peer = v4("127.0.0.1:4000");
    assert!(inbox.datagram(&big, peer));
    assert!(inbox.datagram(&big, peer));
    assert!(!inbox.datagram(b"x", peer));
    let mut buffer = [0u8; 1];
    assert!(matches!(inbox.receive(&mut buffer, false), Received::Datagram { .. }));
    assert!(inbox.datagram(b"x", peer), "room again");
}
