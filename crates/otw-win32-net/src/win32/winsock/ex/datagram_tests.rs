//! Overlapped WSARecvFrom, WSASendTo, WSARecvMsg and WSASendMsg (#1531):
//! `bind1246.c ex1531`'s UDP cases replayed in a 32-bit and a 64-bit
//! process, the peer a host socket on loopback. (Not its `udp-reset-`
//! cases: the host does not tell an unconnected socket of an ICMP port
//! unreachable.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::time::Duration;

use super::tests::{outbound_sockets_permitted, udp, windows_nth, P, BUF, DEAD, FLAGS, FROM, LEN, MSG, N, TEXT, WSABUF};
use crate::win32::GuestMemory;

const TO: u32 = 0x6680;

/// One WSABUF of `length` at `at`.
fn wsabuf(p: &mut P, length: u32, at: u32) {
    p.m.write_u32(WSABUF, length).unwrap();
    let place = WSABUF + p.ptr();
    p.m.write_ptr(place, u64::from(at)).unwrap();
}

/// The probe's RECVFROM: WSARecvFrom into BUF (`size` bytes), the sender
/// into FROM (room 32).
fn recv_from(p: &mut P, u: u32, label: &str, size: u32, from: bool) -> u32 {
    wsabuf(p, size, BUF);
    p.m.write_bytes(BUF, &[0; 256]).unwrap();
    p.m.write_bytes(FROM, &[0xcc; 16]).unwrap();
    p.m.write_u32(LEN, 32).unwrap();
    p.m.write_u32(FLAGS, 0).unwrap();
    let ov = p.fresh(0);
    p.m.write_u32(N, DEAD).unwrap();
    let (from, length) = if from { (u64::from(FROM), u64::from(LEN)) } else { (0, 0) };
    let ret = p.ws2("WSARecvFrom", &[u64::from(u), u64::from(WSABUF), 1, u64::from(N), u64::from(FLAGS), from, length, u64::from(ov), 0]);
    p.x_int(ret);
    p.x_line(label, ov);
    ov
}

fn flags_and_length(p: &mut P) {
    let (flags, length) = (p.m.read_u32(FLAGS).unwrap(), p.m.read_u32(LEN).unwrap());
    p.say(&format!("flags={flags:#x} fromlen={length} "));
}

/// The probe's FROM line.
fn from_line(p: &mut P, vport: u16, nth: usize) {
    let length = p.m.read_u32(LEN).unwrap();
    let b = p.m.read_bytes(FROM, 4).unwrap();
    let data: Vec<u8> = p.m.read_bytes(BUF, 64).unwrap().into_iter().take_while(|&b| b != 0).collect();
    let line = format!(
        "ex-udp-from fromlen={length} port={} family={} data={}",
        u8::from(u16::from_be_bytes([b[2], b[3]]) == vport),
        u16::from_le_bytes([b[0], b[1]]),
        String::from_utf8(data).unwrap()
    );
    assert_eq!(line, windows_nth("udp-from", p.x64, nth));
}

fn send(v: &UdpSocket, text: &str, to: SocketAddrV4) {
    v.send_to(text.as_bytes(), to).unwrap();
    std::thread::sleep(Duration::from_millis(20));
}

/// A WSAMSG at MSG: the name and its room, one WSABUF at WSABUF.
fn message(p: &mut P, name: u32, length: u32) {
    p.m.write_bytes(MSG, &[0; 56]).unwrap();
    if p.x64 {
        p.m.write_ptr(MSG, u64::from(name)).unwrap();
        p.m.write_u32(MSG + 8, length).unwrap();
        p.m.write_ptr(MSG + 16, u64::from(WSABUF)).unwrap();
        p.m.write_u32(MSG + 24, 1).unwrap();
    } else {
        p.m.write_u32(MSG, name).unwrap();
        p.m.write_u32(MSG + 4, length).unwrap();
        p.m.write_u32(MSG + 8, WSABUF).unwrap();
        p.m.write_u32(MSG + 12, 1).unwrap();
    }
}

/// The WSAMSG's name length, flags and Control.len.
fn message_fields(p: &mut P) -> (u32, u32, u32) {
    let (length, flags, control) = if p.x64 { (MSG + 8, MSG + 48, MSG + 32) } else { (MSG + 4, MSG + 24, MSG + 16) };
    (p.m.read_u32(length).unwrap(), p.m.read_u32(flags).unwrap(), p.m.read_u32(control).unwrap())
}

