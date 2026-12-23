//! `bind1246.c ev1594` replayed in a 32-bit and a 64-bit process, line for
//! line against what Windows printed (the `ev-` lines of
//! `bind1246-windows.txt`, a 32-bit process's WSAPOLLFD in
//! `testdata/ev1594-x86-windows.txt`): WSAEventSelect and
//! WSAEnumNetworkEvents, WSAAsyncSelect's messages as data comes (#1595),
//! WSAPoll (#1594), a socket's copy (#1553) and a socket another process
//! has (#1551). The socket's peer is a host socket of a loopback pair;
//! the leaf's poll runs as a program's calls and waits run it.
//!
//! Where the host's sockets cannot say what Windows said (a peer's close
//! behind unread data, a second datagram behind an unread one; a host
//! connect that ends in the call: the test's, not the kernel's), the line
//! OTW prints is pinned beside Windows' (`differs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use super::super::tests::outbound_sockets_permitted;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, ApiContext, GuestMemory, ImportName, LaunchOptions};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/bind1246-windows.txt");
const WINDOWS_X86: &str = include_str!("testdata/ev1594-x86-windows.txt");

const OUT: u32 = 0x6300;
const NE: u32 = 0x6400;
const ADDRESS: u32 = 0x6500;
const FDS: u32 = 0x6800;
const BUF: u32 = 0x10000;
const TEXT: u32 = 0x7200;
const WINDOW: u32 = 0x1_0040;
const EV_MSG: u32 = 0x400 + 20;
const FIONBIO: u32 = 0x8004_667E;

const FD_READ: u32 = 0x01;
const FD_WRITE: u32 = 0x02;
const FD_ACCEPT: u32 = 0x08;
const FD_CONNECT: u32 = 0x10;
const FD_CLOSE: u32 = 0x20;
const POLLRDNORM: u32 = 0x0100;
const POLLRDBAND: u32 = 0x0200;
const POLLPRI: u32 = 0x0400;
const POLLWRNORM: u32 = 0x0010;
const POLLWRBAND: u32 = 0x0020;
const POLLERR: u32 = 0x0001;
const POLLHUP: u32 = 0x0002;
const POLLIN: u32 = POLLRDNORM | POLLRDBAND;

/// What Windows printed for `label` in a process of this kind.
fn windows(x64: bool, label: &str) -> &'static str {
    let prefix = format!("{label} ");
    let find = |text: &'static str| text.lines().find(|line| line.starts_with(&prefix));
    (if x64 { None } else { find(WINDOWS_X86) }).or_else(|| find(WINDOWS)).unwrap_or_else(|| panic!("{label}"))
}

fn label_of(line: &str) -> String {
    line.split(' ').next().unwrap().to_owned()
}

