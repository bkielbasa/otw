//! A datagram longer than the buffer (#1665): `bind1246.c ms1665`'s
//! datagram cases replayed in a 32-bit and a 64-bit process, line for line
//! against what Windows printed (`testdata/ms1665-windows.txt`; Server 2025
//! and 2022, 32-bit and 64-bit, printed the same). The sockets are guest
//! UDP sockets on loopback, `u` receiving, `v` sending "hello" and "world"
//! before each call, which asks for 2 bytes. A program's waits are the
//! leaf's poll here; a datagram sent is waited for (FIONREAD, select)
//! under a deadline.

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

const WINDOWS: &str = include_str!("testdata/ms1665-windows.txt");

const OV: u32 = 0x6000;
const WSABUF: u32 = 0x6100;
const N: u32 = 0x6200;
const FLAGS: u32 = 0x6204;
const N2: u32 = 0x6208;
const F2: u32 = 0x620C;
const FROMLEN: u32 = 0x6210;
const KEY: u32 = 0x6218;
const GOT: u32 = 0x6220;
const ADDRESS: u32 = 0x6300;
const FROM: u32 = 0x6320;
const MSG: u32 = 0x6400;
const SET: u32 = 0x6480;
const TIMEVAL: u32 = 0x6500;
const BUF: u32 = 0x7000;
const NEXT: u32 = 0x7100;
const TEXT: u32 = 0x7200;
const BIG: u32 = 0x8000;
const DEAD: u32 = 0xdead;
const MSG_PEEK: u32 = 0x02;
const MSG_PARTIAL: u32 = 0x8000;
const FIONBIO: u32 = 0x8004_667E;
const FIONREAD: u32 = 0x4004_667F;
const STATUS_PENDING: u64 = 0x103;
/// The probe's completion routine (`ms_routine`).
const ROUTINE: u32 = 0x0040_1000;

/// What Windows printed for `label`.
fn windows(label: &str) -> &'static str {
    let prefix = format!("{label} ");
    WINDOWS.lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"))
}

