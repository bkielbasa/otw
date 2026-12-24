//! WSARecvMsg's `Control.len` (#1786): `bind1246.c rm1786`'s cases that
//! ask for no control messages replayed in a 32-bit and a 64-bit process,
//! line for line against what Windows printed
//! (`testdata/rm1786-x64-windows.txt`, `rm1786-x86-windows.txt`; Server
//! 2025 and 2022 printed the same). The receiving socket is a guest UDP
//! socket on loopback, the sender a host socket; the control buffer is
//! filled with 0xCC before each call; then its cases with IP_PKTINFO and
//! IP_RECVECN set, and `bind1246.c pk1550`'s receives (#1550,
//! `testdata/pk1550-x64-windows.txt`, `pk1550-x86-windows.txt`). What
//! `datagram_tests`' cm1785 cases (#1785) do not: a 32-bit process, the
//! overlapped receive (done in the call, and pending: the WSAMSG left
//! until it ends), nothing there, and a datagram longer than the buffer.
//!
//! Firefox's socket thread (quinn-udp under its HTTP/3) gives WSARecvMsg a
//! zeroed control buffer and walks the messages `Control.len` says are
//! there: left at the buffer's size, the zeroes were a message of length
//! 0 whose next one is itself, and the thread spun for good.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use super::super::tests::{outbound_sockets_permitted, udp, P, BUF, DEAD, FROM, MSG, N, VALUE, WSABUF};
use crate::win32::GuestMemory;

const X64: &str = include_str!("../testdata/rm1786-x64-windows.txt");
const X86: &str = include_str!("../testdata/rm1786-x86-windows.txt");

/// The control buffer (256 bytes).
const CONTROL: u32 = 0x9000;
const FIONBIO: u64 = 0x8004_667E;
const IPPROTO_UDP: u64 = 17;
const UDP_RECV_MAX_COALESCED_SIZE: u64 = 3;
const STATUS_PENDING: u64 = 0x103;

/// The `nth` line Windows printed for `label`.
fn windows(x64: bool, label: &str, nth: usize) -> &'static str {
    let prefix = format!("rm-{label} ");
    (if x64 { X64 } else { X86 }).lines().filter(|line| line.starts_with(&prefix)).nth(nth).unwrap_or_else(|| panic!("{label}"))
}

/// The probe's rm_prep: a WSAMSG at MSG, the name's room 28 at FROM, one
/// WSABUF of `data` bytes at BUF, the control buffer at CONTROL (`None`:
/// no buffer, length 0) of `control` bytes.
fn prep(p: &mut P, data: u32, control: Option<u32>) {
    p.m.write_bytes(CONTROL, &[0xCC; 256]).unwrap();
    p.m.write_bytes(FROM, &[0xCC; 28]).unwrap();
    p.m.write_bytes(BUF, &[0; 64]).unwrap();
    p.m.write_u32(WSABUF, data).unwrap();
    let place = WSABUF + p.ptr();
    p.m.write_ptr(place, u64::from(BUF)).unwrap();
    p.m.write_bytes(MSG, &[0; 56]).unwrap();
    let (length, buffer) = (control.unwrap_or(0), if control.is_some() { CONTROL } else { 0 });
    if p.x64 {
        p.m.write_ptr(MSG, u64::from(FROM)).unwrap();
        p.m.write_u32(MSG + 8, 28).unwrap();
        p.m.write_ptr(MSG + 16, u64::from(WSABUF)).unwrap();
        p.m.write_u32(MSG + 24, 1).unwrap();
        p.m.write_u32(MSG + 32, length).unwrap();
        p.m.write_ptr(MSG + 40, u64::from(buffer)).unwrap();
    } else {
        p.m.write_u32(MSG, FROM).unwrap();
        p.m.write_u32(MSG + 4, 28).unwrap();
        p.m.write_u32(MSG + 8, WSABUF).unwrap();
        p.m.write_u32(MSG + 12, 1).unwrap();
        p.m.write_u32(MSG + 16, length).unwrap();
        p.m.write_u32(MSG + 20, buffer).unwrap();
    }
    p.m.write_u32(N, DEAD).unwrap();
}