/// A process: its state and memory, and the probe's event (`g_ev`).
struct Probe {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    listener: TcpListener,
    ev: u32,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self::started(ctx, x64)
    }

    fn started(ctx: ApiContext, x64: bool) -> Self {
        let mut p = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, listener: TcpListener::bind("127.0.0.1:0").unwrap(), ev: 0 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p.ev = p.ws2("WSACreateEvent", &[]);
        p
    }

    /// `line` is what Windows printed for its label.
    fn check(&self, line: String) {
        let label = label_of(&line);
        assert_eq!(line, windows(self.x64, &label), "{label} ({})", if self.x64 { "x64" } else { "x86" });
    }

    /// `line` is `otw`, what OTW prints where Windows printed `windows_line`
    /// (the module's comment says why): both pinned.
    fn differs(&self, line: String, otw: &str, windows_line: &str) {
        let label = label_of(&line);
        assert_eq!(windows(self.x64, &label), windows_line, "{label}: Windows' line");
        assert_eq!(line, otw, "{label} ({})", if self.x64 { "x64" } else { "x86" });
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn wsa_error(&self) -> u32 {
        self.ctx.shared.borrow().ext.get::<super::WinSockState>().last_error
    }

    /// ret and gle as the probe prints them (gle 0 when it succeeded).
    fn ret_gle(&mut self, name: &str, args: &[u32]) -> (i32, u32) {
        let r = self.ws2(name, args) as i32;
        (r, if r < 0 { self.wsa_error() } else { 0 })
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn signalled(&mut self, event: u32) -> u64 {
        self.k32("WaitForSingleObject", &[u64::from(event), 0])
    }

    /// What a moment of a program's calls does: the leaf's poll after the
    /// host's loopback has carried what was sent.
    fn settle(&mut self) {
        std::thread::sleep(Duration::from_millis(30));
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
    }

    fn address(&mut self, port: u16) {
        let mut address = vec![2, 0];
        address.extend(port.to_be_bytes());
        address.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &address).unwrap();
    }

    fn port_at(&mut self, at: u32) -> u16 {
        u16::from_be_bytes(self.m.read_bytes(at + 2, 2).unwrap().try_into().unwrap())
    }

    /// A guest socket connected to the probe's listener, and its peer.
    fn pair(&mut self) -> (u32, TcpStream) {
        let a = self.ws2("socket", &[2, 1, 6]);
        let port = self.listener.local_addr().unwrap().port();
        self.address(port);
        assert_eq!(self.ws2("connect", &[a, ADDRESS, 16]), 0);
        let (c, _) = self.listener.accept().unwrap();
        (a, c)
    }

    /// A guest listener on loopback and its port.
    fn listening(&mut self) -> (u32, u16) {
        let l = self.ws2("socket", &[2, 1, 6]);
        self.address(0);
        assert_eq!(self.ws2("bind", &[l, ADDRESS, 16]), 0);
        assert_eq!(self.ws2("listen", &[l, 8]), 0);
        self.m.write_u32(OUT, 16).unwrap();
        assert_eq!(self.ws2("getsockname", &[l, ADDRESS, OUT]), 0);
        let port = self.port_at(ADDRESS);
        (l, port)
    }

    /// A guest UDP socket bound on loopback and its port.
    fn udp(&mut self) -> (u32, u16) {
        let u = self.ws2("socket", &[2, 2, 17]);
        self.address(0);
        assert_eq!(self.ws2("bind", &[u, ADDRESS, 16]), 0);
        self.m.write_u32(OUT, 16).unwrap();
        assert_eq!(self.ws2("getsockname", &[u, ADDRESS, OUT]), 0);
        let port = self.port_at(ADDRESS);
        (u, port)
    }

    /// DuplicateHandle in the process: the copy.
    fn copy(&mut self, s: u32) -> u32 {
        let me = if self.x64 { u64::MAX } else { u64::from(u32::MAX) };
        let _ = self.m.write_ptr(OUT + 8, 0);
        assert_eq!(self.k32("DuplicateHandle", &[me, u64::from(s), me, u64::from(OUT + 8), 0, 0, 2]), 1);
        self.m.read_ptr(OUT + 8).unwrap() as u32
    }

    fn recv(&mut self, s: u32, length: u32) -> i32 {
        self.ws2("recv", &[s, BUF, length, 0]) as i32
    }

    fn sendto(&mut self, s: u32, text: &str, port: u16) {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        self.address(port);
        assert_eq!(self.ws2("sendto", &[s, TEXT, text.len() as u32, 0, ADDRESS, 16]), text.len() as u32);
    }

    /// The probe's `ev_enum`.
    fn enumerate(&mut self, label: &str, s: u32, event: u32) {
        let before = self.signalled(self.ev);
        self.m.write_bytes(NE, &[0xcc; 44]).unwrap();
        let (r, gle) = self.ret_gle("WSAEnumNetworkEvents", &[s, event, NE]);
        let events = if r == 0 { self.m.read_u32(NE).unwrap() } else { 0 };
        let (mut errs, mut zero, mut untouched) = (Vec::new(), 0, 0);
        for i in 0..10 {
            let code = self.m.read_u32(NE + 4 + 4 * i).unwrap();
            if events & (1 << i) != 0 {
                errs.push(format!("{i}:{code}"));
            } else if code == 0 {
                zero += 1;
            } else if code == 0xcccc_cccc {
                untouched += 1;
            }
        }
        let others = if r != 0 { "-" } else if untouched == 0 { "zero" } else if zero == 0 { "untouched" } else { "mixed" };
        let after = self.signalled(self.ev);
        self.check(format!("ev-{label} before={before} ret={r} gle={gle} events={events:#x} errs={} others={others} after={after}", errs.join(",")));
    }

    /// WSAEnumNetworkEvents' lNetworkEvents alone.
    fn enumerated(&mut self, s: u32, event: u32) -> u32 {
        self.m.write_bytes(NE, &[0xcc; 44]).unwrap();
        assert_eq!(self.ws2("WSAEnumNetworkEvents", &[s, event, NE]), 0);
        self.m.read_u32(NE).unwrap()
    }

    fn fionbio(&mut self, label: &str, s: u32) {
        self.m.write_u32(OUT, 0).unwrap();
        let (r, gle) = self.ret_gle("ioctlsocket", &[s, FIONBIO, OUT]);
        self.check(format!("ev-{label} ret={r} gle={gle}"));
    }

    /// The probe's `ev_msgs`, as text: "got=N msgs=...".
    fn messages(&mut self, s: u32) -> Vec<String> {
        self.settle();
        let posted: Vec<_> = self.ctx.shared.borrow_mut().gui.posted.drain(..).filter(|m| m.message == EV_MSG).collect();
        posted.iter().take(6).map(|m| format!("{:#x}:{}:{}", m.lparam & 0xffff, m.lparam >> 16, if m.wparam == s { "s" } else { "o" })).collect()
    }

    fn msgs_line(label: &str, messages: &[String]) -> String {
        format!("ev-{label} got={} msgs={}", messages.len(), messages.join(","))
    }

    fn msgs(&mut self, label: &str, s: u32) {
        let messages = self.messages(s);
        self.check(Self::msgs_line(label, &messages));
    }

    /// Two of the probe's `ev_msgs` together: Windows posts a moment
    /// after, OTW in the call, so a message may be in either.
    fn msgs_together(&mut self, first: &str, second: &str, s: u32, between: impl FnOnce(&mut Probe)) {
        let mut got = self.messages(s);
        between(self);
        got.extend(self.messages(s));
        let windows_msgs = |label: &str| windows(self.x64, &format!("ev-{label}")).split("msgs=").nth(1).unwrap().split(',').filter(|m| !m.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        let mut expected = windows_msgs(first);
        expected.extend(windows_msgs(second));
        assert_eq!(got, expected, "{first} and {second} ({})", self.x64);
    }

    /// The probe's `ev_poll` of `fds` (socket, events): its line.
    fn poll_line(&mut self, label: &str, fds: &[(u64, u32)], timeout: i32) -> String {
        let size = self.m.ptr_size();
        for (i, &(fd, events)) in fds.iter().enumerate() {
            let at = FDS + i as u32 * 2 * size;
            self.m.write_ptr(at, fd).unwrap();
            self.m.write_bytes(at + size, &(events as u16).to_le_bytes()).unwrap();
            self.m.write_bytes(at + size + 2, &0x7777u16.to_le_bytes()).unwrap();
        }
        let started = Instant::now();
        let (r, gle) = self.ret_gle("WSAPoll", &[FDS, fds.len() as u32, timeout as u32]);
        let took = started.elapsed().as_millis();
        let revents: Vec<String> = (0..fds.len() as u32)
            .map(|i| {
                let bytes = self.m.read_bytes(FDS + i * 2 * size + size + 2, 2).unwrap();
                format!("{:#x}", u16::from_le_bytes([bytes[0], bytes[1]]))
            })
            .collect();
        format!("ev-{label} ret={r} gle={gle} revents={} waited={}", revents.join(","), if took >= 1500 { 2 } else { u8::from(took >= 150) })
    }

    fn poll(&mut self, label: &str, s: u32, events: u32, timeout: i32) {
        let line = self.poll_line(label, &[(u64::from(s), events)], timeout);
        self.check(line);
    }

    fn invalid(&self) -> u64 {
        if self.x64 { u64::MAX } else { u64::from(u32::MAX) }
    }
}

fn send(c: &mut TcpStream, text: &str) {
    c.write_all(text.as_bytes()).unwrap();
}

/// The host peer resets the connection: closed with a byte of the guest's
/// it never read, as SO_LINGER 0 does.
fn reset(p: &mut Probe, a: u32, c: TcpStream) {
    p.m.write_bytes(TEXT, b"x").unwrap();
    assert_eq!(p.ws2("send", &[a, TEXT, 1, 0]), 1);
    std::thread::sleep(Duration::from_millis(20));
    drop(c);
    std::thread::sleep(Duration::from_millis(20));
}

/// `text` sent to the peer 200 ms from now.
fn later(c: &TcpStream, text: &'static str) -> std::thread::JoinHandle<()> {
    let mut c = c.try_clone().unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c.write_all(text.as_bytes()).unwrap();
    })
}

