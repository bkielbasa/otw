//! A UDP socket's ICMP port unreachable reports (#1546): `bind1246.c
//! ra1575`'s `ra-udp` lines (`testdata/ra1575-windows.txt`) replayed
//! against the reports and through WinSock's calls, a report given to
//! the socket's host socket as its system would (the host tells only a
//! connected socket: the last test makes one).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

use super::*;
use crate::win32::winsock::tests::{invoke, last_error, outbound_sockets_permitted, put_sockaddr, started, TestMemory};
use crate::win32::winsock::{WSAECONNRESET, WSAEFAULT, WSAEINVAL, WSAEWOULDBLOCK};

const WINDOWS: &str = include_str!("testdata/ra1575-windows.txt");

fn windows(label: &str) -> &'static str {
    WINDOWS.lines().find(|line| line.starts_with(&format!("ra-udp {label} "))).unwrap_or_else(|| panic!("{label}"))
}

const NOBODY: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 7));
const OTHER: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8));

/// Two datagrams, two reports, in order; MSG_PEEK leaves one (`two-sends`,
/// `peek`).
#[test]
fn each_report_fails_one_receive_and_a_peek_leaves_it() {
    assert!(windows("two-sends").starts_with("ra-udp two-sends recvfrom=-1/10054/from=nobody/16 recvfrom=-1/10054/from=nobody/16 recvfrom=-1/10035"));
    assert!(windows("peek").starts_with("ra-udp peek recvfrom=-1/10054/from=nobody/16 recvfrom=-1/10054/from=nobody/16 recvfrom=-1/10035"));
    let reports = Reports::default();
    reports.came(NOBODY);
    reports.came(OTHER);
    assert_eq!(reports.take(true), Some(NOBODY));
    assert_eq!(reports.take(false), Some(NOBODY));
    assert_eq!(reports.last(), Some(NOBODY));
    assert!(reports.pending());
    assert_eq!(reports.take(false), Some(OTHER));
    assert_eq!(reports.take(false), None);
    assert!(!reports.pending());
}

/// SIO_UDP_CONNRESET FALSE drops the reports that come from then on;
/// one there already stays; TRUE keeps them again (`connreset-off`,
/// `connreset-off-late`).
#[test]
fn reports_that_come_while_turned_off_are_dropped() {
    assert!(windows("connreset-off").contains("recvfrom=-1/10035/from=untouched/16 on=0 recvfrom=-1/10035/from=untouched/16 recvfrom=-1/10054/from=nobody/16"));
    assert!(windows("connreset-off-late").contains("ioctl=0 recvfrom=-1/10054/from=nobody/16"));
    let reports = Reports::default();
    reports.set_reporting(false);
    reports.came(NOBODY);
    reports.set_reporting(true);
    assert_eq!(reports.take(false), None);
    reports.came(NOBODY);
    reports.set_reporting(false);
    assert_eq!(reports.take(false), Some(NOBODY));
}

const VALUE: u32 = 0x2100;
const RETURNED: u32 = 0x2110;
const OUT: u32 = 0x2120;
const FROM: u32 = 0x2200;
const FROM_LEN: u32 = 0x2210;
const BUF: u32 = 0x2300;
const TO: u32 = 0x2400;

fn ioctl(ctx: &ApiContext, memory: &mut TestMemory, s: u32, input: u32, length: u32, out: u32) -> String {
    memory.write_u32(RETURNED, 0xdead);
    let r = invoke(ctx, memory, "WSAIoctl", &[s, SIO_UDP_CONNRESET, input, length, out, if out != 0 { 8 } else { 0 }, RETURNED, 0, 0]).value;
    let code = if r == 0 { 0 } else { last_error(ctx) };
    format!("{}/{}/{:x}", r as i32, code, memory.read_u32(RETURNED).unwrap())
}

fn udp_socket(ctx: &ApiContext, memory: &mut TestMemory) -> u32 {
    invoke(ctx, memory, "socket", &[2, 2, 0]).value
}

fn bind_loopback(ctx: &ApiContext, memory: &mut TestMemory, s: u32) {
    put_sockaddr(memory, TO, "127.0.0.1:0");
    assert_eq!(invoke(ctx, memory, "bind", &[s, TO, 16]).value, 0);
    memory.write_u32(VALUE, 1);
    assert_eq!(invoke(ctx, memory, "ioctlsocket", &[s, 0x8004_667E, VALUE]).value, 0);
}

/// The system's report of a datagram from `s` to `to` that found no one.
fn report(ctx: &ApiContext, s: u32, to: SocketAddr) {
    let shared = ctx.shared.borrow();
    let GuestSocket::Udp(socket) = &shared.ext.get::<WinSockState>().sockets[&s].kind else { panic!("not UDP") };
    socket.reports().came(to);
}

