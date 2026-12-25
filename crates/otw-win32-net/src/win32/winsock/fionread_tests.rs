//! FIONREAD in every socket state (#2022): `fion2022.c` replayed in a
//! 32-bit and a 64-bit process against what Windows printed
//! (`testdata/fion2022-windows.txt`, x86 and x64 alike). The sockets are
//! guest sockets on loopback and BLOCKING throughout: FIONREAD answers at
//! once, 0 where nothing is waiting, whatever the socket's state; both
//! ioctlsocket and WSAIoctl are asked. What the loopback carries is waited
//! for under a deadline (WSAPoll, FIONREAD), never slept for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::tests::outbound_sockets_permitted;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::own_code::testing::Noting;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/fion2022-windows.txt");
/// `fion2022.exe sd2033` (#2033): the same after a local shutdown.
const SHUTDOWN: &str = include_str!("testdata/fion2033-windows.txt");

const A: u32 = 0x6300;
const B: u32 = 0x6304;
const GOT: u32 = 0x6308;
const LEN: u32 = 0x6310;
const ADDRESS: u32 = 0x6500;
const FDS: u32 = 0x6800;
const TEXT: u32 = 0x7200;
const BIG: u32 = 0x10000;
const FIONREAD: u32 = 0x4004_667F;
const POLLHUP: u16 = 0x0002;
const SENTINEL: u32 = 0xDEAD_BEEF;

/// What Windows printed for `label` of the shutdown round (`sd2033`).
fn after_shutdown_windows(label: &str) -> &'static str {
    let prefix = format!("sd2033 {label} ");
    SHUTDOWN.lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"))
}

/// What Windows printed for `label`.
fn windows(label: &str) -> &'static str {
    let prefix = format!("{label} ");
    WINDOWS.lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"))
}

struct Probe {
    ctx: ApiContext,
    m: Noting,
    x64: bool,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Self { ctx, m: Noting::new(x64), x64 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p.m.write_bytes(BIG, &[b'x'; 20000]).unwrap();
        p
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "ws2_32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    fn error(&mut self) -> u32 {
        self.ws2("WSAGetLastError", &[])
    }