/// A loopback port nothing listens on.
fn refused_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// WSAEventSelect of a connected socket: FD_WRITE at once, FD_READ as data
/// comes (again for new data), re-recorded by a recv that leaves data;
/// non-blocking, FIONBIO refused until selected off; WSAEnumNetworkEvents
/// resets the event it is given only; a wait ends as data comes.
#[test]
fn wsaeventselect_records_a_streams_events_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.ev;
        let e2 = p.ws2("WSACreateEvent", &[]);
        let (a, mut c) = p.pair();
        let r = p.ws2("WSAEventSelect", &[a, ev, FD_READ | FD_WRITE | FD_CLOSE]);
        let signalled = p.signalled(ev);
        p.check(format!("ev-sel ret={r} gle=0 signalled={signalled}"));
        p.enumerate("sel-enum", a, ev);
        p.enumerate("sel-enum-again", a, ev);
        send(&mut c, "ab");
        p.settle();
        let signalled = p.signalled(ev);
        p.check(format!("ev-data signalled={signalled}"));
        p.enumerate("data-enum", a, ev);
        send(&mut c, "cd");
        p.settle();
        p.enumerate("more-data-enum", a, ev);
        let r = p.recv(a, 2);
        let signalled = p.signalled(ev);
        p.check(format!("ev-recv-part ret={r} signalled={signalled}"));
        p.enumerate("recv-part-enum", a, ev);
        let r = p.recv(a, 64);
        let signalled = p.signalled(ev);
        p.check(format!("ev-recv-rest ret={r} signalled={signalled}"));
        p.enumerate("recv-rest-enum", a, ev);
        let (r, gle) = p.ret_gle("recv", &[a, BUF, 64, 0]);
        p.check(format!("ev-recv-empty ret={r} gle={gle}"));
        p.fionbio("fionbio", a);
        send(&mut c, "gh");
        p.settle();
        p.enumerate("enum-null", a, 0);
        let signalled = p.signalled(ev);
        p.check(format!("ev-enum-null-left signalled={signalled}"));
        p.k32("ResetEvent", &[u64::from(ev)]);
        p.recv(a, 64);
        send(&mut c, "ij");
        p.settle();
        p.k32("SetEvent", &[u64::from(e2)]);
        p.enumerate("enum-other", a, e2);
        let signalled = p.signalled(e2);
        p.check(format!("ev-enum-other-e2 signalled={signalled}"));
        p.k32("ResetEvent", &[u64::from(ev)]);
        p.recv(a, 64);
        // A wait for data another thread sends.
        let started = Instant::now();
        let t = later(&c, "zz");
        p.m.write_u32(OUT, ev).unwrap();
        let w = p.ws2("WSAWaitForMultipleEvents", &[1, OUT, 0, 3000, 0]);
        p.check(format!("ev-wait-later w={w} waited={}", u8::from(started.elapsed() >= Duration::from_millis(150))));
        t.join().unwrap();
        p.enumerate("wait-later-enum", a, ev);
        p.recv(a, 64);
        let (r, gle) = p.ret_gle("WSAEventSelect", &[a, ev, 0]);
        p.check(format!("ev-off-event ret={r} gle={gle}"));
        p.fionbio("off-event-fionbio", a);
        p.ws2("WSAEventSelect", &[a, ev, FD_READ]);
        let (r, gle) = p.ret_gle("WSAEventSelect", &[a, 0, 0]);
        p.check(format!("ev-off ret={r} gle={gle}"));
        p.fionbio("off-fionbio", a);
    }
}