/// The probe's rm_show line.
fn show(p: &mut P, label: &str, r: i32, gle: u32) -> String {
    let (namelen, flags, control) = if p.x64 { (MSG + 8, MSG + 48, MSG + 32) } else { (MSG + 4, MSG + 24, MSG + 16) };
    let (namelen, flags, control) = (p.m.read_u32(namelen).unwrap() as i32, p.m.read_u32(flags).unwrap(), p.m.read_u32(control).unwrap());
    let n = p.m.read_u32(N).unwrap();
    let b = p.m.read_bytes(FROM, 2).unwrap();
    let family = u16::from_le_bytes([b[0], b[1]]);
    let data: String = p.m.read_bytes(BUF, 5).unwrap().into_iter().take_while(|&c| c != 0).map(char::from).collect();
    let shown = if control <= 256 { control } else { 24 };
    let bytes = p.m.read_bytes(CONTROL, 257).unwrap();
    let ctl: String = bytes[..shown as usize].iter().map(|b| format!("{b:02x}")).collect();
    let next = if shown < 256 { bytes[shown as usize] } else { 0 };
    format!("rm-{label} ret={r} gle={gle} bytes={n} namelen={namelen} family={family} flags={flags:#x} ctllen={control} data={data} ctl={ctl} next={next:02x}")
}

fn send(v: &UdpSocket, to: SocketAddrV4) {
    v.send_to(b"hello", to).unwrap();
    std::thread::sleep(Duration::from_millis(30));
}

fn receive(p: &mut P, u: u32, overlapped: u32) -> (i32, u32) {
    let r = p.ms("WSARecvMsg", &[u64::from(u), u64::from(MSG), u64::from(N), u64::from(overlapped), 0]) as i32;
    (r, if r != 0 { p.ws2("WSAGetLastError", &[]) } else { 0 })
}

/// The probe's rm_case: a datagram sent first if `sent`.
fn case(p: &mut P, label: &str, (u, v, to): (u32, &UdpSocket, SocketAddrV4), data: u32, control: Option<u32>, sent: bool) {
    prep(p, data, control);
    if sent {
        send(v, to);
    }
    let (r, gle) = receive(p, u, 0);
    assert_eq!(show(p, label, r, gle), windows(p.x64, label, 0), "{label}, {} bits", p.ptr() * 8);
}

/// The probe's rm_overlapped: the call's line, WSAGetOverlappedResult's
/// once it ended, and the call's line again (the WSAMSG as it is then).
fn overlapped(p: &mut P, label: &str, (u, v, to): (u32, &UdpSocket, SocketAddrV4), data: u32, pend: bool) {
    let event = p.ws2("WSACreateEvent", &[]);
    let ov = p.fresh(event);
    prep(p, data, Some(128));
    if !pend {
        send(v, to);
    }
    let (r, gle) = receive(p, u, ov);
    assert_eq!(show(p, label, r, gle), windows(p.x64, label, 0), "{label}, {} bits", p.ptr() * 8);
    if pend {
        send(v, to);
    }
    let started = Instant::now();
    while p.internal(ov) == STATUS_PENDING && started.elapsed() < Duration::from_secs(2) {
        p.run_for(10);
    }
    let flags = VALUE;
    p.m.write_u32(flags, 0).unwrap();
    let n2 = VALUE + 4;
    let ok = p.ws2("WSAGetOverlappedResult", &[u64::from(u), u64::from(ov), u64::from(n2), 0, u64::from(flags)]);
    let line = format!(
        "rm-{label}-result ok={ok} bytes={} flags={:#x} internal={:#x}",
        p.m.read_u32(n2).unwrap(),
        p.m.read_u32(flags).unwrap(),
        p.internal(ov)
    );
    assert_eq!(line, windows(p.x64, &format!("{label}-result"), 0), "{label}, {} bits", p.ptr() * 8);
    assert_eq!(show(p, label, r, gle), windows(p.x64, label, 1), "{label} after, {} bits", p.ptr() * 8);
    p.ws2("WSACloseEvent", &[u64::from(event)]);
}