    fn address(&mut self, port: u16) {
        let mut bytes = vec![2, 0];
        bytes.extend(port.to_be_bytes());
        bytes.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &bytes).unwrap();
    }

    fn socket(&mut self, kind: u32) -> u32 {
        let s = self.ws2("socket", &[2, kind, if kind == 1 { 6 } else { 17 }]);
        assert_ne!(s, u32::MAX);
        s
    }

    /// `s` bound to 127.0.0.1 and a port of the host's choosing.
    fn bind(&mut self, s: u32) -> u16 {
        self.address(0);
        assert_eq!(self.ws2("bind", &[s, ADDRESS, 16]), 0);
        self.m.write_u32(LEN, 16).unwrap();
        assert_eq!(self.ws2("getsockname", &[s, ADDRESS, LEN]), 0);
        let b = self.m.read_bytes(ADDRESS + 2, 2).unwrap();
        u16::from_be_bytes([b[0], b[1]])
    }

    /// A listener, `c` connected to it, `a` accepted.
    fn pair(&mut self) -> (u32, u32, u32) {
        let l = self.socket(1);
        let port = self.bind(l);
        assert_eq!(self.ws2("listen", &[l, 8]), 0);
        let c = self.socket(1);
        self.address(port);
        assert_eq!(self.ws2("connect", &[c, ADDRESS, 16]), 0);
        let a = self.ws2("accept", &[l, 0, 0]);
        assert_ne!(a, u32::MAX);
        (l, c, a)
    }

    fn send(&mut self, s: u32, bytes: &[u8]) {
        self.m.write_bytes(TEXT, bytes).unwrap();
        assert_eq!(self.ws2("send", &[s, TEXT, bytes.len() as u32, 0]), bytes.len() as u32);
    }

    fn send_big(&mut self, s: u32, bytes: u32) {
        assert_eq!(self.ws2("send", &[s, BIG, bytes, 0]), bytes);
    }

    fn send_to(&mut self, s: u32, port: u16, bytes: u32) {
        self.address(port);
        assert_eq!(self.ws2("sendto", &[s, BIG, bytes, 0, ADDRESS, 16]), bytes);
    }

    /// ioctlsocket's answer: the return, the last error, the value.
    fn ioctl(&mut self, s: u32) -> (i32, u32, u32) {
        self.m.write_u32(A, SENTINEL).unwrap();
        let r = self.ws2("ioctlsocket", &[s, FIONREAD, A]) as i32;
        (r, if r != 0 { self.error() } else { 0 }, self.m.read_u32(A).unwrap())
    }

    /// WSAIoctl's: the return, the last error, the value, the bytes returned.
    fn wsa_ioctl(&mut self, s: u32) -> (i32, u32, u32, u32) {
        self.m.write_u32(B, SENTINEL).unwrap();
        self.m.write_u32(GOT, 0xDEAD).unwrap();
        let r = self.ws2("WSAIoctl", &[s, FIONREAD, 0, 0, B, 4, GOT, 0, 0]) as i32;
        (r, if r != 0 { self.error() } else { 0 }, self.m.read_u32(B).unwrap(), self.m.read_u32(GOT).unwrap())
    }

    /// The probe's `both`.
    fn line(&mut self, label: &str, s: u32) -> String {
        let (r1, e1, a) = self.ioctl(s);
        let (r2, e2, b, got) = self.wsa_ioctl(s);
        format!("{label} ioctl={r1}/{e1} n={a} wsaioctl={r2}/{e2} n={b} ret={got}")
    }

    /// `both` against what Windows printed.
    fn both(&mut self, label: &str, s: u32) {
        let line = self.line(label, s);
        assert_eq!(line, windows(label), "{label} ({})", if self.x64 { "x64" } else { "x86" });
    }

    /// `done` asked until it holds, five seconds at most.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Probe) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(started.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// `s` has `bytes` waiting (what the loopback carries has come).
    fn arrived(&mut self, s: u32, bytes: u32) {
        self.until("data", |p| p.ioctl(s).2 == bytes);
    }

    /// WSAPoll's revents of `s` (POLLRDNORM, no wait).
    fn revents(&mut self, s: u32) -> u16 {
        let size = self.m.ptr_size();
        self.m.write_ptr(FDS, u64::from(s)).unwrap();
        self.m.write_bytes(FDS + size, &0x0100u16.to_le_bytes()).unwrap();
        self.ws2("WSAPoll", &[FDS, 1, 0]);
        let bytes = self.m.read_bytes(FDS + size + 2, 2).unwrap();
        u16::from_le_bytes([bytes[0], bytes[1]])
    }

    /// `s` has seen its peer's end.
    fn ended(&mut self, s: u32) {
        self.until("the end", |p| p.revents(s) & POLLHUP != 0);
    }

    fn recv(&mut self, s: u32, bytes: u32, flags: u32) {
        self.ws2("recv", &[s, BIG + 0x8000, bytes, flags]);
    }

    /// `s` has something to read (WSAPoll's POLLRDNORM).
    fn readable(&mut self, s: u32) {
        self.until("readable", |p| p.revents(s) & 0x0100 != 0);
    }

    /// recv's answer: the return and the last error (0 on success).
    fn recv_answer(&mut self, s: u32) -> (i32, u32) {
        // (As the probe: a 1 s receive timeout, so a recv that would wait ends.)
        self.m.write_u32(A, 1000).unwrap();
        assert_eq!(self.ws2("setsockopt", &[s, 0xFFFF, 0x1006, A, 4]), 0);
        let got = self.ws2("recv", &[s, BIG + 0x8000, 100, 0]) as i32;
        (got, if got < 0 { self.error() } else { 0 })
    }

    /// The probe's `after_shutdown` (`sd2033`): shutdown(`how`), FIONREAD,
    /// recv, FIONREAD.
    fn after_shutdown(&mut self, label: &str, s: u32, how: u32) -> String {
        let shut = self.ws2("shutdown", &[s, how]) as i32;
        let e_shut = if shut != 0 { self.error() } else { 0 };
        let (r1, e1, n1) = self.ioctl(s);
        let (got, e_got) = self.recv_answer(s);
        let (r2, e2, n2) = self.ioctl(s);
        format!("sd2033 {label} shut={shut}/{e_shut} ioctl={r1}/{e1} n={n1} recv={}/{e_got} len={got} ioctl2={r2}/{e2} n={n2}", if got < 0 { -1 } else { 0 })
    }

    /// The probe's data that comes after the shutdown (`sd2033`).
    fn data_after_shutdown(&mut self, label: &str, c: u32, a: u32, how: u32) -> String {
        assert_eq!(self.ws2("shutdown", &[a, how]), 0);
        self.send(c, b"xyz");
        self.readable(a);
        let (_, _, n) = self.ioctl(a);
        let (got, e_got) = self.recv_answer(a);
        format!("sd2033 {label} ioctl_n={n} recv={}/{e_got} len={got}", if got < 0 { -1 } else { 0 })
    }

    fn close(&mut self, sockets: &[u32]) {
        for &s in sockets {
            assert_eq!(self.ws2("closesocket", &[s]), 0);
        }
    }
}