/// The peer's close (seen once its data is read: `differs`) and reset;
/// data there before the selection, selected again.
#[test]
fn wsaeventselect_records_a_close_and_a_reset_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.ev;
        let (a, mut c) = p.pair();
        p.ws2("WSAEventSelect", &[a, ev, FD_READ | FD_CLOSE]);
        p.enumerate("close-pre", a, ev);
        send(&mut c, "kl");
        drop(c);
        p.settle();
        // The host's socket shows the data, not the FIN behind it.
        p.k32("ResetEvent", &[u64::from(ev)]);
        p.m.write_bytes(NE, &[0xcc; 44]).unwrap();
        p.ws2("WSAEnumNetworkEvents", &[a, ev, NE]);
        let line = format!("ev-close-data-enum events={:#x}", p.m.read_u32(NE).unwrap());
        p.differs(line, "ev-close-data-enum events=0x1", "ev-close-data-enum before=0 ret=0 gle=0 events=0x21 errs=0:0,5:0 others=untouched after=258");
        let r = p.recv(a, 64);
        p.check(format!("ev-close-recv ret={r}"));
        p.m.write_bytes(NE, &[0xcc; 44]).unwrap();
        p.ws2("WSAEnumNetworkEvents", &[a, ev, NE]);
        let line = format!("ev-close-after-recv events={:#x} close={}", p.m.read_u32(NE).unwrap(), p.m.read_u32(NE + 4 + 20).unwrap());
        p.differs(line, "ev-close-after-recv events=0x20 close=0", "ev-close-after-recv before=258 ret=0 gle=0 events=0x0 errs= others=untouched after=258");
        let (r, gle) = p.ret_gle("recv", &[a, BUF, 64, 0]);
        p.check(format!("ev-close-recv-eof ret={r} gle={gle}"));
        p.enumerate("close-after-eof", a, ev);
        p.ws2("WSAEventSelect", &[a, ev, FD_READ | FD_CLOSE]);
        p.enumerate("close-reselect", a, ev);
        p.ws2("closesocket", &[a]);

        let (a, c) = p.pair();
        p.k32("ResetEvent", &[u64::from(ev)]);
        p.ws2("WSAEventSelect", &[a, ev, FD_READ | FD_CLOSE]);
        reset(&mut p, a, c);
        p.settle();
        p.enumerate("reset-enum", a, ev);
        let (r, gle) = p.ret_gle("recv", &[a, BUF, 64, 0]);
        p.check(format!("ev-reset-recv ret={r} gle={gle}"));
        p.enumerate("reset-after", a, ev);
        p.ws2("closesocket", &[a]);

        let (a, mut c) = p.pair();
        send(&mut c, "mn");
        std::thread::sleep(Duration::from_millis(30));
        p.k32("ResetEvent", &[u64::from(ev)]);
        let r = p.ws2("WSAEventSelect", &[a, ev, FD_READ]);
        let signalled = p.signalled(ev);
        p.check(format!("ev-before ret={r} signalled={signalled}"));
        p.enumerate("before-enum", a, ev);
        p.ws2("WSAEventSelect", &[a, ev, FD_READ]);
        p.enumerate("before-reselect", a, ev);
        drop(c);
        std::thread::sleep(Duration::from_millis(30));
        // (Windows records FD_CLOSE as the FIN comes; the host's socket
        // says it once the data before it is read: read first here.)
        p.recv(a, 64);
        p.ws2("WSAEventSelect", &[a, ev, FD_READ | FD_CLOSE]);
        p.enumerate("before-close-select", a, ev);
        p.ws2("closesocket", &[a]);
    }
}

/// A listener's FD_ACCEPT, again for a second connection and after accept;
/// the accepted socket selected as the listener (FD_WRITE, FIONBIO refused,
/// its data).
#[test]
fn wsaeventselect_of_a_listener_selects_what_it_accepts_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.ev;
        let (l, port) = p.listening();
        // (The probe's event was left set by the part before: neither a
        // listener's selection nor a closesocket sets it, `ev-listener-select`,
        // `ev-closed-selected`.)
        p.k32("SetEvent", &[u64::from(ev)]);
        p.ws2("WSAEventSelect", &[l, ev, FD_ACCEPT | FD_READ | FD_WRITE | FD_CLOSE]);
        p.enumerate("accept-pre", l, ev);
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        p.settle();
        p.enumerate("accept-enum", l, ev);
        let x = TcpStream::connect(("127.0.0.1", port)).unwrap();
        p.settle();
        p.enumerate("accept-second", l, ev);
        let s = p.ws2("accept", &[l, 0, 0]);
        let signalled = p.signalled(ev);
        p.check(format!("ev-accepted valid={} signalled={signalled}", u8::from(s != u32::MAX)));
        p.enumerate("accept-again", l, ev);
        p.enumerate("accepted-enum", s, ev);
        p.fionbio("accepted-fionbio", s);
        p.k32("ResetEvent", &[u64::from(ev)]);
        send(&mut c, "op");
        p.settle();
        let signalled = p.signalled(ev);
        p.check(format!("ev-accepted-data signalled={signalled}"));
        p.enumerate("accepted-data-enum", s, 0);
        drop(x);
    }
}

