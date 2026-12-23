//! `bind1246.c rd1618`'s SO_LINGER and closesocket lines (#1649) replayed
//! in a 32-bit and a 64-bit process against what Windows printed
//! (`testdata/rd1618-windows.txt`): a guest pair of loopback sockets of
//! the same process, `s` connected and `a` accepted, as the probe's
//! `sd_pair`. What the loopback carries is waited for (FIONREAD, WSAPoll),
//! not slept for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::super::tests::outbound_sockets_permitted;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("testdata/rd1618-windows.txt");

const OUT: u32 = 0x6300;
const LEN: u32 = 0x6310;
const ADDRESS: u32 = 0x6500;
const FDS: u32 = 0x6800;
const BUF: u32 = 0x10000;
const TEXT: u32 = 0x7200;
const SOL_SOCKET: u32 = 0xFFFF;
const SO_LINGER: u32 = 0x0080;
const SO_DONTLINGER: u32 = !SO_LINGER;
const SO_RCVTIMEO: u32 = 0x1006;
const FIONREAD: u32 = 0x4004_667F;
const POLLRDNORM: u16 = 0x0100;
const POLLWRNORM: u16 = 0x0010;
const POLLERR: u16 = 0x0001;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
    }

    /// ret and gle as the probe prints them (gle 0 when it succeeded).
    fn ret_gle(&mut self, name: &str, args: &[u32]) -> (i32, u32) {
        let r = self.ws2(name, args) as i32;
        let gle = if r < 0 { self.ctx.shared.borrow().ext.get::<super::WinSockState>().last_error } else { 0 };
        (r, gle)
    }

    /// `line` is what Windows printed for its label.
    fn check(&self, line: String) {
        let label = line.split(' ').next().unwrap().to_owned();
        let windows = WINDOWS.lines().find(|l| l.split(' ').next() == Some(&label)).unwrap_or_else(|| panic!("{label}"));
        assert_eq!(line, windows, "{label} ({})", if self.x64 { "x64" } else { "x86" });
    }

    /// The probe's `sd_pair`: a listener, `s` connected to it, `a` accepted.
    fn pair(&mut self) -> (u32, u32, u32) {
        let l = self.ws2("socket", &[2, 1, 6]);
        self.m.write_bytes(ADDRESS, &[2, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(self.ws2("bind", &[l, ADDRESS, 16]), 0);
        assert_eq!(self.ws2("listen", &[l, 8]), 0);
        self.m.write_u32(LEN, 16).unwrap();
        assert_eq!(self.ws2("getsockname", &[l, ADDRESS, LEN]), 0);
        let s = self.ws2("socket", &[2, 1, 6]);
        assert_eq!(self.ws2("connect", &[s, ADDRESS, 16]), 0);
        let a = self.ws2("accept", &[l, 0, 0]);
        assert_ne!(a, u32::MAX);
        (l, s, a)
    }

    fn send(&mut self, s: u32, text: &str) -> (i32, u32) {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        self.ret_gle("send", &[s, TEXT, text.len() as u32, 0])
    }

    fn fionread(&mut self, s: u32) -> u32 {
        self.m.write_u32(OUT, 0).unwrap();
        assert_eq!(self.ws2("ioctlsocket", &[s, FIONREAD, OUT]), 0);
        self.m.read_u32(OUT).unwrap()
    }

    /// WSAPoll of `s` (POLLRDNORM | POLLWRNORM, no wait): revents.
    fn revents(&mut self, s: u32) -> u16 {
        let size = self.m.ptr_size();
        self.m.write_ptr(FDS, u64::from(s)).unwrap();
        self.m.write_bytes(FDS + size, &(POLLRDNORM | POLLWRNORM).to_le_bytes()).unwrap();
        self.ws2("WSAPoll", &[FDS, 1, 0]);
        let bytes = self.m.read_bytes(FDS + size + 2, 2).unwrap();
        u16::from_le_bytes([bytes[0], bytes[1]])
    }

    /// `done` asked until it holds, five seconds at most (the loopback
    /// carries things when it does).
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Probe) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(started.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// `s`'s data has come (`bytes` of it).
    fn arrived(&mut self, s: u32, bytes: u32) {
        self.until("data", |p| p.fionread(s) == bytes);
    }

    /// `a` has seen the end of its connection: a reset (`reset`) or a FIN.
    fn ended(&mut self, a: u32, reset: bool) {
        self.until("the end", |p| {
            let revents = p.revents(a);
            if reset { revents & POLLERR != 0 } else { revents & 0x2 != 0 }
        });
    }

    /// The probe's `rd_linger`.
    fn linger(&mut self, label: &str, s: u32) {
        self.m.write_u32(OUT, 0x7777_7777).unwrap();
        self.m.write_u32(LEN, 4).unwrap();
        let (r, gle) = self.ret_gle("getsockopt", &[s, SOL_SOCKET, SO_LINGER, OUT, LEN]);
        let (l, len) = (self.m.read_u32(OUT).unwrap(), self.m.read_u32(LEN).unwrap());
        self.m.write_u32(OUT + 8, 7).unwrap();
        self.m.write_u32(LEN + 4, 4).unwrap();
        let r2 = self.ws2("getsockopt", &[s, SOL_SOCKET, SO_DONTLINGER, OUT + 8, LEN + 4]) as i32;
        let (dont, dlen) = (self.m.read_u32(OUT + 8).unwrap(), self.m.read_u32(LEN + 4).unwrap());
        self.check(format!("ev-rd-{label} ret={r} gle={gle} onoff={} linger={} len={len} dont-ret={r2} dont={dont} dont-len={dlen}", l & 0xffff, l >> 16));
    }

    fn set_linger(&mut self, s: u32, on: u16, seconds: u16, length: u32) -> (i32, u32) {
        self.m.write_bytes(OUT, &[on.to_le_bytes(), seconds.to_le_bytes()].concat()).unwrap();
        self.ret_gle("setsockopt", &[s, SOL_SOCKET, SO_LINGER, OUT, length])
    }

    fn set_dontlinger(&mut self, s: u32, value: u32) -> (i32, u32) {
        self.m.write_u32(OUT, value).unwrap();
        self.ret_gle("setsockopt", &[s, SOL_SOCKET, SO_DONTLINGER, OUT, 4])
    }

    /// The probe's `rd_peer`: each recv of `a` until the end or an error,
    /// four at most, SO_RCVTIMEO 1 s.
    fn peer(&mut self, label: &str, a: u32) {
        self.m.write_u32(OUT, 1000).unwrap();
        self.ws2("setsockopt", &[a, SOL_SOCKET, SO_RCVTIMEO, OUT, 4]);
        let mut reads = Vec::new();
        for _ in 0..4 {
            let (r, gle) = self.ret_gle("recv", &[a, BUF, 256, 0]);
            if r > 0 {
                let data = self.m.read_bytes(BUF, r as usize).unwrap();
                reads.push(format!("{r}:{}", String::from_utf8_lossy(&data)));
            } else {
                reads.push(format!("{r}:{gle}"));
            }
            if r <= 0 {
                break;
            }
        }
        self.check(format!("ev-rd-{label} reads={}", reads.join(",")));
    }

    fn close(&mut self, label: &str, s: u32) {
        let (r, gle) = self.ret_gle("closesocket", &[s]);
        self.check(format!("ev-rd-{label} ret={r} gle={gle}"));
    }

    fn close_all(&mut self, sockets: &[u32]) {
        for &s in sockets {
            self.ws2("closesocket", &[s]);
        }
    }
}

/// SO_LINGER and SO_DONTLINGER as Windows reads and sets them: {0, 0} and
/// TRUE at first, each the other's inverse, a short SO_LINGER WSAEFAULT.
#[test]
fn so_linger_and_so_dontlinger_read_and_set_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let x = p.ws2("socket", &[2, 1, 6]);
        p.linger("default", x);
        let (r, gle) = p.set_linger(x, 1, 0, 2);
        p.check(format!("ev-rd-linger-short ret={r} gle={gle}"));
        p.ws2("closesocket", &[x]);
        let (l, s, a) = p.pair();
        p.linger("pair-default", s);
        let (r, gle) = p.set_linger(s, 1, 0, 4);
        p.check(format!("ev-rd-linger0-set ret={r} gle={gle}"));
        p.linger("linger0-get", s);
        let (r, gle) = p.set_dontlinger(s, 1);
        p.check(format!("ev-rd-dont1-set ret={r} gle={gle}"));
        p.linger("dont1-get", s);
        let (r, gle) = p.set_dontlinger(s, 0);
        p.check(format!("ev-rd-dont0-set ret={r} gle={gle}"));
        p.linger("dont0-get", s);
        p.set_linger(s, 1, 1, 4);
        p.linger("linger1-get", s);
        p.close_all(&[s, a, l]);
    }
}

