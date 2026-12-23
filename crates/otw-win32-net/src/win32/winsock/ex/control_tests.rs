//! WSARecvMsg's `Control.len` (#1786): `bind1246.c rm1786`'s cases that
//! ask for no control messages replayed in a 32-bit and a 64-bit process,
//! line for line against what Windows printed
//! (`testdata/rm1786-x64-windows.txt`, `rm1786-x86-windows.txt`; Server
//! 2025 and 2022 printed the same). The receiving socket is a guest UDP
//! socket on loopback, the sender a host socket; the control buffer is
//! filled with 0xCC before each call. (Not the cases with IP_PKTINFO or
//! IP_RECVECN set: OTW gives no control messages yet, #1798.) What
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