/// FD_CONNECT and FD_WRITE as a connect ends; FD_WRITE again once a send
/// that would block has room; a refused connect's FD_CONNECT.
#[test]
fn wsaeventselect_records_connects_and_room_to_send_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.ev;
        let s = p.ws2("socket", &[2, 1, 6]);
        p.ws2("WSAEventSelect", &[s, ev, FD_CONNECT | FD_WRITE | FD_READ | FD_CLOSE]);
        p.enumerate("connect-pre", s, ev);
        let port = p.listener.local_addr().unwrap().port();
        p.address(port);
        let (r, gle) = p.ret_gle("connect", &[s, ADDRESS, 16]);
        // (The test's host connects in the call; the kernel's pend.)
        p.differs(format!("ev-connect ret={r} gle={gle}"), "ev-connect ret=0 gle=0", "ev-connect ret=-1 gle=10035");
        let w = p.k32("WaitForSingleObject", &[u64::from(ev), 2000]);
        p.check(format!("ev-connect-wait w={w}"));
        let (mut a, _) = p.listener.accept().unwrap();
        p.enumerate("connect-enum", s, ev);
        p.m.write_bytes(BUF, &[0; 65536]).unwrap();
        let (mut sent, mut blocked) = (0u64, 0);
        // (Until what the sends took stays kept a moment: a host's buffers
        // may grow meanwhile; a room that came is enumerated away.)
        for _ in 0..64 {
            for _ in 0..4096 {
                let (r, gle) = p.ret_gle("send", &[s, BUF, 65536, 0]);
                if r < 0 {
                    blocked = gle;
                    break;
                }
                sent += r as u64;
            }
            // (Kept after a quiet moment: the host's buffers have stopped
            // growing, Linux' and macOS' loopback both grow them.)
            p.settle();
            std::thread::sleep(Duration::from_millis(200));
            p.settle();
            let kept = p.ctx.shared.borrow().ext.get::<super::WinSockState>().sockets.get(&s).is_some_and(|entry| entry.unsent.waiting());
            if kept {
                break;
            }
            p.enumerated(s, ev);
        }
        p.check(format!("ev-full gle={blocked}"));
        // FD_WRITE once what the sends took has gone, the peer having read
        // (#1620).
        p.settle();
        p.enumerate("full-enum", s, ev);
        // (What the sends took goes as the process's polls run.)
        a.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        let (mut got, mut buffer, started) = (0u64, vec![0; 65536], Instant::now());
        while got < sent && started.elapsed() < Duration::from_secs(10) {
            match a.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => got += n as u64,
                Err(_) => p.settle(),
            }
        }
        p.check(format!("ev-drained all={}", u8::from(got == sent)));
        p.settle();
        p.enumerate("drained-enum", s, ev);

        let s = p.ws2("socket", &[2, 1, 6]);
        p.k32("ResetEvent", &[u64::from(ev)]);
        p.ws2("WSAEventSelect", &[s, ev, FD_CONNECT | FD_WRITE | FD_READ | FD_CLOSE]);
        p.address(refused_port());
        let (r, gle) = p.ret_gle("connect", &[s, ADDRESS, 16]);
        let w = p.k32("WaitForSingleObject", &[u64::from(ev), 5000]);
        p.check(format!("ev-refused ret={r} gle={gle} w={w}"));
        p.enumerate("refused-enum", s, ev);
    }
}

/// UDP's FD_WRITE and FD_READ (a second datagram behind an unread one:
/// `differs`); a selection through a socket's copy is the socket's, FIONBIO
/// refused through the handle it was asked with only (#1553).
#[test]
fn wsaeventselect_of_udp_and_of_a_copy_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.ev;
        let (u, port) = p.udp();
        let v = p.ws2("socket", &[2, 2, 17]);
        p.ws2("WSAEventSelect", &[u, ev, FD_READ | FD_WRITE]);
        p.enumerate("udp-pre", u, ev);
        p.sendto(v, "qr", port);
        p.settle();
        p.enumerate("udp-enum", u, ev);
        p.sendto(v, "st", port);
        p.settle();
        p.m.write_bytes(NE, &[0xcc; 44]).unwrap();
        p.ws2("WSAEnumNetworkEvents", &[u, ev, NE]);
        let line = format!("ev-udp-more events={:#x}", p.m.read_u32(NE).unwrap());
        p.differs(line, "ev-udp-more events=0x0", "ev-udp-more before=0 ret=0 gle=0 events=0x1 errs=0:0 others=untouched after=258");
        p.ws2("recvfrom", &[u, BUF, 64, 0, 0, 0]);
        p.enumerate("udp-recv-part", u, ev);

        let (a, mut c) = p.pair();
        let d = p.copy(a);
        p.k32("ResetEvent", &[u64::from(ev)]);
        let r = p.ws2("WSAEventSelect", &[d, ev, FD_READ]);
        send(&mut c, "uv");
        p.settle();
        let signalled = p.signalled(ev);
        p.check(format!("ev-copy ret={r} signalled={signalled}"));
        p.enumerate("copy-enum-original", a, ev);
        p.recv(a, 1);
        p.enumerate("copy-enum-copy", d, ev);
        p.fionbio("copy-fionbio-original", a);
    }
}