/// recvfrom as the probe prints it: `ret/gle/from=WHO/LEN`.
fn recvfrom(ctx: &ApiContext, memory: &mut TestMemory, s: u32) -> String {
    memory.write_bytes(FROM, &[0xcc; 16]);
    memory.write_u32(FROM_LEN, 16);
    let r = invoke(ctx, memory, "recvfrom", &[s, BUF, 16, 0, FROM, FROM_LEN]).value as i32;
    let code = if r < 0 { last_error(ctx) } else { 0 };
    let from = memory.read_bytes(FROM, 8).unwrap();
    let who = if from[0] == 0xcc {
        "untouched"
    } else if u16::from_be_bytes([from[2], from[3]]) == NOBODY.port() && from[4..8] == [127, 0, 0, 1] {
        "nobody"
    } else {
        "other"
    };
    format!("recvfrom={r}/{code}/from={who}/{}", memory.read_u32(FROM_LEN).unwrap())
}

fn fionread(ctx: &ApiContext, memory: &mut TestMemory, s: u32) -> u32 {
    assert_eq!(invoke(ctx, memory, "ioctlsocket", &[s, 0x4004_667F, VALUE]).value, 0);
    memory.read_u32(VALUE).unwrap()
}

/// An unconnected socket's report: FIONREAD 1, then recvfrom fails once
/// with WSAECONNRESET and the address the datagram went to, then would
/// block (`unconnected`).
#[test]
fn an_unconnected_sockets_report_fails_its_next_recvfrom_as_on_windows() {
    let line = windows("unconnected");
    let (ctx, mut memory) = started();
    let s = udp_socket(&ctx, &mut memory);
    bind_loopback(&ctx, &mut memory, s);
    report(&ctx, s, NOBODY);
    assert!(line.contains(&format!("fionread={}", fionread(&ctx, &mut memory, s))), "{line}");
    let first = recvfrom(&ctx, &mut memory, s);
    assert!(line.contains(&format!("poll=1/0x100 {first} soerror=0/0 fionread={}", fionread(&ctx, &mut memory, s))), "{line}: {first}");
    let second = recvfrom(&ctx, &mut memory, s);
    assert!(line.ends_with(&second), "{line}: {second}");
}

/// recv fails as recvfrom does (`recv`: recv=-1/10054).
#[test]
fn a_report_fails_recv_too() {
    assert!(windows("recv").starts_with("ra-udp recv recv=-1/10054"));
    let (ctx, mut memory) = started();
    let s = udp_socket(&ctx, &mut memory);
    bind_loopback(&ctx, &mut memory, s);
    report(&ctx, s, NOBODY);
    assert_eq!(invoke(&ctx, &mut memory, "recv", &[s, BUF, 16, 0]).value, u32::MAX);
    assert_eq!(last_error(&ctx), WSAECONNRESET);
    assert_eq!(invoke(&ctx, &mut memory, "recv", &[s, BUF, 16, 0]).value, u32::MAX);
    assert_eq!(last_error(&ctx), WSAEWOULDBLOCK);
}

/// WSAIoctl(SIO_UDP_CONNRESET)'s input and its refusals, the count of
/// bytes returned never written (`connreset-args`); FALSE given before
/// the socket is bound holds once it is.
#[test]
fn sio_udp_connreset_is_taken_as_on_windows() {
    let line = windows("connreset-args");
    let (ctx, mut memory) = started();
    let s = udp_socket(&ctx, &mut memory);
    memory.write_u32(VALUE, 0);
    let ours = [
        ("null", ioctl(&ctx, &mut memory, s, 0, 4, 0)),
        ("len0", ioctl(&ctx, &mut memory, s, VALUE, 0, 0)),
        ("len1", ioctl(&ctx, &mut memory, s, VALUE, 1, 0)),
        ("len8", ioctl(&ctx, &mut memory, s, VALUE, 8, 0)),
        ("out", ioctl(&ctx, &mut memory, s, VALUE, 4, OUT)),
    ];
    for (label, got) in ours {
        assert!(line.contains(&format!(" {label}={got}")), "{line}: {label}={got}");
    }
    // Off before the bind: the report of the bound socket is dropped.
    bind_loopback(&ctx, &mut memory, s);
    report(&ctx, s, NOBODY);
    assert_eq!(recvfrom(&ctx, &mut memory, s), "recvfrom=-1/10035/from=untouched/16");
    // Any value but 0 is TRUE (`two`, then the report).
    memory.write_u32(VALUE, 2);
    let two = ioctl(&ctx, &mut memory, s, VALUE, 4, 0);
    assert!(line.contains(&format!(" two={two} recvfrom=-1/10054/from=nobody/16")), "{line}: {two}");
    report(&ctx, s, NOBODY);
    assert_eq!(recvfrom(&ctx, &mut memory, s), "recvfrom=-1/10054/from=nobody/16");
    let tcp = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    let got = ioctl(&ctx, &mut memory, tcp, VALUE, 4, 0);
    assert!(line.contains(&format!(" tcp={got}")), "{line}: {got}");
    let none = ioctl(&ctx, &mut memory, s, 0, 0, 0);
    assert!(line.ends_with(&format!(" none={none}")), "{line}: {none}");
    assert_eq!((WSAEFAULT, WSAEINVAL), (10014, 10022));
}