fn both_widths(test: impl Fn(&mut Probe)) {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        test(&mut Probe::new(x64));
    }
}

/// A socket that is not connected has nothing: 0, at once, blocking.
#[test]
fn a_socket_with_no_connection_has_nothing_waiting() {
    both_widths(|p| {
        let s = p.socket(1);
        p.both("tcp-unconnected", s);
        let port = p.bind(s);
        p.both("tcp-bound", s);
        assert_eq!(p.ws2("listen", &[s, 8]), 0);
        p.both("tcp-listening", s);
        // A connection waiting to be accepted is not data.
        let c = p.socket(1);
        p.address(port);
        assert_eq!(p.ws2("connect", &[c, ADDRESS, 16]), 0);
        p.both("tcp-listening-pending", s);
        let a = p.ws2("accept", &[s, 0, 0]);
        p.both("tcp-accepted-empty", a);
        p.both("tcp-client-empty", c);
        p.close(&[a, c, s]);
    });
}

/// A connected socket: the bytes waiting, all of them, the peek of none
/// of them taken; 0 once drained.
#[test]
fn a_connected_stream_counts_the_bytes_waiting() {
    both_widths(|p| {
        let (l, c, a) = p.pair();
        p.send(c, b"hello");
        p.arrived(a, 5);
        p.both("tcp-data5", a);
        p.send(c, b"abc");
        p.arrived(a, 8);
        p.both("tcp-data8", a);
        p.both("tcp-data8-again", a);
        p.recv(a, 3, 0);
        p.both("tcp-data5-after-recv3", a);
        p.recv(a, 100, 0);
        p.both("tcp-drained", a);
        p.send_big(c, 10000);
        p.arrived(a, 10000);
        p.both("tcp-data10000", a);
        p.send_big(c, 10000);
        p.arrived(a, 20000);
        p.both("tcp-data20000", a);
        p.close(&[a, c, l]);
    });
}

/// After the peer ended the connection: 0, or what it left unread.
#[test]
fn a_stream_whose_peer_ended_has_what_was_left_unread() {
    both_widths(|p| {
        let (l, c, a) = p.pair();
        assert_eq!(p.ws2("shutdown", &[c, 1]), 0);
        p.ended(a);
        p.both("tcp-peer-shutdown-empty", a);
        p.both("tcp-shutdown-sender", c);
        p.close(&[a, c]);

        let (_, c, a) = p.pair();
        p.send(c, b"bye");
        p.arrived(a, 3);
        p.close(&[c]);
        p.ended(a);
        p.both("tcp-peer-closed-with-data", a);
        p.recv(a, 100, 0);
        p.both("tcp-peer-closed-drained", a);
        p.close(&[a]);

        let (_, c, a) = p.pair();
        p.close(&[c]);
        p.ended(a);
        p.both("tcp-peer-closed-empty", a);
        p.close(&[a, l]);
    });
}