/// WSAAsyncSelect posts FD_READ as data comes, once until a receive, again
/// after a receive that leaves data (#1595); WSAEventSelect replaces it and
/// back; FD_CLOSE of a close and of a reset; a listener's FD_ACCEPT and
/// the accepted socket's messages.
#[test]
fn wsaasyncselect_posts_as_data_and_connections_come_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.ev;
        let (a, mut c) = p.pair();
        let r = p.ws2("WSAAsyncSelect", &[a, WINDOW, EV_MSG, FD_READ | FD_WRITE | FD_CLOSE]);
        p.check(format!("ev-async ret={r}"));
        p.msgs_together("async-start", "async-data", a, |p| {
            let _ = p;
            send(&mut c, "uv");
        });
        send(&mut c, "wx");
        p.msgs("async-more", a);
        p.recv(a, 1);
        p.msgs_together("async-recv-part", "async-recv-rest", a, |p| {
            p.recv(a, 64);
        });
        p.fionbio("async-fionbio", a);
        p.k32("ResetEvent", &[u64::from(ev)]);
        let r = p.ws2("WSAEventSelect", &[a, ev, FD_READ]);
        p.check(format!("ev-async-then-event ret={r}"));
        send(&mut c, "yz");
        p.msgs("async-then-event-msgs", a);
        let signalled = p.signalled(ev);
        p.check(format!("ev-async-then-event-signalled signalled={signalled}"));
        p.recv(a, 64);
        p.k32("ResetEvent", &[u64::from(ev)]);
        let r = p.ws2("WSAAsyncSelect", &[a, WINDOW, EV_MSG, FD_READ | FD_CLOSE]);
        p.check(format!("ev-event-then-async ret={r}"));
        send(&mut c, "01");
        p.msgs("event-then-async-msgs", a);
        let signalled = p.signalled(ev);
        p.check(format!("ev-event-then-async-signalled signalled={signalled}"));
        p.enumerate("event-then-async-enum", a, 0);
        p.recv(a, 64);
        p.msgs("async-recv-after", a);
        drop(c);
        p.msgs("async-close", a);
        p.ws2("WSAAsyncSelect", &[a, WINDOW, 0, 0]);
        p.ws2("closesocket", &[a]);

        let (a, c) = p.pair();
        p.ws2("WSAAsyncSelect", &[a, WINDOW, EV_MSG, FD_READ | FD_CLOSE]);
        reset(&mut p, a, c);
        p.msgs("async-reset", a);
        p.ws2("WSAAsyncSelect", &[a, WINDOW, 0, 0]);
        p.ws2("closesocket", &[a]);

        let (l, port) = p.listening();
        p.ws2("WSAAsyncSelect", &[l, WINDOW, EV_MSG, FD_ACCEPT | FD_READ | FD_CLOSE]);
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        p.msgs("async-accept", l);
        let s = p.ws2("accept", &[l, 0, 0]);
        p.msgs("async-accepted", s);
        send(&mut c, "23");
        p.msgs("async-accepted-data", s);
    }
}