fn recv_msg(p: &mut P, s: u32, label: &str) -> u32 {
    let ov = p.fresh(0);
    p.m.write_u32(N, DEAD).unwrap();
    let ret = p.ms("WSARecvMsg", &[u64::from(s), u64::from(MSG), u64::from(N), u64::from(ov), 0]);
    p.x_int(ret);
    p.x_line(label, ov);
    ov
}

fn peer_got(v: &UdpSocket) -> (String, SocketAddr) {
    v.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut buffer = [0; 64];
    let (n, from) = v.recv_from(&mut buffer).unwrap();
    (String::from_utf8_lossy(&buffer[..n]).into_owned(), from)
}

fn datagrams(x64: bool) {
    let mut p = P::new(x64);
    let (v, vsa) = udp();
    let u = p.socket(2, 0x61);
    p.bind(u, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    let usa = p.name(u, false).unwrap();
    let vport = vsa.port();

    let ov = recv_from(&mut p, u, "udp-recv-pending", 64, true);
    flags_and_length(&mut p);
    send(&v, "dgram", usa);
    p.pkt(ov, 1000, true);
    p.check("udp-recv-pending");
    from_line(&mut p, vport, 0);

    send(&v, "ready", usa);
    let ov = recv_from(&mut p, u, "udp-recv-ready", 64, true);
    flags_and_length(&mut p);
    p.pkt(ov, 1000, true);
    p.check("udp-recv-ready");
    from_line(&mut p, vport, 1);

    send(&v, "0123456789", usa);
    let ov = recv_from(&mut p, u, "udp-big-ready", 4, true);
    flags_and_length(&mut p);
    p.pkt(ov, 1000, true);
    p.check("udp-big-ready");
    from_line(&mut p, vport, 2);

    let ov = recv_from(&mut p, u, "udp-big-pending", 4, true);
    flags_and_length(&mut p);
    send(&v, "abcdefghij", usa);
    p.pkt(ov, 1000, true);
    p.check("udp-big-pending");
    p.m.write_u32(N, DEAD).unwrap();
    p.m.write_u32(FLAGS, DEAD).unwrap();
    let ret = p.ws2("WSAGetOverlappedResult", &[u64::from(u), u64::from(ov), u64::from(N), 0, u64::from(FLAGS)]);
    let error = if ret != 0 { 0 } else { p.ws2("WSAGetLastError", &[]) };
    let (n, flags) = (p.m.read_u32(N).unwrap(), p.m.read_u32(FLAGS).unwrap());
    p.line = format!("ex-udp-big-result ret={ret} gle={error} n={n} flags={flags:#x}");
    p.check("udp-big-result");

    // No address asked for.
    let ov = recv_from(&mut p, u, "udp-recv-no-from", 64, false);
    send(&v, "nf", usa);
    p.pkt(ov, 1000, true);
    p.check("udp-recv-no-from");

    // An address too short.
    p.m.write_u32(LEN, 8).unwrap();
    p.m.write_u32(FLAGS, 0).unwrap();
    let ov = p.fresh(0);
    p.m.write_u32(N, DEAD).unwrap();
    let ret = p.ws2("WSARecvFrom", &[u64::from(u), u64::from(WSABUF), 1, u64::from(N), u64::from(FLAGS), u64::from(FROM), u64::from(LEN), u64::from(ov), 0]);
    p.x_int(ret);
    p.x_line("udp-recv-short-from", ov);
    let length = p.m.read_u32(LEN).unwrap();
    p.say(&format!("fromlen={length}"));
    p.check("udp-recv-short-from");

    // The send.
    p.m.write_bytes(TEXT, b"dg").unwrap();
    wsabuf(&mut p, 2, TEXT);
    p.put_address(TO, vsa);
    for (label, length) in [("udp-send", 16), ("udp-send-short-to", 8)] {
        let ov = p.fresh(0);
        p.m.write_u32(N, DEAD).unwrap();
        let ret = p.ws2("WSASendTo", &[u64::from(u), u64::from(WSABUF), 1, u64::from(N), 0, u64::from(TO), length, u64::from(ov), 0]);
        p.x_int(ret);
        p.x_line(label, ov);
        if label == "udp-send" {
            p.pkt(ov, 1000, true);
            p.check(label);
            let (got, from) = peer_got(&v);
            p.line = format!("ex-udp-send-peer got={got} port={}", u8::from(from.port() == usa.port()));
            p.check("udp-send-peer");
        } else {
            p.check(label);
        }
    }

    // Cancelled.
    let ov = recv_from(&mut p, u, "udp-cancel", 64, true);
    flags_and_length(&mut p);
    let cancel = p.k32("CancelIoEx", &[u64::from(u), u64::from(ov)]);
    p.say(&format!("cancel={cancel} "));
    p.pkt(ov, 1000, true);
    p.check("udp-cancel");

    // WSARecvMsg and WSASendMsg.
    send(&v, "msg", usa);
    std::thread::sleep(Duration::from_millis(80));
    wsabuf(&mut p, 64, BUF);
    p.m.write_bytes(FROM, &[0xcc; 16]).unwrap();
    message(&mut p, FROM, 32);
    let ov = recv_msg(&mut p, u, "recvmsg-ready");
    let (length, flags, control) = message_fields(&mut p);
    let port = p.m.read_bytes(FROM + 2, 2).map(|b| u16::from_be_bytes([b[0], b[1]])).unwrap();
    p.say(&format!("namelen={length} flags={flags:#x} control={control} port={} ", u8::from(port == vport)));
    p.pkt(ov, 1000, true);
    p.check("recvmsg-ready");
    message(&mut p, FROM, 32);
    let ov = recv_msg(&mut p, u, "recvmsg-pending");
    send(&v, "msg2", usa);
    p.pkt(ov, 1000, true);
    p.check("recvmsg-pending");
    let (length, flags, _) = message_fields(&mut p);
    let data = String::from_utf8(p.m.read_bytes(BUF, 4).unwrap()).unwrap();
    p.line = format!("ex-recvmsg-pending-after namelen={length} flags={flags:#x} data={data}");
    p.check("recvmsg-pending-after");
    let tcp = p.socket(1, 0);
    recv_msg(&mut p, tcp, "recvmsg-tcp");
    p.check("recvmsg-tcp");
    p.ws2("closesocket", &[u64::from(tcp)]);
    p.m.write_bytes(TEXT, b"smg").unwrap();
    wsabuf(&mut p, 3, TEXT);
    message(&mut p, TO, 16);
    let ov = p.fresh(0);
    p.m.write_u32(N, DEAD).unwrap();
    let ret = p.ws2("WSASendMsg", &[u64::from(u), u64::from(MSG), 0, u64::from(N), u64::from(ov), 0]);
    p.x_int(ret);
    p.x_line("sendmsg", ov);
    p.pkt(ov, 1000, true);
    p.check("sendmsg");
    let (got, _) = peer_got(&v);
    p.line = format!("ex-sendmsg-peer got={got}");
    p.check("sendmsg-peer");

    // The socket closed under a receive.
    let ov = recv_from(&mut p, u, "udp-closed", 64, true);
    flags_and_length(&mut p);
    p.ws2("closesocket", &[u64::from(u)]);
    p.pkt(ov, 1000, true);
    p.check("udp-closed");
}

/// Without an OVERLAPPED they are sendto and recvfrom: the bytes written,
/// the sender and its length, the flags 0.
fn without_overlapped(x64: bool) {
    let mut p = P::new(x64);
    let (v, vsa) = udp();
    let u = p.socket(2, 0);
    p.bind(u, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    let usa = p.name(u, false).unwrap();
    p.m.write_bytes(TEXT, b"plain").unwrap();
    wsabuf(&mut p, 5, TEXT);
    p.put_address(TO, vsa);
    p.m.write_u32(N, DEAD).unwrap();
    assert_eq!(p.ws2("WSASendTo", &[u64::from(u), u64::from(WSABUF), 1, u64::from(N), 0, u64::from(TO), 16, 0, 0]), 0);
    assert_eq!(p.m.read_u32(N).unwrap(), 5);
    assert_eq!(peer_got(&v).0, "plain");
    send(&v, "back", usa);
    p.m.write_u32(N, DEAD).unwrap();
    wsabuf(&mut p, 64, BUF);
    p.m.write_u32(LEN, 16).unwrap();
    p.m.write_u32(FLAGS, 0).unwrap();
    assert_eq!(p.ws2("WSARecvFrom", &[u64::from(u), u64::from(WSABUF), 1, u64::from(N), u64::from(FLAGS), u64::from(FROM), u64::from(LEN), 0, 0]), 0);
    assert_eq!((p.m.read_u32(N).unwrap(), p.m.read_u32(LEN).unwrap(), p.m.read_u32(FLAGS).unwrap()), (4, 16, 0));
    assert_eq!(p.m.read_bytes(BUF, 4).unwrap(), b"back");
    assert_eq!(p.m.read_bytes(FROM + 2, 2).unwrap(), vsa.port().to_be_bytes());
}

/// `bind1246.c cm1785` (#1785): what WSARecvMsg leaves in WSAMSG.Control.
const CM1785: &str = include_str!("../testdata/cm1785-windows.txt");
/// The probe's 64-byte control buffer.
const CONTROL: u32 = 0x7200;

/// The probe's `cm_case` without an option: a blocking WSARecvMsg (no
/// OVERLAPPED) of a loopback datagram "cm", the control buffer filled with
/// 0xcc, Control.len `room`, its buffer NULL if `null`. Its line.
fn control_case(p: &mut P, u: u32, usa: SocketAddrV4, v: &UdpSocket, label: &str, room: u32, null: bool) -> String {
    send(v, "cm", usa);
    wsabuf(p, 16, BUF);
    p.m.write_bytes(CONTROL, &[0xcc; 64]).unwrap();
    message(p, FROM, 128);
    let (length_at, buffer_at) = if p.x64 { (MSG + 32, MSG + 40) } else { (MSG + 16, MSG + 20) };
    p.m.write_u32(length_at, room).unwrap();
    if !null {
        p.m.write_ptr(buffer_at, u64::from(CONTROL)).unwrap();
    }
    p.m.write_u32(N, DEAD).unwrap();
    let ret = p.ms("WSARecvMsg", &[u64::from(u), u64::from(MSG), u64::from(N), 0, 0]);
    p.x_int(ret);
    let (namelen, flags, control) = message_fields(p);
    let bytes: String = p.m.read_bytes(CONTROL, room.min(64) as usize).unwrap().iter().map(|b| format!("{b:02x}")).collect();
    format!("cm-{label} opts=0,0,0 ret={} gle={} n={} namelen={namelen} control={control} flags={flags:#x} bytes={bytes}", p.ret, p.gle, p.m.read_u32(N).unwrap())
}

fn control_data(x64: bool) {
    let mut p = P::new(x64);
    let (v, _) = udp();
    let u = p.socket(2, 0);
    p.bind(u, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    let usa = p.name(u, false).unwrap();
    let windows = |label: &str| CM1785.lines().find(|l| l.starts_with(&format!("cm-{label} "))).unwrap_or_else(|| panic!("{label}"));
    // No option: Control.len 0, the buffer as it was (Firefox's QUIC code
    // walked a length left at 64 over bytes never written for good).
    assert_eq!(control_case(&mut p, u, usa, &v, "v4-none", 64, false), windows("v4-none"), "{} bits", p.ptr() * 8);
    // A NULL buffer with a length, or a buffer of length 0: WSAEFAULT,
    // nothing written; the datagram stays for the next receive.
    assert_eq!(control_case(&mut p, u, usa, &v, "v4-none-null", 64, true), windows("v4-none-null"));
    assert_eq!(control_case(&mut p, u, usa, &v, "v4-none-zero", 0, false), windows("v4-none-zero"));
}

#[test]
fn wsarecvmsg_says_it_got_no_control_data_as_on_windows() {
    if outbound_sockets_permitted() {
        control_data(false);
        control_data(true);
    }
}

#[test]
fn a_control_buffer_without_a_length_or_a_length_without_a_buffer_is_refused() {
    assert!(super::datagrams::control_refused(64, 0));
    assert!(super::datagrams::control_refused(0, 0x7200));
    assert!(!super::datagrams::control_refused(0, 0));
    assert!(!super::datagrams::control_refused(64, 0x7200));
}

/// No WSAMSG is WSAEFAULT, a datagram there or not (#2265).
#[test]
fn a_message_call_without_a_message_is_refused() {
    super::super::ws2265_tests::both(|x64| {
        let mut p = super::super::ws2265_tests::Probe::listening(x64);
        let s = p.udp();
        p.bind(s);
        p.m.write_u32(super::super::ws2265_tests::BUF, 1);
        // (FIONBIO: a receive that waited would be WSAEWOULDBLOCK.)
        assert_eq!(p.ws2("ioctlsocket", &[s, 0x8004_667E, super::super::ws2265_tests::BUF]), 0);
        assert_eq!(p.call("mswsock.dll", "WSARecvMsg", &[s, 0, 0, 0, 0]), u32::MAX);
        assert_eq!(p.error(), 10014);
        assert_eq!(p.ws2("WSASendMsg", &[s, 0, 0, 0, 0, 0]), u32::MAX);
        assert_eq!(p.error(), 10014);
    });
}

#[test]
fn without_an_overlapped_they_are_sendto_and_recvfrom() {
    if outbound_sockets_permitted() {
        without_overlapped(false);
        without_overlapped(true);
    }
}

#[test]
fn datagram_receives_and_sends_end_as_on_windows_32() {
    if outbound_sockets_permitted() {
        datagrams(false);
    }
}

#[test]
fn datagram_receives_and_sends_end_as_on_windows_64() {
    if outbound_sockets_permitted() {
        datagrams(true);
    }
}
