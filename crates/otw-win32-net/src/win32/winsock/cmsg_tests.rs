//! The control messages' layout, their cut when short of room, the
//! destination and interface and the options, against `bind1246.c pk1550`
//! (`testdata/pk1550-x64-windows.txt`, `pk1550-x86-windows.txt`; Server
//! 2025 and 2022 printed the same). `ex::control_tests` replays the
//! receives themselves in a 32-bit and a 64-bit process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, SocketAddrV4};

use super::*;

const X64: &str = include_str!("testdata/pk1550-x64-windows.txt");
const X86: &str = include_str!("testdata/pk1550-x86-windows.txt");

/// The `raw=` bytes of Windows' line `label`, without the four 0xCC bytes
/// after them.
fn raw(wide: bool, label: &str) -> Vec<u8> {
    let prefix = format!("pk-{label} ");
    let line = (if wide { X64 } else { X86 }).lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"));
    let hex = line.split(" raw=").nth(1).unwrap().split(' ').next().unwrap();
    let bytes: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    let end = bytes.iter().rposition(|&b| b != 0xCC).map_or(0, |i| i + 1);
    bytes[..end].to_vec()
}

fn asked(pktinfo: bool, ecn: bool, tos: bool) -> Asked {
    let mut asked = Asked::default();
    for (on, name) in [(pktinfo, IP_PKTINFO), (ecn, IP_RECVECN), (tos, IP_RECVTOS)] {
        assert_eq!(set_option(&mut asked, true, IPPROTO_IP, name, &u32::from(on).to_le_bytes()), Some(Ok(())));
    }
    asked
}

#[test]
fn each_message_is_a_header_and_its_data_padded_to_the_pointer_size() {
    let lo = Ipv4Addr::LOCALHOST;
    for wide in [false, true] {
        assert_eq!(messages(&asked(true, false, false), wide, lo, 1), raw(wide, "any-lo"), "{wide}");
        assert_eq!(messages(&asked(true, false, false), wide, [127, 0, 0, 2].into(), 1), raw(wide, "any-lo2"), "{wide}");
        assert_eq!(messages(&asked(false, false, true), wide, lo, 1), raw(wide, "tos"), "{wide}");
        // Packet information, ECN, the type of service: in that order.
        assert_eq!(messages(&asked(true, true, true), wide, lo, 1), raw(wide, "tos-pktinfo-ecn"), "{wide}");
        assert_eq!(messages(&asked(true, false, true), wide, lo, 1), raw(wide, "after-opts"), "{wide}");
        assert!(messages(&asked(false, false, false), wide, lo, 1).is_empty());
    }
}

#[test]
fn short_of_room_a_64_bit_process_gets_the_bytes_there_is_room_for_a_32_bit_one_whole_headers() {
    for wide in [false, true] {
        let all = messages(&asked(true, true, true), wide, Ipv4Addr::LOCALHOST, 1);
        let (header, one, two) = if wide { (16, 24, 48) } else { (12, 20, 36) };
        for (label, room) in [("room-first", one), ("room-two", two), ("room-header", header), ("room-mid", header + 4), ("room-4", 4)] {
            let (written, fits) = fitted(&all, room, wide);
            assert!(!fits, "{label}");
            assert_eq!(written, raw(wide, label), "{label}, {wide}");
        }
        assert_eq!(fitted(&all, 128, wide), (&all[..], true));
        assert_eq!(fitted(&all, all.len() as u32, wide), (&all[..], true));
        assert_eq!(fitted(&[], 0, wide), (&[][..], true));
    }
    // (`rm1786 pktinfo-short`, `cm1785 v4-pktinfo-short`: 8 bytes.)
    let one = messages(&asked(true, false, false), false, Ipv4Addr::LOCALHOST, 1);
    assert!(fitted(&one, 8, false).0.is_empty());
    let one = messages(&asked(true, false, false), true, Ipv4Addr::LOCALHOST, 1);
    assert_eq!(fitted(&one, 8, true).0, &[0x18, 0, 0, 0, 0, 0, 0, 0]);
}

fn machine() -> Vec<Adapter> {
    let mut cards = crate::win32::nt6::net::adapters_of(&[], &|_| String::new());
    let mut card = cards[0].clone();
    card.index = 2;
    card.kind = 6;
    card.address = Some(([10, 1, 0, 4].into(), 16));
    cards.insert(0, card);
    cards
}