/// WSAPoll's revents for each events bit, refused bits, values that are no
/// socket, a copy, a close (with data: `differs`), a reset, a shutdown, a
/// fresh socket, a listener, a connect, a refused one, UDP; its timeouts.
#[test]
fn wsapoll_answers_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        p.check(format!("ev-pollfd size={}", 2 * p.m.ptr_size()));
        let (a, mut c) = p.pair();
        p.poll("poll-idle", a, POLLRDNORM | POLLWRNORM, 0);
        p.poll("poll-idle-rd", a, POLLRDNORM, 0);
        p.poll("poll-idle-rd-wait", a, POLLRDNORM, 200);
        send(&mut c, "pq");
        std::thread::sleep(Duration::from_millis(30));
        p.poll("poll-data", a, POLLRDNORM | POLLWRNORM, 0);
        p.poll("poll-in", a, POLLIN, 0);
        p.poll("poll-out", a, POLLWRNORM, 0);
        p.poll("poll-rdband", a, POLLRDBAND, 0);
        p.poll("poll-pri", a, POLLPRI, 0);
        p.poll("poll-wrband", a, POLLWRBAND, 0);
        p.poll("poll-none", a, 0, 0);
        p.poll("poll-err-asked", a, POLLRDNORM | POLLERR | POLLHUP, 0);
        p.recv(a, 64);
        let t = later(&c, "rs");
        p.poll("poll-later", a, POLLRDNORM, -1);
        t.join().unwrap();
        p.recv(a, 64);
        let x = p.ws2("socket", &[2, 1, 6]);
        p.ws2("closesocket", &[x]);
        let invalid = p.invalid();
        let line = p.poll_line("poll-mixed", &[(invalid, POLLRDNORM), (u64::from(a), POLLWRNORM), (u64::from(x), POLLRDNORM)], 0);
        p.check(line);
        let line = p.poll_line("poll-only-negative", &[(invalid, POLLRDNORM)], 0);
        p.check(line);
        let line = p.poll_line("poll-only-negative-wait", &[(invalid, POLLRDNORM)], 200);
        p.check(line);
        p.poll("poll-closed-value", x, POLLRDNORM, 0);
        let line = p.poll_line("poll-zero", &[], 0);
        p.check(line);
        let d = p.copy(a);
        send(&mut c, "tu");
        std::thread::sleep(Duration::from_millis(30));
        p.poll("poll-copy", d, POLLRDNORM, 0);
        p.recv(a, 64);
        p.ws2("closesocket", &[d]);
        drop(c);
        std::thread::sleep(Duration::from_millis(30));
        p.poll("poll-closed", a, POLLRDNORM | POLLWRNORM, 0);
        p.poll("poll-closed-wr", a, POLLWRNORM, 0);
        p.ws2("closesocket", &[a]);
        let (a, mut c) = p.pair();
        send(&mut c, "vw");
        drop(c);
        std::thread::sleep(Duration::from_millis(30));
        let line = p.poll_line("poll-closed-data", &[(u64::from(a), POLLRDNORM | POLLWRNORM)], 0);
        p.differs(line, "ev-poll-closed-data ret=1 gle=0 revents=0x110 waited=0", "ev-poll-closed-data ret=1 gle=0 revents=0x112 waited=0");
        p.ws2("closesocket", &[a]);
        let (a, c) = p.pair();
        reset(&mut p, a, c);
        p.poll("poll-reset", a, POLLRDNORM | POLLWRNORM, 0);
        p.poll("poll-reset-none", a, 0, 0);
        p.ws2("closesocket", &[a]);
        let (a, _c) = p.pair();
        p.ws2("shutdown", &[a, 1]);
        std::thread::sleep(Duration::from_millis(30));
        p.poll("poll-shut-send", a, POLLRDNORM | POLLWRNORM, 0);
        p.ws2("closesocket", &[a]);

        let s = p.ws2("socket", &[2, 1, 6]);
        p.poll("poll-fresh", s, POLLRDNORM | POLLWRNORM, 0);
        let (l, port) = p.listening();
        p.poll("poll-listen", l, POLLRDNORM | POLLWRNORM, 0);
        let _c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        p.poll("poll-listen-pending", l, POLLRDNORM | POLLWRNORM, 0);
        p.poll("poll-listen-pending-in", l, POLLIN, 0);

        let s = p.ws2("socket", &[2, 1, 6]);
        p.m.write_u32(OUT, 1).unwrap();
        p.ws2("ioctlsocket", &[s, FIONBIO, OUT]);
        let port = p.listener.local_addr().unwrap().port();
        p.address(port);
        p.ws2("connect", &[s, ADDRESS, 16]);
        p.poll("poll-connect", s, POLLWRNORM, 1000);
        let _ = p.listener.accept().unwrap();
        // A connect that fails: the test's host says so in the call, so
        // the socket is a selected one (whose connect pends, as the
        // kernel's do); Windows took two seconds of retries.
        let s = p.ws2("socket", &[2, 1, 6]);
        p.ws2("WSAEventSelect", &[s, p.ev, FD_CONNECT]);
        p.address(refused_port());
        p.ws2("connect", &[s, ADDRESS, 16]);
        let line = p.poll_line("poll-refused", &[(u64::from(s), POLLWRNORM)], 5000);
        assert_eq!(line.replace("waited=0", "waited=2"), windows(x64, "ev-poll-refused"));
        p.poll("poll-refused-rd", s, POLLRDNORM | POLLWRNORM, 0);
        p.m.write_u32(OUT, 0).unwrap();
        p.m.write_u32(OUT + 4, 4).unwrap();
        p.ws2("getsockopt", &[s, 0xFFFF, 0x1007, OUT, OUT + 4]);
        let error = p.m.read_u32(OUT).unwrap();
        p.check(format!("ev-poll-refused-soerror error={error}"));

        let (u, port) = p.udp();
        let v = p.ws2("socket", &[2, 2, 17]);
        p.poll("poll-udp", u, POLLRDNORM | POLLWRNORM, 0);
        p.sendto(v, "xy", port);
        std::thread::sleep(Duration::from_millis(30));
        p.poll("poll-udp-data", u, POLLRDNORM | POLLWRNORM, 0);
        p.poll("poll-udp-fresh", v, POLLRDNORM | POLLWRNORM, 0);
        let x = p.ws2("socket", &[2, 2, 17]);
        p.poll("poll-udp-unbound", x, POLLRDNORM | POLLWRNORM, 0);
    }
}