fn without_control_messages(x64: bool) {
    let mut p = P::new(x64);
    let (v, _) = udp();
    let socket = |p: &mut P| {
        let u = p.socket(2, 0);
        p.bind(u, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
        let to = p.name(u, false).unwrap();
        (u, to)
    };
    let (u, to) = socket(&mut p);
    let pair = (u, &v, to);
    case(&mut p, "plain", pair, 64, Some(128), true);
    case(&mut p, "plain-noctl", pair, 64, None, true);
    case(&mut p, "plain-short", pair, 64, Some(8), true);
    p.m.write_u32(VALUE, 1).unwrap();
    assert_eq!(p.ws2("ioctlsocket", &[u64::from(u), FIONBIO, u64::from(VALUE)]), 0);
    case(&mut p, "plain-empty", pair, 64, Some(128), false);
    p.m.write_u32(VALUE, 0).unwrap();
    assert_eq!(p.ws2("ioctlsocket", &[u64::from(u), FIONBIO, u64::from(VALUE)]), 0);
    // UDP_RECV_MAX_COALESCED_SIZE taken; one datagram comes alone, with
    // no UDP_COALESCED_INFO.
    p.m.write_u32(VALUE, 65527).unwrap();
    assert_eq!(p.ws2("setsockopt", &[u64::from(u), IPPROTO_UDP, UDP_RECV_MAX_COALESCED_SIZE, u64::from(VALUE), 4]), 0);
    case(&mut p, "coalesced", pair, 64, Some(128), true);
    case(&mut p, "trunc", pair, 2, Some(128), true);
    p.ws2("closesocket", &[u64::from(u)]);

    let (u, to) = socket(&mut p);
    let pair = (u, &v, to);
    overlapped(&mut p, "ov-plain", pair, 64, false);
    overlapped(&mut p, "ov-plain-pend", pair, 64, true);
    p.ws2("closesocket", &[u64::from(u)]);
    let (u, to) = socket(&mut p);
    let pair = (u, &v, to);
    overlapped(&mut p, "ov-trunc", pair, 2, false);
    overlapped(&mut p, "ov-trunc-pend", pair, 2, true);
}

const IPPROTO_IP: u64 = 0;
const IP_PKTINFO: u64 = 19;
const IP_RECVTOS: u64 = 40;
const IP_RECVECN: u64 = 50;

/// setsockopt(level, name, value) as the probes' rm_opt prints it.
fn set(p: &mut P, u: u32, level: u64, name: u64, value: u32) -> String {
    p.m.write_u32(VALUE, value).unwrap();
    let r = p.ws2("setsockopt", &[u64::from(u), level, name, u64::from(VALUE), 4]) as i32;
    format!("ret={r} gle={}", if r != 0 { p.ws2("WSAGetLastError", &[]) } else { 0 })
}

/// `rm1786`'s cases with IP_PKTINFO and IP_RECVECN (#1550): the packet
/// information of each datagram (127.0.0.1, interface 1), the ECN bits
/// after it, a control buffer short of room (WSAEMSGSIZE, MSG_CTRUNC,
/// Control.len what was needed, the data taken), a datagram cut with its
/// control messages whole, and overlapped.
fn with_control_messages(x64: bool) {
    let mut p = P::new(x64);
    let (v, _) = udp();
    let socket = |p: &mut P| {
        let u = p.socket(2, 0);
        p.bind(u, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
        let to = p.name(u, false).unwrap();
        (u, to)
    };
    let opt = |p: &mut P, u: u32, label: &str, name: u64, value: u32| {
        let line = format!("rm-opt-{label} {}", set(p, u, IPPROTO_IP, name, value));
        assert_eq!(line, windows(p.x64, &format!("opt-{label}"), 0));
    };
    let (u, to) = socket(&mut p);
    let pair = (u, &v, to);
    opt(&mut p, u, "pktinfo", IP_PKTINFO, 1);
    case(&mut p, "pktinfo", pair, 64, Some(128), true);
    case(&mut p, "pktinfo-noctl", pair, 64, None, true);
    case(&mut p, "pktinfo-short", pair, 64, Some(8), true);
    case(&mut p, "pktinfo-exact", pair, 64, Some(28), true);
    p.m.write_u32(VALUE, 1).unwrap();
    assert_eq!(p.ws2("ioctlsocket", &[u64::from(u), FIONBIO, u64::from(VALUE)]), 0);
    case(&mut p, "pktinfo-empty", pair, 64, Some(128), false);
    p.m.write_u32(VALUE, 0).unwrap();
    assert_eq!(p.ws2("ioctlsocket", &[u64::from(u), FIONBIO, u64::from(VALUE)]), 0);
    opt(&mut p, u, "recvecn", IP_RECVECN, 1);
    case(&mut p, "pktinfo-ecn", pair, 64, Some(128), true);
    p.m.write_u32(VALUE, 65527).unwrap();
    assert_eq!(p.ws2("setsockopt", &[u64::from(u), IPPROTO_UDP, UDP_RECV_MAX_COALESCED_SIZE, u64::from(VALUE), 4]), 0);
    case(&mut p, "pktinfo-ecn-coalesced", pair, 64, Some(128), true);
    opt(&mut p, u, "pktinfo-off", IP_PKTINFO, 0);
    case(&mut p, "ecn-coalesced", pair, 64, Some(128), true);
    opt(&mut p, u, "recvecn-off", IP_RECVECN, 0);
    case(&mut p, "coalesced", pair, 64, Some(128), true);
    opt(&mut p, u, "trunc-pktinfo", IP_PKTINFO, 1);
    case(&mut p, "trunc-pktinfo", pair, 2, Some(128), true);
    p.ws2("closesocket", &[u64::from(u)]);

    let (u, to) = socket(&mut p);
    let pair = (u, &v, to);
    opt(&mut p, u, "ov-pktinfo", IP_PKTINFO, 1);
    overlapped(&mut p, "ov-pktinfo", pair, 64, false);
    overlapped(&mut p, "ov-pktinfo-pend", pair, 64, true);
}

#[test]
fn a_datagram_taken_gives_the_control_messages_asked_for_32() {
    if outbound_sockets_permitted() {
        with_control_messages(false);
    }
}

#[test]
fn a_datagram_taken_gives_the_control_messages_asked_for_64() {
    if outbound_sockets_permitted() {
        with_control_messages(true);
    }
}

const PK_X64: &str = include_str!("../testdata/pk1550-x64-windows.txt");
const PK_X86: &str = include_str!("../testdata/pk1550-x86-windows.txt");

/// Windows' `pk-LABEL` line, without the messages it decoded (the raw
/// bytes say them).
fn pk_windows(x64: bool, label: &str) -> String {
    let prefix = format!("pk-{label} ");
    let line = (if x64 { PK_X64 } else { PK_X86 }).lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"));
    match (line.find(" msgs="), line.find(" raw=")) {
        (Some(from), Some(to)) => format!("{}{}", &line[..from], &line[to..]),
        _ => line.to_owned(),
    }
}

/// The control bytes the probe shows: as many as Control.len says (at
/// most the 128 of the buffer) and 4 more, of `room` + 4 for `room`.
fn shown(p: &mut P, count: u32) -> String {
    p.m.read_bytes(CONTROL, count.min(128) as usize).unwrap().iter().map(|b| format!("{b:02x}")).collect()
}

/// The WSAMSG's flags and Control.len.
fn after(p: &mut P) -> (u32, u32) {
    let (flags, control) = if p.x64 { (MSG + 48, MSG + 32) } else { (MSG + 24, MSG + 16) };
    (p.m.read_u32(flags).unwrap(), p.m.read_u32(control).unwrap())
}

/// The probe's pk_case: a datagram "pk" from the host socket `v` to the
/// guest socket `u`, taken by a blocking WSARecvMsg into a control buffer
/// of `room` bytes.
fn pk_case(p: &mut P, label: &str, u: u32, v: &UdpSocket, to: SocketAddrV4, room: u32) {
    v.send_to(b"pk", to).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    prep(p, 16, Some(room));
    p.m.write_u32(MSG + if p.x64 { 8 } else { 4 }, 16).unwrap();
    let (r, gle) = receive(p, u, 0);
    let (flags, control) = after(p);
    let from = p.m.read_bytes(FROM + 4, 4).unwrap();
    let from = std::net::Ipv4Addr::new(from[0], from[1], from[2], from[3]);
    let raw = shown(p, control.min(128) + 4);
    let line = format!("pk-{label} ret={r} gle={gle} bytes={} flags={flags:#x} ctllen={control} from={from} raw={raw}", p.m.read_u32(N).unwrap());
    assert_eq!(line, pk_windows(p.x64, label), "{label}, {} bits", p.ptr() * 8);
}

/// The probe's pk_ov: overlapped (an event), the datagram there first or
/// sent after the call; the call's line, then the end's.
fn pk_ov(p: &mut P, label: &str, u: u32, v: &UdpSocket, to: SocketAddrV4, room: u32, pend: bool) {
    let send = || {
        v.send_to(b"pk", to).unwrap();
        std::thread::sleep(Duration::from_millis(30));
    };
    if !pend {
        send();
    }
    prep(p, 16, Some(room));
    let event = p.ws2("WSACreateEvent", &[]);
    let ov = p.fresh(event);
    let (r, gle) = receive(p, u, ov);
    let (flags, control) = after(p);
    let line = format!("pk-{label} ret={r} gle={gle} bytes={} flags={flags:#x} ctllen={control}", p.m.read_u32(N).unwrap());
    assert_eq!(line, pk_windows(p.x64, label), "{label}, {} bits", p.ptr() * 8);
    if pend {
        send();
    }
    let started = Instant::now();
    while p.internal(ov) == STATUS_PENDING && started.elapsed() < Duration::from_secs(2) {
        p.run_for(10);
    }
    let wait = p.k32("WaitForSingleObject", &[u64::from(event), 0]);
    let (n2, out_flags) = (VALUE + 4, VALUE);
    p.m.write_u32(n2, DEAD).unwrap();
    p.m.write_u32(out_flags, 0).unwrap();
    let ok = p.ws2("WSAGetOverlappedResult", &[u64::from(u), u64::from(ov), u64::from(n2), 0, u64::from(out_flags)]);
    let gle = if ok == 0 { p.ws2("WSAGetLastError", &[]) } else { 0 };
    let (msg_flags, control) = after(p);
    let raw = shown(p, room + 4);
    let line = format!(
        "pk-{label}-result wait={wait} ok={ok} gle={gle} bytes={} flags={:#x} internal={:#x} high={} ctllen={control} msgflags={msg_flags:#x} raw={raw}",
        p.m.read_u32(n2).unwrap(),
        p.m.read_u32(out_flags).unwrap(),
        p.internal(ov),
        p.high(ov)
    );
    assert_eq!(line, pk_windows(p.x64, &format!("{label}-result")), "{label}, {} bits", p.ptr() * 8);
    p.ws2("WSACloseEvent", &[u64::from(event)]);
}

/// `pk1550`'s receives (#1550) from 127.0.0.1: a socket bound to the
/// wildcard and one bound to 127.0.0.1 (packet information 127.0.0.1 on
/// interface 1), IP_RECVTOS alone and with the others (in their order),
/// control buffers short of room, blocking and overlapped, and IPv6
/// options of an IPv4 socket.
fn pk_receives(x64: bool) {
    let mut p = P::new(x64);
    let (v, _) = udp();
    let opt = |p: &mut P, u: u32, label: &str, name: u64, value: u32| {
        let line = set(p, u, IPPROTO_IP, name, value);
        assert!(pk_windows(p.x64, &format!("opt-{label}")).starts_with(&format!("pk-opt-{label} set={}", &line[4..])), "{label}");
    };
    let socket = |p: &mut P, at: [u8; 4]| {
        let u = p.socket(2, 0);
        p.bind(u, SocketAddrV4::new(at.into(), 0));
        let port = p.name(u, false).unwrap().port();
        (u, SocketAddrV4::new([127, 0, 0, 1].into(), port))
    };
    let (r, to) = socket(&mut p, [0, 0, 0, 0]);
    opt(&mut p, r, "pktinfo", IP_PKTINFO, 1);
    pk_case(&mut p, "any-lo", r, &v, to, 128);
    opt(&mut p, r, "pktinfo-off", IP_PKTINFO, 0);
    pk_case(&mut p, "any-lo-off", r, &v, to, 128);
    p.ws2("closesocket", &[u64::from(r)]);
    let (r, to) = socket(&mut p, [127, 0, 0, 1]);
    opt(&mut p, r, "lo-pktinfo", IP_PKTINFO, 1);
    pk_case(&mut p, "lo-lo", r, &v, to, 128);
    p.ws2("closesocket", &[u64::from(r)]);

    let (r, to) = socket(&mut p, [127, 0, 0, 1]);
    opt(&mut p, r, "recvtos", IP_RECVTOS, 1);
    pk_case(&mut p, "tos", r, &v, to, 128);
    opt(&mut p, r, "tos-pktinfo", IP_PKTINFO, 1);
    opt(&mut p, r, "tos-recvecn", IP_RECVECN, 1);
    pk_case(&mut p, "tos-pktinfo-ecn", r, &v, to, 128);
    let (header, one, two) = if x64 { (16, 24, 48) } else { (12, 20, 36) };
    for (label, room) in [("room-first", one), ("room-two", two), ("room-header", header), ("room-mid", header + 4), ("room-4", 4)] {
        pk_case(&mut p, label, r, &v, to, room);
    }
    pk_ov(&mut p, "ov-room-8", r, &v, to, 8, false);
    pk_ov(&mut p, "ov-room-8-pend", r, &v, to, 8, true);
    pk_ov(&mut p, "ov-room-full", r, &v, to, 128, false);
    opt(&mut p, r, "recvtos-off", IP_RECVTOS, 0);
    opt(&mut p, r, "recvecn-off", IP_RECVECN, 0);
    // IPV6_RECVTCLASS of an IPv4 socket asks for its type of service.
    let line = set(&mut p, r, 41, IP_RECVTOS, 1);
    assert!(pk_windows(x64, "opt-v6-recvtclass-on-v4").starts_with(&format!("pk-opt-v6-recvtclass-on-v4 set={}", &line[4..])));
    pk_case(&mut p, "after-opts", r, &v, to, 128);
}

#[test]
fn packet_information_and_its_siblings_as_on_windows_32() {
    if outbound_sockets_permitted() {
        pk_receives(false);
    }
}

#[test]
fn packet_information_and_its_siblings_as_on_windows_64() {
    if outbound_sockets_permitted() {
        pk_receives(true);
    }
}

#[test]
fn a_datagram_taken_says_it_came_with_no_control_messages_32() {
    if outbound_sockets_permitted() {
        without_control_messages(false);
    }
}

#[test]
fn a_datagram_taken_says_it_came_with_no_control_messages_64() {
    if outbound_sockets_permitted() {
        without_control_messages(true);
    }
}