/// closesocket with SO_LINGER on ({1, 0}, {1, 1}, SO_DONTLINGER FALSE)
/// resets the connection: the peer reads none of what had come, its recv
/// and send WSAECONNRESET, WSAPoll POLLHUP|POLLERR|POLLWRNORM. Off again
/// (SO_DONTLINGER TRUE): the data and the end.
#[test]
fn closesocket_with_so_linger_on_resets_the_connection_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (l, s, a) = p.pair();
        p.set_linger(s, 1, 0, 4);
        p.send(s, "abcd");
        p.arrived(a, 4);
        p.close("linger0-close", s);
        p.ended(a, true);
        let r = p.revents(a);
        p.check(format!("ev-rd-linger0-poll ret=1 gle=0 revents={r:#x} waited=0"));
        p.peer("linger0-peer", a);
        let (r, gle) = p.send(a, "y");
        p.check(format!("ev-rd-linger0-peer-send ret={r} gle={gle}"));
        p.close_all(&[a, l]);

        let (l, s, a) = p.pair();
        p.set_dontlinger(s, 0);
        p.send(s, "efgh");
        p.arrived(a, 4);
        p.ws2("closesocket", &[s]);
        p.ended(a, true);
        p.peer("dont0-peer", a);
        p.close_all(&[a, l]);

        let (l, s, a) = p.pair();
        p.set_linger(s, 1, 0, 4);
        p.set_dontlinger(s, 1);
        p.send(s, "ijkl");
        p.arrived(a, 4);
        p.ws2("closesocket", &[s]);
        p.ended(a, false);
        p.peer("dont1-peer", a);
        p.close_all(&[a, l]);

        let (l, s, a) = p.pair();
        p.set_linger(s, 1, 1, 4);
        p.send(s, "mnop");
        p.arrived(a, 4);
        p.close("linger1-close", s);
        p.ended(a, true);
        p.peer("linger1-peer", a);
        p.close_all(&[a, l]);
    }
}