/// A socket another process has too (#1551): each process's own
/// selection and poll see the data: the child's WSAEventSelect, the
/// parent's WSAAsyncSelect and WSAPoll.
#[test]
fn a_socket_another_process_has_is_selected_and_polled_in_each() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        let parent_pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = parent_pid;
        }
        let mut parent = Probe::started(ctx, x64);
        let (a, mut c) = parent.pair();
        let mut started = crate::win32::spawn::prepare(&parent.ctx, b"C:\\BIND1246.EXE", b"bind1246 share-child", b"", LaunchOptions::default(), true);
        let child_ctx = ApiContext { shared: started.state(), ..Default::default() };
        child_ctx.shared.borrow_mut().x64 = x64;
        let mut child = Probe::started(child_ctx, x64);
        let child_pid = child.ctx.shared.borrow().pid;
        let process = u64::from(kobj::with(|k| k.process_handle(parent_pid, child_pid)).unwrap());
        let me = if x64 { u64::MAX } else { u64::from(u32::MAX) };
        let _ = parent.m.write_ptr(OUT + 8, 0);
        assert_eq!(parent.k32("DuplicateHandle", &[me, u64::from(a), process, u64::from(OUT + 8), 0, 0, 2]), 1);
        let given = parent.m.read_ptr(OUT + 8).unwrap() as u32;
        let ev = child.ev;
        assert_eq!(child.ws2("WSAEventSelect", &[given, ev, FD_READ]), 0, "{x64}");
        assert_eq!(parent.ws2("WSAAsyncSelect", &[a, WINDOW, EV_MSG, FD_READ]), 0, "{x64}");
        send(&mut c, "sh");
        child.settle();
        assert_eq!(child.signalled(ev), 0, "{x64}: the child's event");
        child.m.write_bytes(NE, &[0; 44]).unwrap();
        assert_eq!(child.ws2("WSAEnumNetworkEvents", &[given, ev, NE]), 0);
        assert_eq!(child.m.read_u32(NE).unwrap(), FD_READ, "{x64}");
        assert_eq!(parent.messages(a), ["0x1:0:s"], "{x64}: the parent's message");
        let line = parent.poll_line("shared", &[(u64::from(a), POLLRDNORM)], 0);
        assert_eq!(line, "ev-shared ret=1 gle=0 revents=0x100 waited=0", "{x64}");
        assert_eq!(child.recv(given, 64), 2, "{x64}");
        let line = parent.poll_line("shared-read", &[(u64::from(a), POLLRDNORM)], 0);
        assert_eq!(line, "ev-shared-read ret=0 gle=0 revents=0x0 waited=0", "{x64}");
        crate::win32::spawn::ended(&child.ctx.shared, 0);
        c.shutdown(Shutdown::Both).ok();
    }
}

/// A selection's arrivals are looked at only while sockets are selected:
/// the process's waits come back for them (`busy`), and not after the
/// socket is closed.
#[test]
fn only_selected_sockets_keep_the_waits_coming_back() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = Probe::new(false);
    let (a, _c) = p.pair();
    assert!(!super::busy(&p.ctx));
    p.ws2("WSAEventSelect", &[a, p.ev, FD_READ]);
    assert!(super::busy(&p.ctx));
    p.ws2("WSAEventSelect", &[a, 0, 0]);
    assert!(!super::busy(&p.ctx), "selected off");
    p.ws2("WSAAsyncSelect", &[a, WINDOW, EV_MSG, FD_READ]);
    assert!(super::busy(&p.ctx));
    p.ws2("closesocket", &[a]);
    assert!(!super::busy(&p.ctx), "closed");
}

/// The probe's last part: closesocket of a selected socket and a
/// listener's selection leave the event; a closed value is no socket; a
/// selection with no events makes the socket non-blocking; a datagram
/// enumerated and left is not recorded again; a recv that leaves data
/// posts FD_READ again, closesocket posts nothing; no WSANETWORKEVENTS.
#[test]
fn what_the_selections_leave_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.ev;
        let (a, _c) = p.pair();
        p.ws2("WSAEventSelect", &[a, ev, FD_READ]);
        p.k32("ResetEvent", &[u64::from(ev)]);
        p.ws2("closesocket", &[a]);
        let signalled = p.signalled(ev);
        p.check(format!("ev-closed-selected signalled={signalled}"));
        let (r, gle) = p.ret_gle("WSAEventSelect", &[a, ev, FD_READ]);
        p.check(format!("ev-closed-value-select ret={r} gle={gle}"));
        p.k32("ResetEvent", &[u64::from(ev)]);
        let (l, _) = p.listening();
        p.ws2("WSAEventSelect", &[l, ev, FD_ACCEPT]);
        let signalled = p.signalled(ev);
        p.check(format!("ev-listener-select signalled={signalled}"));
        p.ws2("closesocket", &[l]);

        let (a, c) = p.pair();
        p.ws2("WSAEventSelect", &[a, ev, 0]);
        let t = later(&c, "nb");
        let started = Instant::now();
        let (r, gle) = p.ret_gle("recv", &[a, BUF, 64, 0]);
        p.check(format!("ev-zero-select-recv ret={r} gle={gle} waited={}", u8::from(started.elapsed() >= Duration::from_millis(150))));
        t.join().unwrap();
        p.ws2("closesocket", &[a]);

        let (u, port) = p.udp();
        let v = p.ws2("socket", &[2, 2, 17]);
        p.k32("ResetEvent", &[u64::from(ev)]);
        p.ws2("WSAEventSelect", &[u, ev, FD_READ]);
        p.sendto(v, "ab", port);
        p.settle();
        p.enumerate("udp-left", u, ev);
        p.settle();
        p.enumerate("udp-left-again", u, ev);

        let (a, mut c) = p.pair();
        p.ws2("WSAAsyncSelect", &[a, WINDOW, EV_MSG, FD_READ | FD_CLOSE]);
        send(&mut c, "abcd");
        p.msgs("more-async-data", a);
        p.recv(a, 1);
        p.msgs("more-async-recv-part-later", a);
        p.ws2("closesocket", &[a]);
        p.msgs("more-async-closed", a);

        let (a, _c) = p.pair();
        p.ws2("WSAEventSelect", &[a, ev, FD_READ]);
        let (r, gle) = p.ret_gle("WSAEnumNetworkEvents", &[a, 0, 0]);
        p.check(format!("ev-enum-no-struct ret={r} gle={gle}"));
    }
}