struct Probe {
    ctx: ApiContext,
    m: Noting,
    x64: bool,
    u: u32,
    v: u32,
    port: u16,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let mut ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        // (Where SIO_GET_EXTENSION_FUNCTION_POINTER's thunks go.)
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7F00_0000)].into_iter().collect());
        let mut p = Self { ctx, m: Noting::new(x64), x64, u: 0, v: 0, port: 0 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        let (u, port) = p.udp(1);
        let (v, _) = p.udp(1);
        (p.u, p.v, p.port) = (u, v, port);
        p
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("ws2_32.dll", name, args)
    }

    fn k32(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("KERNEL32.dll", name, args)
    }

    fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    /// A WinSock call's ret and gle as the probe prints them (`ok`: 0 is
    /// success).
    fn wsa(&mut self, name: &str, args: &[u32]) -> (i32, u32) {
        let r = self.ws2(name, args) as i32;
        (r, if r != 0 { self.ws2("WSAGetLastError", &[]) } else { 0 })
    }

    /// A KERNEL32 BOOL call's ret and GetLastError (0 when it succeeded).
    fn bool_call(&mut self, name: &str, args: &[u32]) -> (i32, u32) {
        let r = self.k32(name, args) as i32;
        (r, if r == 0 { self.k32("GetLastError", &[]) } else { 0 })
    }

    /// A guest UDP socket on loopback (WSASocket's `flags`: 1 overlapped)
    /// and its port.
    fn udp(&mut self, flags: u32) -> (u32, u16) {
        let s = self.ws2("WSASocketA", &[2, 2, 17, 0, 0, flags]);
        self.m.write_bytes(ADDRESS, &[2, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(self.ws2("bind", &[s, ADDRESS, 16]), 0);
        self.m.write_u32(FROMLEN, 16).unwrap();
        assert_eq!(self.ws2("getsockname", &[s, ADDRESS, FROMLEN]), 0);
        let b = self.m.read_bytes(ADDRESS + 2, 2).unwrap();
        (s, u16::from_be_bytes([b[0], b[1]]))
    }

    /// `v` sends each of `texts` to `port`.
    fn send_to(&mut self, port: u16, texts: &[&[u8]]) {
        for text in texts {
            self.m.write_bytes(TEXT, text).unwrap();
            let mut to = vec![2, 0];
            to.extend(port.to_be_bytes());
            to.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
            self.m.write_bytes(ADDRESS, &to).unwrap();
            assert_eq!(self.ws2("sendto", &[self.v, TEXT, text.len() as u32, 0, ADDRESS, 16]), text.len() as u32);
        }
    }

    fn fionread(&mut self, s: u32) -> u32 {
        self.m.write_u32(N2, DEAD).unwrap();
        assert_eq!(self.ws2("ioctlsocket", &[s, FIONREAD, N2]), 0);
        self.m.read_u32(N2).unwrap()
    }

    /// Whether `s` is readable now (select, no wait).
    fn readable(&mut self, s: u32) -> bool {
        self.m.write_u32(SET, 1).unwrap();
        let place = SET + self.ptr();
        self.m.write_ptr(place, u64::from(s)).unwrap();
        self.m.write_bytes(TIMEVAL, &[0; 8]).unwrap();
        self.ws2("select", &[0, SET, 0, 0, TIMEVAL]) == 1
    }

    /// `texts` sent to `s` (at `port`) and there: FIONREAD their bytes,
    /// readable, five seconds at most.
    #[track_caller]
    fn arrive(&mut self, s: u32, port: u16, texts: &[&[u8]]) {
        let before = self.fionread(s);
        self.send_to(port, texts);
        let mut bytes = before + texts.iter().map(|t| t.len() as u32).sum::<u32>();
        // A lone empty datagram counts 1 (`fion2022`, #2022).
        if bytes == 0 && !texts.is_empty() {
            bytes = 1;
        }
        let started = Instant::now();
        while self.fionread(s) != bytes || !self.readable(s) {
            if started.elapsed() > Duration::from_secs(5) {
                let (have, readable) = (self.fionread(s), self.readable(s));
                panic!("datagrams to {s}: FIONREAD {have} of {bytes}, readable {readable}, {texts:?}");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The probe's `ms_two`.
    /// "hello" and "world" sent to `u` while a receive is under way (it
    /// takes the first as it comes: `ended` waits for that).
    fn two_later(&mut self) {
        let port = self.port;
        self.send_to(port, &[b"hello", b"world"]);
    }

    #[track_caller]
    fn two(&mut self) {
        let (u, port) = (self.u, self.port);
        self.arrive(u, port, &[b"hello", b"world"]);
    }

    /// The probe's `ms_fill`: BUF's 8 bytes '.'.
    fn fill(&mut self) {
        self.m.write_bytes(BUF, b"........").unwrap();
    }

    fn buf(&mut self) -> String {
        String::from_utf8(self.m.read_bytes(BUF, 8).unwrap()).unwrap()
    }

    /// The probe's `ms_show`.
    fn show(&mut self, label: &str, r: i32, gle: u32, n: u32, fl: u32) {
        let buf = self.buf();
        check(format!("ms-{label} ret={r} gle={gle} n={n:#x} fl={fl:#x} buf={buf}"));
    }

    /// `ms_show` of N and FLAGS.
    fn show_nf(&mut self, label: &str, r: i32, gle: u32) {
        let (n, fl) = (self.m.read_u32(N).unwrap(), self.m.read_u32(FLAGS).unwrap());
        self.show(label, r, gle, n, fl);
    }

    /// The probe's `ms_next`: the datagram a recv of 64 gets next. (What
    /// Windows got came before the call: it is here, or nothing is.)
    fn next(&mut self, label: &str, s: u32) {
        let label = format!("ms-{label}-next");
        let some = !windows(&label).ends_with(" none");
        let started = Instant::now();
        while some && !self.readable(s) {
            assert!(started.elapsed() < Duration::from_secs(5), "{label}");
            std::thread::sleep(Duration::from_millis(1));
        }
        if !self.readable(s) {
            return check(format!("{label} none"));
        }
        let (r, gle) = self.wsa("recv", &[s, NEXT, 64, 0]);
        let data = self.m.read_bytes(NEXT, r.max(0) as usize).unwrap();
        check(format!("{label} ret={r} gle={} data={}", if r < 0 { gle } else { 0 }, String::from_utf8_lossy(&data)));
        while self.readable(s) {
            self.ws2("recv", &[s, NEXT, 64, 0]);
        }
    }

    /// One WSABUF of `length` at `at` (index `i`).
    fn wsabuf(&mut self, i: u32, length: u32, at: u32) {
        let place = WSABUF + i * 2 * self.ptr();
        self.m.write_u32(place, length).unwrap();
        self.m.write_ptr(place + self.ptr(), u64::from(at)).unwrap();
    }

    /// N 0xdead and FLAGS `flags`.
    fn nf(&mut self, flags: u32) {
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_u32(FLAGS, flags).unwrap();
    }

    /// The OVERLAPPED at OV, zeroed, its hEvent `event`.
    fn ov(&mut self, event: u32) -> u32 {
        self.m.write_bytes(OV, &[0; 32]).unwrap();
        let place = OV + 2 * self.ptr() + 8;
        self.m.write_ptr(place, u64::from(event)).unwrap();
        OV
    }

    fn internal(&mut self) -> u64 {
        self.m.read_ptr(OV).unwrap()
    }

    fn high(&mut self) -> u64 {
        let at = OV + self.ptr();
        self.m.read_ptr(at).unwrap()
    }

    fn event(&mut self) -> u32 {
        let at = OV + 2 * self.ptr() + 8;
        self.m.read_ptr(at).unwrap() as u32
    }

    /// The leaf's poll until the OVERLAPPED's I/O has ended (a wait's).
    fn ended(&mut self) {
        let started = Instant::now();
        loop {
            crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
            if self.internal() != STATUS_PENDING {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "an end");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The probe's `ms_end`: the OVERLAPPED, GetOverlappedResult and
    /// WSAGetOverlappedResult of `s`.
    fn end(&mut self, label: &str, s: u32) {
        self.ended();
        let event = self.event();
        let set = if event != 0 { self.k32("WaitForSingleObject", &[event, 0]) } else { 999 };
        let (internal, high) = (self.internal(), self.high());
        let wait = self.k32("WaitForSingleObject", &[s, 0]);
        check(format!("ms-{label}-end event={set} internal={internal:#x} high={high} wait={wait}"));
        self.m.write_u32(N2, DEAD).unwrap();
        let (r, gle) = self.bool_call("GetOverlappedResult", &[s, OV, N2, 0]);
        let n = self.m.read_u32(N2).unwrap();
        check(format!("ms-{label}-gor ret={r} gle={gle} n={n:#x}"));
        self.m.write_u32(N2, DEAD).unwrap();
        self.m.write_u32(F2, 0x77).unwrap();
        let r = self.ws2("WSAGetOverlappedResult", &[s, OV, N2, 0, F2]) as i32;
        let gle = if r == 0 { self.ws2("WSAGetLastError", &[]) } else { 0 };
        let (n, fl) = (self.m.read_u32(N2).unwrap(), self.m.read_u32(F2).unwrap());
        check(format!("ms-{label}-wgor ret={r} gle={gle} n={n:#x} fl={fl:#x}"));
    }

    /// The sender's family, whether its port was written, and the length
    /// at `length_at`.
    fn from(&mut self, length_at: u32) -> (u16, &'static str, u32) {
        let b = self.m.read_bytes(FROM, 4).unwrap();
        let port = if u16::from_le_bytes([b[2], b[3]]) == 0x7777 { "left" } else { "set" };
        (u16::from_le_bytes([b[0], b[1]]), port, self.m.read_u32(length_at).unwrap())
    }

    /// A WSAMSG at MSG: the sender into FROM, one WSABUF at WSABUF.
    fn message(&mut self) {
        self.m.write_bytes(MSG, &[0; 56]).unwrap();
        self.m.write_bytes(FROM, &[0x77; 16]).unwrap();
        let p = self.ptr();
        self.m.write_ptr(MSG, u64::from(FROM)).unwrap();
        self.m.write_u32(MSG + p, 16).unwrap();
        self.m.write_ptr(MSG + 2 * p, u64::from(WSABUF)).unwrap();
        self.m.write_u32(MSG + 3 * p, 1).unwrap();
    }

    /// The WSAMSG's flags and its name's length.
    fn message_fields(&mut self) -> (u32, u32) {
        let p = self.ptr();
        let flags_at = if self.x64 { MSG + 48 } else { MSG + 24 };
        (self.m.read_u32(flags_at).unwrap(), self.m.read_u32(MSG + p).unwrap())
    }

    fn event_new(&mut self) -> u32 {
        self.k32("CreateEventA", &[0, 1, 0, 0])
    }
}

fn check(line: String) {
    let label = line.split(' ').next().unwrap().to_owned();
    assert_eq!(line, windows(&label), "{label}");
}

/// recv, recvfrom, WSARecv, WSARecvFrom and WSARecvMsg without an
/// OVERLAPPED (`ms_calls`).
fn calls(p: &mut Probe) {
    let u = p.u;
    for (label, nonblocking, flags) in [("recv", false, 0), ("recv-nb", true, 0)] {
        if nonblocking {
            p.m.write_u32(N2, 1).unwrap();
            assert_eq!(p.ws2("ioctlsocket", &[u, FIONBIO, N2]), 0);
        }
        p.two();
        p.fill();
        let (r, gle) = p.wsa("recv", &[u, BUF, 2, flags]);
        p.show(label, r, gle, DEAD, 0);
        p.next(label, u);
        if nonblocking {
            p.m.write_u32(N2, 0).unwrap();
            assert_eq!(p.ws2("ioctlsocket", &[u, FIONBIO, N2]), 0);
        }
    }
    // (A blocking recv of datagrams there by the time it looks.)
    p.two();
    p.fill();
    let (r, gle) = p.wsa("recv", &[u, BUF, 2, 0]);
    p.show("recv-wait", r, gle, DEAD, 0);
    p.next("recv-wait", u);

    p.two();
    p.fill();
    let (r, gle) = p.wsa("recv", &[u, BUF, 2, MSG_PEEK]);
    p.show("recv-peek", r, gle, DEAD, 0);
    p.fill();
    let (r, gle) = p.wsa("recv", &[u, BUF, 2, MSG_PEEK]);
    p.show("recv-peek2", r, gle, DEAD, 0);
    p.next("recv-peek", u);

    p.two();
    p.fill();
    let (r, gle) = p.wsa("recv", &[u, BUF, 0, 0]);
    p.show("recv-zero", r, gle, DEAD, 0);
    p.next("recv-zero", u);

    let port = p.port;
    p.arrive(u, port, &[b"", b"world"]);
    p.fill();
    let (r, gle) = p.wsa("recv", &[u, BUF, 0, 0]);
    p.show("recv-empty-zero", r, gle, DEAD, 0);
    p.next("recv-empty-zero", u);

    p.arrive(u, port, &[b""]);
    p.fill();
    let (r, gle) = p.wsa("recv", &[u, BUF, 2, 0]);
    p.show("recv-empty", r, gle, DEAD, 0);
    p.next("recv-empty", u);

    let pattern: Vec<u8> = (0..1500u32).map(|i| (i * 7 + 1) as u8).collect();
    p.arrive(u, port, &[&pattern]);
    p.m.write_bytes(BIG, &[0; 2000]).unwrap();
    let (r, gle) = p.wsa("recv", &[u, BIG, 1000, 0]);
    let got = p.m.read_bytes(BIG, 1001).unwrap();
    let start = u8::from(got[..1000] == pattern[..1000] && got[1000] == 0);
    check(format!("ms-recv-big ret={r} gle={gle} start={start}"));
    p.next("recv-big", u);

    p.two();
    p.fill();
    p.m.write_bytes(FROM, &[0x77; 16]).unwrap();
    p.m.write_u32(FROMLEN, 16).unwrap();
    let (r, gle) = p.wsa("recvfrom", &[u, BUF, 2, 0, FROM, FROMLEN]);
    p.show("recvfrom", r, gle, DEAD, 0);
    let (family, port_set, length) = p.from(FROMLEN);
    check(format!("ms-recvfrom-from family={family:#x} port={port_set} len={length}"));
    p.next("recvfrom", u);

    p.wsabuf(0, 2, BUF);
    for (label, flags, count) in [("wsarecv", 0, 1), ("wsarecv-partial", MSG_PARTIAL, 1), ("wsarecv-peek", MSG_PEEK, 1), ("wsarecv-two", 0, 2)] {
        p.two();
        p.fill();
        p.wsabuf(1, 2, BUF + 4);
        p.nf(flags);
        let (r, gle) = p.wsa("WSARecv", &[u, WSABUF, count, N, FLAGS, 0, 0]);
        p.show_nf(label, r, gle);
        p.next(label, u);
    }

    p.two();
    p.fill();
    p.nf(0);
    p.m.write_bytes(FROM, &[0x77; 16]).unwrap();
    p.m.write_u32(FROMLEN, 16).unwrap();
    let (r, gle) = p.wsa("WSARecvFrom", &[u, WSABUF, 1, N, FLAGS, FROM, FROMLEN, 0, 0]);
    p.show_nf("wsarecvfrom", r, gle);
    let (family, port_set, length) = p.from(FROMLEN);
    check(format!("ms-wsarecvfrom-from family={family:#x} port={port_set} len={length}"));
    p.next("wsarecvfrom", u);

    p.two();
    p.fill();
    p.message();
    p.m.write_u32(N, DEAD).unwrap();
    let r = p.call("mswsock.dll", "WSARecvMsg", &[u, MSG, N, 0, 0]) as i32;
    let gle = if r != 0 { p.ws2("WSAGetLastError", &[]) } else { 0 };
    let (flags, namelen) = p.message_fields();
    let n = p.m.read_u32(N).unwrap();
    p.show("wsarecvmsg", r, gle, n, flags);
    let family = p.from(FROMLEN).0;
    check(format!("ms-wsarecvmsg-from family={family:#x} namelen={namelen}"));
    p.next("wsarecvmsg", u);
}

/// Overlapped WSARecv, ReadFile, WSARecvFrom and WSARecvMsg of `u`, and a
/// completion routine (`ms_overlapped`).
fn overlapped(p: &mut Probe) {
    let u = p.u;
    let ev = p.event_new();
    p.wsabuf(0, 2, BUF);
    // WSARecv: the datagram there, one to come, no hEvent, MSG_PEEK and
    // no room.
    for (label, event, flags, later, room) in [
        ("ov-wsarecv", ev, 0, false, 2),
        ("ov-wsarecv-later", ev, 0, true, 2),
        ("ov-wsarecv-noevent", 0, 0, false, 2),
        ("ov-wsarecv-peek", ev, MSG_PEEK, false, 2),
        ("ov-wsarecv-zero", ev, 0, false, 0),
    ] {
        if !later {
            p.two();
        }
        p.fill();
        let ov = p.ov(event);
        p.wsabuf(0, room, BUF);
        p.nf(flags);
        let (r, gle) = p.wsa("WSARecv", &[u, WSABUF, 1, N, FLAGS, ov, 0]);
        if later {
            p.two_later();
            p.ended();
        }
        p.wsabuf(0, 2, BUF);
        p.show_nf(label, r, gle);
        p.end(label, u);
        p.next(label, u);
    }
    for (label, event, later) in [("ov-readfile", ev, false), ("ov-readfile-later", ev, true), ("ov-readfile-noevent", 0, false)] {
        if !later {
            p.two();
        }
        p.fill();
        let ov = p.ov(event);
        p.m.write_u32(N, DEAD).unwrap();
        let before = p.k32("WaitForSingleObject", &[u, 0]);
        let (r, gle) = p.bool_call("ReadFile", &[u, BUF, 2, N, ov]);
        if label == "ov-readfile" {
            let after = p.k32("WaitForSingleObject", &[u, 0]);
            check(format!("ms-ov-readfile-wait before={before} after={after}"));
        }
        if later {
            p.two_later();
            p.ended();
        }
        let n = p.m.read_u32(N).unwrap();
        p.show(label, r, gle, n, 0);
        p.end(label, u);
        p.next(label, u);
    }

    p.two();
    p.fill();
    let ov = p.ov(ev);
    p.nf(0);
    p.m.write_bytes(FROM, &[0x77; 16]).unwrap();
    p.m.write_u32(FROMLEN, 16).unwrap();
    let (r, gle) = p.wsa("WSARecvFrom", &[u, WSABUF, 1, N, FLAGS, FROM, FROMLEN, ov, 0]);
    p.show_nf("ov-wsarecvfrom", r, gle);
    p.end("ov-wsarecvfrom", u);
    let (family, _, length) = p.from(FROMLEN);
    check(format!("ms-ov-wsarecvfrom-from family={family:#x} len={length}"));
    p.next("ov-wsarecvfrom", u);

    p.two();
    p.fill();
    let ov = p.ov(ev);
    p.message();
    p.m.write_u32(N, DEAD).unwrap();
    let r = p.call("mswsock.dll", "WSARecvMsg", &[u, MSG, N, ov, 0]) as i32;
    let gle = if r != 0 { p.ws2("WSAGetLastError", &[]) } else { 0 };
    let (flags, _) = p.message_fields();
    let n = p.m.read_u32(N).unwrap();
    p.show("ov-wsarecvmsg", r, gle, n, flags);
    p.end("ov-wsarecvmsg", u);
    let (flags, namelen) = p.message_fields();
    check(format!("ms-ov-wsarecvmsg-msg flags={flags:#x} namelen={namelen}"));
    p.next("ov-wsarecvmsg", u);

    // With a completion routine: run by an alertable wait.
    for (label, from, later) in [("ov-routine", false, false), ("ov-routine-from-later", true, true)] {
        if !later {
            p.two();
        }
        p.fill();
        let ov = p.ov(0);
        p.nf(0);
        let (r, gle) = if from { p.wsa("WSARecvFrom", &[u, WSABUF, 1, N, FLAGS, 0, 0, ov, ROUTINE]) } else { p.wsa("WSARecv", &[u, WSABUF, 1, N, FLAGS, ov, ROUTINE]) };
        if later {
            p.two_later();
            p.ended();
        }
        p.show_nf(label, r, gle);
        p.ended();
        crate::win32::io_routines::look(&p.ctx, &mut p.m);
        p.m.calls.clear();
        p.k32("SleepEx", &[500, 1]);
        let made = std::mem::take(&mut p.m.calls);
        let mine: Vec<_> = made.iter().filter(|(routine, _)| *routine == ROUTINE).collect();
        let arg = |i: usize| mine.first().and_then(|(_, args)| args.get(i).copied()).unwrap_or(0);
        let internal = p.internal();
        check(format!("ms-{label}-ran calls={} err={} bytes={} flags={:#x} internal={internal:#x}", mine.len(), arg(0), arg(1), arg(3)));
        p.next(label, u);
    }
}

/// WSARecv, WSARecvFrom and ReadFile of a socket bound to a completion
/// port, no hEvent (`ms_ports`).
fn ports(p: &mut Probe) {
    let (s, port) = p.udp(1);
    let iocp = p.k32("CreateIoCompletionPort", &[s, 0, 77, 0]);
    assert_ne!(iocp, 0);
    p.wsabuf(0, 2, BUF);
    for (label, kind) in [("port-wsarecv", 0), ("port-wsarecvfrom", 1), ("port-readfile", 2)] {
        p.arrive(s, port, &[b"hello", b"world"]);
        p.fill();
        let ov = p.ov(0);
        p.nf(0);
        let (r, gle) = match kind {
            0 => p.wsa("WSARecv", &[s, WSABUF, 1, N, FLAGS, ov, 0]),
            1 => p.wsa("WSARecvFrom", &[s, WSABUF, 1, N, FLAGS, 0, 0, ov, 0]),
            _ => {
                let (r, gle) = p.bool_call("ReadFile", &[s, BUF, 2, N, ov]);
                (if r != 0 { 0 } else { -1 }, gle)
            }
        };
        p.show_nf(label, r, gle);
        crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);
        p.m.write_u32(N2, DEAD).unwrap();
        p.m.write_ptr(KEY, 0).unwrap();
        p.m.write_ptr(GOT, 0).unwrap();
        let (r, gle) = p.bool_call("GetQueuedCompletionStatus", &[iocp, N2, KEY, GOT, 1000]);
        let (n, key, got) = (p.m.read_u32(N2).unwrap(), p.m.read_ptr(KEY).unwrap(), p.m.read_ptr(GOT).unwrap() as u32);
        let which = if got == ov { "same" } else if got != 0 { "other" } else { "none" };
        let internal = p.internal();
        check(format!("ms-{label}-port ret={r} gle={gle} n={n:#x} key={key} ov={which} internal={internal:#x}"));
        let (r, gle) = p.bool_call("GetQueuedCompletionStatus", &[iocp, N2, KEY, GOT, 0]);
        check(format!("ms-{label}-port2 ret={r} gle={gle}"));
        p.next(label, s);
    }
    p.ws2("closesocket", &[s]);
    p.k32("CloseHandle", &[iocp]);
}

/// ReadFile of a UDP socket made without overlapped I/O, with and without
/// an OVERLAPPED, and WSARecv with one (`ms_synchronous`, #1681).
fn synchronous(p: &mut Probe) {
    let (w, port) = p.udp(0);
    let ev = p.event_new();
    p.arrive(w, port, &[b"hello", b"world"]);
    p.fill();
    p.m.write_u32(N, DEAD).unwrap();
    let (r, gle) = p.bool_call("ReadFile", &[w, BUF, 2, N, 0]);
    let n = p.m.read_u32(N).unwrap();
    p.show("sync-readfile", r, gle, n, 0);
    p.next("sync-readfile", w);

    p.arrive(w, port, &[b"hello", b"world"]);
    p.fill();
    p.m.write_u32(N, DEAD).unwrap();
    let ov = p.ov(ev);
    let (r, gle) = p.bool_call("ReadFile", &[w, BUF, 2, N, ov]);
    let n = p.m.read_u32(N).unwrap();
    p.show("sync-readfile-ov", r, gle, n, 0);
    let set = p.k32("WaitForSingleObject", &[ev, 0]);
    let (internal, high) = (p.internal(), p.high());
    check(format!("ms-sync-readfile-ov-end event={set} internal={internal:#x} high={high}"));
    p.next("sync-readfile-ov", w);

    // WSARecv with an OVERLAPPED: it pends, its OVERLAPPED ended (#1681);
    // the socket's handle stays as it was (set: `dup1553`).
    p.arrive(w, port, &[b"hello", b"world"]);
    p.fill();
    p.nf(0);
    p.wsabuf(0, 2, BUF);
    let ov = p.ov(ev);
    let handle = p.k32("WaitForSingleObject", &[w, 0]);
    let (r, gle) = p.wsa("WSARecv", &[w, WSABUF, 1, N, FLAGS, ov, 0]);
    p.show_nf("sync-wsarecv-ov", r, gle);
    let set = p.k32("WaitForSingleObject", &[ev, 0]);
    let (internal, high) = (p.internal(), p.high());
    check(format!("ms-sync-wsarecv-ov-end event={set} internal={internal:#x} high={high}"));
    assert_eq!(p.k32("WaitForSingleObject", &[w, 0]), handle, "the handle as it was");
    p.next("sync-wsarecv-ov", w);
    p.ws2("closesocket", &[w]);
}

fn datagrams(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = Probe::new(x64);
    calls(&mut p);
    overlapped(&mut p);
    ports(&mut p);
    synchronous(&mut p);
}

/// recv and recvfrom (blocking and not, MSG_PEEK, no room, an empty
/// datagram), WSARecv (MSG_PARTIAL, two buffers), WSARecvFrom and
/// WSARecvMsg (MSG_TRUNC) of a datagram longer than the buffer: -1 and
/// WSAEMSGSIZE, its start in the buffer, the rest gone (kept by
/// MSG_PEEK), WSARecv's count the bytes put in; overlapped they pend even
/// when it is there and end STATUS_BUFFER_OVERFLOW: ERROR_MORE_DATA for
/// GetOverlappedResult and the port, WSAEMSGSIZE (the flags left) for
/// WSAGetOverlappedResult and the routine; ReadFile likewise, of a
/// synchronous socket ERROR_MORE_DATA at once.
#[test]
fn a_datagram_longer_than_the_buffer_fails_with_wsaemsgsize_as_on_windows_32() {
    datagrams(false);
}

#[test]
fn a_datagram_longer_than_the_buffer_fails_with_wsaemsgsize_as_on_windows_64() {
    datagrams(true);
}