/// A datagram socket counts every waiting datagram's bytes.
#[test]
fn a_datagram_socket_counts_every_waiting_datagrams_bytes() {
    both_widths(|p| {
        let u = p.socket(2);
        p.both("udp-unbound", u);
        let port = p.bind(u);
        p.both("udp-bound-empty", u);
        let v = p.socket(2);
        p.send_to(v, port, 3);
        p.arrived(u, 3);
        p.both("udp-one3", u);
        p.send_to(v, port, 4);
        p.arrived(u, 7);
        p.both("udp-two3-4", u);
        p.send_to(v, port, 1000);
        p.arrived(u, 1007);
        p.both("udp-three-1000", u);
        p.recv(u, 5000, 0);
        p.both("udp-after-recv1", u);
        p.recv(u, 5000, 0);
        p.recv(u, 5000, 0);
        p.both("udp-drained", u);
        p.send_to(v, port, 0);
        p.arrived(u, 1);
        p.both("udp-empty-datagram", u);
        p.recv(u, 5000, 0);
        p.send_to(v, port, 3000);
        p.arrived(u, 3000);
        p.recv(u, 10, 0x02);
        p.both("udp-3000-small-peek", u);
        p.close(&[u, v]);

        let u = p.socket(2);
        let port = p.bind(u);
        let v = p.socket(2);
        p.address(port);
        assert_eq!(p.ws2("connect", &[v, ADDRESS, 16]), 0);
        p.both("udp-connected-empty", v);
        p.close(&[u, v]);
    });
}

/// A local shutdown (#2033, `fion2022.exe sd2033`): the receive side shut
/// (SD_RECEIVE, SD_BOTH) counts 0 though data is waiting, with data
/// waiting, with none and with data that comes after, and its recv fails
/// (WSAECONNABORTED with data, WSAESHUTDOWN without); a send side shut
/// still counts and reads what is there.
#[test]
fn a_socket_shut_for_receiving_counts_nothing_and_fails_its_receives() {
    both_widths(|p| {
        for (name, how) in [("receive", 0), ("send", 1), ("both", 2)] {
            let (l, c, a) = p.pair();
            p.send(c, b"xy");
            p.arrived(a, 2);
            let label = format!("tcp-{name}-data-before");
            assert_eq!(p.after_shutdown(&label, a, how), after_shutdown_windows(&label), "{label}");
            p.close(&[a, c]);

            // (Shut for sending with nothing: its recv waits out the
            // timeout, which is not what is pinned here.)
            let (_, c, a) = p.pair();
            if how != 1 {
                let label = format!("tcp-{name}-empty");
                assert_eq!(p.after_shutdown(&label, a, how), after_shutdown_windows(&label), "{label}");
            }
            p.close(&[a, c]);

            let (_, c, a) = p.pair();
            let label = format!("tcp-{name}-data-after");
            assert_eq!(p.data_after_shutdown(&label, c, a, how), after_shutdown_windows(&label), "{label}");
            p.close(&[a, c, l]);
        }

        // A connected datagram socket shut for receiving, a datagram waiting.
        let u = p.socket(2);
        let port = p.bind(u);
        let v = p.socket(2);
        p.address(port);
        assert_eq!(p.ws2("connect", &[v, ADDRESS, 16]), 0);
        p.m.write_u32(LEN, 16).unwrap();
        assert_eq!(p.ws2("getsockname", &[v, ADDRESS, LEN]), 0);
        let b = p.m.read_bytes(ADDRESS + 2, 2).unwrap();
        p.address(u16::from_be_bytes([b[0], b[1]]));
        assert_eq!(p.ws2("connect", &[u, ADDRESS, 16]), 0);
        p.send(u, b"abc");
        p.readable(v);
        let label = "udp-receive-data-before";
        assert_eq!(p.after_shutdown(label, v, 0), after_shutdown_windows(label), "{label}");
        p.close(&[u, v]);
    });
}