/// closesocket with data received and not read resets the connection
/// (no SO_LINGER); read first, the peer gets the end. Shut for sending
/// first, SO_LINGER {1, 0} resets nothing: the peer reads the data and the
/// end.
#[test]
fn closesocket_with_data_unread_resets_the_connection_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (l, s, a) = p.pair();
        p.send(a, "wxyz");
        p.arrived(s, 4);
        p.close("unread-close", s);
        p.ended(a, true);
        let r = p.revents(a);
        p.check(format!("ev-rd-unread-poll ret=1 gle=0 revents={r:#x} waited=0"));
        p.peer("unread-peer", a);
        let (r, gle) = p.send(a, "y");
        p.check(format!("ev-rd-unread-peer-send ret={r} gle={gle}"));
        p.close_all(&[a, l]);

        let (l, s, a) = p.pair();
        p.send(a, "wxyz");
        p.arrived(s, 4);
        let (r, _) = p.ret_gle("recv", &[s, BUF, 64, 0]);
        let data = p.m.read_bytes(BUF, r as usize).unwrap();
        p.check(format!("ev-rd-read-first-recv ret={r} gle=0 data={}", String::from_utf8_lossy(&data)));
        p.ws2("closesocket", &[s]);
        p.ended(a, false);
        p.peer("read-first-peer", a);
        p.close_all(&[a, l]);

        let (l, s, a) = p.pair();
        p.send(s, "qrst");
        assert_eq!(p.ws2("shutdown", &[s, 1]), 0);
        p.arrived(a, 4);
        p.set_linger(s, 1, 0, 4);
        p.ws2("closesocket", &[s]);
        p.ended(a, false);
        p.peer("shut-linger0-peer", a);
        p.close_all(&[a, l]);
    }
}