#[test]
fn the_destination_is_the_sockets_address_or_for_the_wildcard_the_one_the_datagram_came_from() {
    let adapters = machine();
    let own: Ipv4Addr = [10, 1, 0, 4].into();
    let at = |ip: Ipv4Addr, port| SocketAddrV4::new(ip, port);
    let lo = Ipv4Addr::LOCALHOST;
    // `pk-lo-lo`, `pk-own-own`: bound to an address, that one; loopback's
    // interface 1, the own address's its adapter's ("ownif", not "lo").
    assert_eq!(destination(&adapters, Some(at(lo, 5000)), at(lo, 6000)), (lo, 1));
    assert_eq!(destination(&adapters, Some(at(own, 5000)), at(own, 6000)), (own, 2));
    // `pk-any-lo`, `pk-any-own-from-own`: the wildcard, from the machine.
    let any = Some(at(Ipv4Addr::UNSPECIFIED, 5000));
    assert_eq!(destination(&adapters, any, at(lo, 6000)), (lo, 1));
    assert_eq!(destination(&adapters, any, at(own, 6000)), (own, 2));
    // From another machine: the adapter on its network, else the first.
    assert_eq!(destination(&adapters, any, at([10, 1, 7, 9].into(), 53)), (own, 2));
    assert_eq!(destination(&adapters, any, at([8, 8, 8, 8].into(), 53)), (own, 2));
    // No adapter with an address but loopback: nothing better known.
    let alone = crate::win32::nt6::net::adapters_of(&[], &|_| String::new());
    assert_eq!(destination(&alone, any, at([8, 8, 8, 8].into(), 53)), (Ipv4Addr::UNSPECIFIED, 0));
}

/// Windows' `pk-opt-LABEL` line.
fn opt_line(wide: bool, label: &str) -> &'static str {
    let prefix = format!("pk-opt-{label} ");
    (if wide { X64 } else { X86 }).lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"))
}

/// The probe's pk_opt: setsockopt then getsockopt (the value 0xdeadbeef
/// and the length 4 before), as the line it prints.
fn opt(asked: &mut Asked, udp: bool, label: &str, level: u32, name: u32, value: u32) -> String {
    let set = set_option(asked, udp, level, name, &value.to_le_bytes()).expect(label);
    let (set, gle) = match set {
        Ok(()) => (0, 0),
        Err(code) => (-1, code),
    };
    let (get, gle2, got, len) = match get_option(asked, udp, level, name).expect(label) {
        Ok(got) => (0, 0, got, 4),
        Err(code) => (-1, code, 0xdead_beef, 0),
    };
    format!("pk-opt-{label} set={set} gle={gle} get={get} gle={gle2} value={got:#x} len={len}")
}

#[test]
fn the_options_are_read_back_as_windows_reads_them() {
    for wide in [false, true] {
        let mut a = Asked::default();
        for (label, name, value) in [("pktinfo", IP_PKTINFO, 1), ("pktinfo-2", IP_PKTINFO, 2), ("pktinfo-off", IP_PKTINFO, 0), ("pktinfo-on", IP_PKTINFO, 1)] {
            assert_eq!(opt(&mut a, true, label, IPPROTO_IP, name, value), opt_line(wide, label));
        }
        let mut a = Asked::default();
        for (label, level, name, value) in [
            ("recvtos", IPPROTO_IP, IP_RECVTOS, 1),
            ("tos-pktinfo", IPPROTO_IP, IP_PKTINFO, 1),
            ("tos-recvecn", IPPROTO_IP, IP_RECVECN, 1),
            ("recvtos-off", IPPROTO_IP, IP_RECVTOS, 0),
            ("recvecn-off", IPPROTO_IP, IP_RECVECN, 0),
            ("dontfragment", IPPROTO_IP, IP_DONTFRAGMENT, 1),
            ("dontfragment-off", IPPROTO_IP, IP_DONTFRAGMENT, 0),
            ("mtu-discover", IPPROTO_IP, IP_MTU_DISCOVER, 1),
            ("v6-pktinfo-on-v4", IPPROTO_IPV6, IP_PKTINFO, 1),
            ("v6-recvtclass-on-v4", IPPROTO_IPV6, IP_RECVTOS, 1),
        ] {
            assert_eq!(opt(&mut a, true, label, level, name, value), opt_line(wide, label), "{wide}");
        }
        // IPV6_RECVTCLASS of an IPv4 socket is its IP_RECVTOS: the type
        // of service comes again (`pk-after-opts`).
        assert_eq!(a, Asked { pktinfo: true, tos: true, ..Asked::default() });
        let mut sender = Asked::default();
        assert_eq!(opt(&mut sender, true, "sender-tos", IPPROTO_IP, IP_TOS, 0x28), opt_line(wide, "sender-tos"));
        let mut tcp = Asked::default();
        assert_eq!(opt(&mut tcp, false, "tcp-pktinfo", IPPROTO_IP, IP_PKTINFO, 1), opt_line(wide, "tcp-pktinfo"));
    }
    // Options that are not these: someone else's.
    assert_eq!(set_option(&mut Asked::default(), true, 0xFFFF, 4, &[1, 0, 0, 0]), None);
    assert_eq!(get_option(&Asked::default(), true, IPPROTO_IP, 2), None);
}