/// A connected socket's datagram to a loopback port no one has (UDP port
/// 1): the host says so, the next receive fails with WSAECONNRESET once,
/// sends go on (`connected`: recv=-1/10054 recv=-1/10035 send=1/0).
#[test]
fn a_connected_sockets_datagram_to_a_closed_port_fails_its_next_receive() {
    if !outbound_sockets_permitted() {
        return;
    }
    assert!(windows("connected").contains("recv=-1/10054 recv=-1/10035 send=1/0"));
    let (ctx, mut memory) = started();
    let s = udp_socket(&ctx, &mut memory);
    bind_loopback(&ctx, &mut memory, s);
    put_sockaddr(&mut memory, TO, "127.0.0.1:1");
    assert_eq!(invoke(&ctx, &mut memory, "connect", &[s, TO, 16]).value, 0);
    memory.write_bytes(BUF, b"x");
    assert_eq!(invoke(&ctx, &mut memory, "send", &[s, BUF, 1, 0]).value, 1);
    // (The system's answer comes when it comes.)
    let deadline = Instant::now() + Duration::from_secs(10);
    let failed = loop {
        let r = invoke(&ctx, &mut memory, "recv", &[s, BUF, 16, 0]).value;
        let code = last_error(&ctx);
        if r != u32::MAX || code != WSAEWOULDBLOCK || Instant::now() >= deadline {
            break (r, code);
        }
        std::thread::yield_now();
    };
    assert_eq!(failed, (u32::MAX, WSAECONNRESET));
    assert_eq!(invoke(&ctx, &mut memory, "recv", &[s, BUF, 16, 0]).value, u32::MAX);
    assert_eq!(last_error(&ctx), WSAEWOULDBLOCK);
    assert_eq!(invoke(&ctx, &mut memory, "send", &[s, BUF, 1, 0]).value, 1, "{}", last_error(&ctx));
}

/// An unconnected socket's two datagrams to loopback ports no one has
/// (UDP port 1 of 127.0.0.1 and 127.0.0.2): on a Linux host (its error
/// queue, #1697) the next two recvfrom fail with WSAECONNRESET, each
/// writing where its datagram went, then one would block, sends going on
/// (`unconnected`, `two-sends`). macOS tells an unconnected socket
/// nothing.
#[test]
fn an_unconnected_sockets_datagrams_to_closed_ports_fail_a_recvfrom_each_on_linux() {
    if !cfg!(target_os = "linux") || !outbound_sockets_permitted() {
        return;
    }
    assert!(windows("two-sends").starts_with("ra-udp two-sends recvfrom=-1/10054/from=nobody/16 recvfrom=-1/10054/from=nobody/16 recvfrom=-1/10035"));
    let (ctx, mut memory) = started();
    let s = udp_socket(&ctx, &mut memory);
    bind_loopback(&ctx, &mut memory, s);
    memory.write_bytes(BUF, b"x");
    for to in ["127.0.0.1:1", "127.0.0.2:1"] {
        put_sockaddr(&mut memory, TO, to);
        assert_eq!(invoke(&ctx, &mut memory, "sendto", &[s, BUF, 1, 0, TO, 16]).value, 1, "{}", last_error(&ctx));
    }
    let mut got = Vec::new();
    // (The system's answers come when they come.)
    let deadline = Instant::now() + Duration::from_secs(10);
    while got.len() < 2 && Instant::now() < deadline {
        memory.write_bytes(FROM, &[0xcc; 16]);
        memory.write_u32(FROM_LEN, 16);
        let r = invoke(&ctx, &mut memory, "recvfrom", &[s, BUF, 16, 0, FROM, FROM_LEN]).value;
        let code = last_error(&ctx);
        if r == u32::MAX && code == WSAEWOULDBLOCK {
            std::thread::yield_now();
            continue;
        }
        let from = memory.read_bytes(FROM, 8).unwrap();
        got.push(format!("{}/{code}/{}.{}.{}.{}:{}", r as i32, from[4], from[5], from[6], from[7], u16::from_be_bytes([from[2], from[3]])));
    }
    assert_eq!(got, ["-1/10054/127.0.0.1:1", "-1/10054/127.0.0.2:1"]);
    assert_eq!(invoke(&ctx, &mut memory, "recvfrom", &[s, BUF, 16, 0, FROM, FROM_LEN]).value, u32::MAX);
    assert_eq!(last_error(&ctx), WSAEWOULDBLOCK);
    assert_eq!(invoke(&ctx, &mut memory, "sendto", &[s, BUF, 1, 0, TO, 16]).value, 1, "{}", last_error(&ctx));
}
