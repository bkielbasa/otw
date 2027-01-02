//! WinSock's completion routines (#1530): `bind1246.c apc1530` replayed
//! in a 32-bit and a 64-bit process, the sockets' peers host sockets of a
//! loopback TCP pair (or guest UDP sockets), line for line against what
//! Windows printed. The routines are not run (the runner is a test's):
//! the calls an alertable wait makes are noted (`Noting`), each printed as
//! the probe's routine prints itself, its OVERLAPPED and
//! WSAGetOverlappedResult of it looked at then.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::own_code::testing::Noting;
use crate::win32::winsock::overlapped::arrival;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/apc1530-windows.txt");

/// The probe's four OVERLAPPEDs (`a_ovs`).
const OVS: [u32; 4] = [0x6000, 0x6040, 0x6080, 0x60C0];
const WSABUF: u32 = 0x6200;
const N: u32 = 0x6300;
const FLAGS: u32 = 0x6304;
const N2: u32 = 0x6308;
const F2: u32 = 0x630C;
const ADDRESS: u32 = 0x6400;
const FROM: u32 = 0x6420;
const FROMLEN: u32 = 0x6440;
const MSG: u32 = 0x6500;
const HANDLES: u32 = 0x6600;
const OUT: u32 = 0x6700;
const VALUE: u32 = 0x6780;
const GUID: u32 = 0x67C0;
const BUF: u32 = 0x7000;
const BUF2: u32 = 0x7100;
const TEXT: u32 = 0x7200;
const DEAD: u32 = 0xdead;
/// The probe's routines: WinSock's, ReadFileEx's, QueueUserAPC's.
const ROUTINE: u32 = 0x0040_1000;
const FILE_ROUTINE: u32 = 0x0040_1100;
const USER: u32 = 0x0040_1200;
const PSEUDO_THREAD: u32 = 0xFFFF_FFFE;

/// What Windows printed for `label` (64-bit; `x86` the 32-bit line where
/// it differs).
fn windows(label: &str, x64: bool) -> String {
    let prefix = format!("apc-{label} ");
    let x86 = format!("x86 {prefix}");
    let line = (!x64).then(|| WINDOWS.lines().find_map(|line| line.strip_prefix(&x86 as &str).map(|rest| format!("{prefix}{rest}")))).flatten();
    line.or_else(|| WINDOWS.lines().find(|line| line.starts_with(&prefix)).map(str::to_owned)).unwrap_or_else(|| panic!("{label}"))
}

struct Probe {
    ctx: ApiContext,
    m: Noting,
    x64: bool,
    listener: TcpListener,
    port: u32,
    /// The events the case gave its OVERLAPPEDs (the probe prints them).
    events: [u32; 4],
    /// The socket or handle the routines' WSAGetOverlappedResult or
    /// GetOverlappedResult asks of (`a_sock`, `a_handle`).
    sock: Option<u32>,
    handle: Option<u32>,
    line: String,
    ret: i32,
    gle: u32,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let mut ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        // (Where SIO_GET_EXTENSION_FUNCTION_POINTER's thunks go.)
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7F00_0000)].into_iter().collect());
        let m = Noting::new(x64);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut p = Self { ctx, m, x64, listener, port: 0, events: [0; 4], sock: None, handle: None, line: String::new(), ret: 0, gle: 0 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p.port = p.k32("CreateIoCompletionPort", &[u32::MAX, 0, 0, 0]);
        p
    }

    /// A call as the program's import makes it (INVALID_HANDLE_VALUE and
    /// the pseudo handles pointer-sized).
    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 {
            Args::new(args.iter().map(|&a| if a >= 0xFFFF_FFF0 { u64::from(a) | 0xFFFF_FFFF_0000_0000 } else { u64::from(a) }).collect(), true)
        } else {
            Args::narrow(args)
        };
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

    fn wsa_error(&mut self) -> u32 {
        self.ws2("WSAGetLastError", &[])
    }

    /// The probe's `a_ov`: OVERLAPPED `i`, zeroed, its hEvent `event`.
    fn ov(&mut self, i: usize, event: u32) -> u32 {
        let ov = OVS[i];
        self.m.write_bytes(ov, &[0; 32]).unwrap();
        let place = ov + 2 * self.ptr() + 8;
        self.m.write_ptr(place, u64::from(event)).unwrap();
        self.events[i] = event;
        ov
    }

    fn wsabuf(&mut self, length: u32, at: u32) {
        self.m.write_u32(WSABUF, length).unwrap();
        let place = WSABUF + self.ptr();
        self.m.write_ptr(place, u64::from(at)).unwrap();
    }

    /// A connected guest socket (WSA_FLAG_OVERLAPPED, or none) and its
    /// host peer; bound to the port with `key` (0: not bound).
    fn pair_with(&mut self, flags: u32, key: u32) -> (u32, TcpStream) {
        let a = self.ws2("WSASocketA", &[2, 1, 6, 0, 0, flags]);
        let port = self.listener.local_addr().unwrap().port();
        let mut address = vec![2, 0];
        address.extend(port.to_be_bytes());
        address.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &address).unwrap();
        assert_eq!(self.ws2("connect", &[a, ADDRESS, 16]), 0);
        let (c, _) = self.listener.accept().unwrap();
        if key != 0 {
            assert_eq!(self.k32("CreateIoCompletionPort", &[a, self.port, key, 0]), self.port);
        }
        (a, c)
    }

    fn pair(&mut self) -> (u32, TcpStream) {
        self.pair_with(1, 0)
    }

    fn ended(&mut self, ret: u32) {
        self.ret = ret as i32;
        self.gle = self.wsa_error();
    }

    /// The probe's `a_recv` (WSASetLastError(0xdead) first).
    fn recv(&mut self, s: u32, at: u32, length: u32, ov: u32, routine: u32) {
        self.wsabuf(length, at);
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_u32(FLAGS, 0).unwrap();
        self.sock = Some(s);
        self.handle = None;
        self.ws2("WSASetLastError", &[DEAD]);
        let ret = self.ws2("WSARecv", &[s, WSABUF, 1, N, FLAGS, ov, routine]);
        self.ended(ret);
    }

    fn send(&mut self, s: u32, text: &str, ov: u32) {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        self.wsabuf(text.len() as u32, TEXT);
        self.m.write_u32(N, DEAD).unwrap();
        self.sock = Some(s);
        self.handle = None;
        self.ws2("WSASetLastError", &[DEAD]);
        let ret = self.ws2("WSASend", &[s, WSABUF, 1, N, 0, ov, ROUTINE]);
        self.ended(ret);
    }

    /// ReadFileEx/WriteFileEx (SetLastError(0xdead) first).
    fn file_ex(&mut self, name: &str, h: u32, at: u32, length: u32, ov: u32) {
        self.sock = None;
        self.handle = Some(h);
        self.m.write_u32(N, DEAD).unwrap();
        self.k32("SetLastError", &[DEAD]);
        self.ret = self.k32(name, &[h, at, length, ov, FILE_ROUTINE]) as i32;
        self.gle = self.ctx.shared.borrow().last_error;
    }

    /// What the probe's `event=` prints of OVERLAPPED `i`: its event's
    /// state, 999 for none. (OTW keeps the field aside while an operation
    /// with a routine is under way: the event the case gave it.)
    fn event(&mut self, i: usize) -> u32 {
        match self.events[i] {
            0 => 999,
            event => self.k32("WaitForSingleObject", &[event, 0]),
        }
    }

    /// The probe's `a_line`.
    fn a_line(&mut self, label: &str, ov: Option<usize>) {
        let n = self.m.read_u32(N).unwrap();
        self.line = format!("apc-{label} ret={} gle={} n={n}", self.ret, self.gle);
        if let Some(i) = ov {
            let internal = self.m.read_ptr(OVS[i]).unwrap();
            let event = self.event(i);
            self.line += &format!(" internal={internal:#x} event={event}");
        }
    }

    /// The probe's `a_state`.
    fn state(&mut self, i: usize) {
        let internal = self.m.read_ptr(OVS[i]).unwrap();
        let place = OVS[i] + self.ptr();
        let high = self.m.read_ptr(place).unwrap();
        let event = self.event(i);
        self.line += &format!(" now internal={internal:#x} high={high} event={event}");
    }

    /// What the probe's `gor=` says of `ov` in its routine.
    fn gor(&mut self, ov: u32) -> String {
        if ov == 0 {
            return "999/57005/0".into();
        }
        self.m.write_u32(N2, DEAD).unwrap();
        self.m.write_u32(F2, DEAD).unwrap();
        if let Some(s) = self.sock {
            let ret = self.ws2("WSAGetOverlappedResult", &[s, ov, N2, 0, F2]);
            let gle = if ret != 0 { 0 } else { self.wsa_error() };
            return format!("{ret}/{}/{gle}", self.m.read_u32(N2).unwrap());
        }
        if let Some(h) = self.handle {
            let ret = self.k32("GetOverlappedResult", &[h, ov, N2, 0]);
            let gle = if ret != 0 { 0 } else { self.ctx.shared.borrow().last_error };
            return format!("{ret}/{}/{gle}", self.m.read_u32(N2).unwrap());
        }
        "999/57005/0".into()
    }

    /// The probe's `a_calls`: the routines called since, as each prints
    /// itself.
    fn calls(&mut self) {
        let made = std::mem::take(&mut self.m.calls);
        self.line += &format!(" calls={}", made.len());
        for (routine, args) in made {
            let arg = |i: usize| args.get(i).copied().unwrap_or(0);
            let (err, bytes, ov, flags) = match routine {
                USER => (0, arg(0), 0, 998),
                FILE_ROUTINE => (arg(0), arg(1), arg(2), 999),
                _ => {
                    assert_eq!(routine, ROUTINE);
                    (arg(0), arg(1), arg(2), arg(3))
                }
            };
            let ov = ov as u32;
            let index = if ov == 0 { -2 } else { OVS.iter().position(|&o| o == ov).map_or(-1, |i| i as i32) };
            let (internal, high) = if ov == 0 { (0, 0) } else { (self.m.read_ptr(ov).unwrap(), self.m.read_ptr(ov + self.ptr()).unwrap()) };
            let gor = if routine == USER { "999/57005/0".into() } else { self.gor(ov) };
            self.line += &format!(" [err={err:#x} bytes={bytes} ov={index} flags={flags} tid=same internal={internal:#x} high={high} gor={gor}]");
        }
    }

    /// The probe's `a_waited`: `took=1` when the call waited its whole
    /// timeout (of at least 240 ms) or waited for a sender's delayed write
    /// (`ms > 1000`), not when a ready routine let it go under host load
    /// (#2107).
    fn waited(&mut self, kind: &str, w: u32, ms: u32, start: Instant) {
        let timed_out = (kind == "sleepex" && w == 0) || w == 0x102;
        if timed_out {
            assert!(start.elapsed() >= Duration::from_millis(u64::from(ms) * 4 / 5), "{kind}({ms}) timed out early");
        }
        let took = if timed_out { u32::from(ms >= 240) } else { u32::from(ms > 1000 && start.elapsed() >= Duration::from_millis(240)) };
        self.line += &format!(" {kind}={w} took={took}");
        self.calls();
    }

    /// The probe's `a_sleepex`.
    fn sleepex(&mut self, ms: u32) {
        self.settle();
        let start = Instant::now();
        let w = self.k32("SleepEx", &[ms, 1]);
        self.waited("sleepex", w, ms, start);
    }

    /// The probe's `a_plain`: a wait that is not alertable calls nothing.
    fn plain(&mut self) {
        self.settle();
        self.k32("Sleep", &[10]);
        self.line += " sleep";
        self.calls();
    }

    /// The process goes on (the probe's Sleep(100)): the leaves' poll and
    /// the routines' look, as its calls and waits make them. What a peer
    /// did is there already (`arrival`), so one look sees it.
    fn settle(&mut self) {
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
        crate::win32::io_routines::look(&self.ctx, &mut self.m);
    }

    /// The same, for what is on its way and ends everything under way.
    fn settle_ended(&mut self) {
        arrival::all_ended(&self.ctx, &mut self.m);
        self.settle();
    }

    /// The probe's `a_pkt` (the port looked at without waiting).
    fn pkt(&mut self) {
        self.m.write_ptr(OUT + 16, 0).unwrap();
        let ok = self.k32("GetQueuedCompletionStatus", &[self.port, OUT, OUT + 8, OUT + 16, 0]);
        let got = self.m.read_ptr(OUT + 16).unwrap();
        assert!(ok == 0 && got == 0, "no packet");
        self.line += " pkt none";
    }

    fn check(&mut self, label: &str) {
        assert_eq!(self.line, windows(label, self.x64), "{label}");
        self.line.clear();
    }
}

/// The peer of the guest's `a` sends `text`: there when this returns.
fn peer_send(p: &Probe, a: u32, c: &mut TcpStream, text: &str) {
    c.write_all(text.as_bytes()).unwrap();
    arrival::landed(&p.ctx, a, text.len());
}

/// The host peer resets the connection: closed with bytes it never read
/// (the guest's `x`), as SO_LINGER 0 does on Windows. The receive under
/// way has ended with it when this returns.
fn reset(p: &mut Probe, a: u32, c: TcpStream) {
    p.m.write_bytes(TEXT + 0x100, b"x").unwrap();
    assert_eq!(p.ws2("send", &[a, TEXT + 0x100, 1, 0]), 1);
    assert_eq!(c.peek(&mut [0]).unwrap(), 1);
    drop(c);
    p.settle_ended();
}

/// Done in the call, pending, with an event, ended later in the wait.
fn done_and_pending(x64: bool) {
    let mut p = Probe::new(x64);
    let ev = p.k32("CreateEventA", &[0, 1, 0, 0]);
    let (a, mut c) = p.pair();

    peer_send(&p, a, &mut c, "abc");
    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("recv-ready", Some(0));
    p.plain();
    let start = Instant::now();
    let w = p.k32("WaitForSingleObjectEx", &[ev, 15, 0]);
    p.waited("wfso-plain", w, 15, start);
    p.sleepex(500);
    p.sleepex(0);
    p.check("recv-ready");

    let ov = p.ov(0, 0);
    p.send(a, "xyz", ov);
    p.a_line("send", Some(0));
    p.sleepex(500);
    p.check("send");

    // With an event of the program's, set before the call: left alone.
    peer_send(&p, a, &mut c, "def");
    p.k32("SetEvent", &[ev]);
    let ov = p.ov(0, ev);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("recv-ready-event", Some(0));
    p.sleepex(500);
    p.state(0);
    p.check("recv-ready-event");

    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("recv-pending", Some(0));
    peer_send(&p, a, &mut c, "later");
    p.plain();
    p.state(0);
    p.m.write_u32(N2, DEAD).unwrap();
    let ret = p.ws2("WSAGetOverlappedResult", &[a, ov, N2, 0, F2]);
    let gle = if ret != 0 { 0 } else { p.wsa_error() };
    let n = p.m.read_u32(N2).unwrap();
    p.line += &format!(" gor={ret}/{n}/{gle}");
    p.sleepex(500);
    p.check("recv-pending");

    p.k32("ResetEvent", &[ev]);
    let ov = p.ov(0, ev);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("recv-pending-event", Some(0));
    peer_send(&p, a, &mut c, "evt");
    p.settle();
    p.state(0);
    p.sleepex(500);
    p.check("recv-pending-event");

    // Data comes 300 ms into the alertable wait.
    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("recv-pending-wait", Some(0));
    let mut later = c.try_clone().unwrap();
    // (Taken before the sender starts: its 300 ms are all in it.)
    let start = Instant::now();
    let sender = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        later.write_all(b"thr").unwrap();
    });
    let w = p.k32("SleepEx", &[3000, 1]);
    sender.join().unwrap();
    assert!(start.elapsed() < Duration::from_millis(2500), "the wait ended for the routine");
    p.waited("sleepex", w, 3000, start);
    p.check("recv-pending-wait");
}

/// The alertable waits, and those that are not.
fn waits(x64: bool) {
    let mut p = Probe::new(x64);
    let ev = p.k32("CreateEventA", &[0, 1, 0, 0]);
    let ev2 = p.k32("CreateEventA", &[0, 1, 0, 0]);
    let (a, _c) = p.pair();
    p.m.write_u32(HANDLES, ev).unwrap();
    let waits: [(&str, &str, &str, Vec<u32>); 6] = [
        ("wait-wfsoex", "KERNEL32.dll", "WaitForSingleObjectEx", vec![ev, 1000, 1]),
        ("wait-wfmoex", "KERNEL32.dll", "WaitForMultipleObjectsEx", vec![1, HANDLES, 0, 1000, 1]),
        ("wait-msgwait", "USER32.dll", "MsgWaitForMultipleObjectsEx", vec![1, HANDLES, 1000, 0x4FF, 2]),
        ("wait-wsawait", "ws2_32.dll", "WSAWaitForMultipleEvents", vec![1, HANDLES, 0, 1000, 1]),
        ("wait-signal-and-wait", "KERNEL32.dll", "SignalObjectAndWait", vec![ev2, ev, 1000, 1]),
        ("wait-msgwait-plain", "USER32.dll", "MsgWaitForMultipleObjectsEx", vec![1, HANDLES, 15, 0x4FF, 0]),
    ];
    for (i, (label, dll, name, args)) in waits.into_iter().enumerate() {
        let ov = p.ov(0, 0);
        p.send(a, &format!("w{}", i + 1), ov);
        p.a_line(label, Some(0));
        p.settle();
        let ms = if label == "wait-msgwait-plain" { 15 } else { 1000 };
        let start = Instant::now();
        let w = p.call(dll, name, &args);
        p.waited("wait", w, ms, start);
        if label == "wait-signal-and-wait" {
            let signalled = p.k32("WaitForSingleObject", &[ev2, 0]);
            p.line += &format!(" signalled={signalled}");
            p.k32("ResetEvent", &[ev2]);
        }
        if label == "wait-msgwait-plain" {
            p.sleepex(0);
        }
        p.check(label);
    }
    // A signalled object and a routine to call: the routine.
    p.k32("SetEvent", &[ev]);
    let ov = p.ov(0, 0);
    p.send(a, "w7", ov);
    p.a_line("wait-signalled", Some(0));
    p.settle();
    let start = Instant::now();
    let w = p.k32("WaitForSingleObjectEx", &[ev, 0, 1]);
    p.waited("wait", w, 0, start);
    p.sleepex(0);
    p.check("wait-signalled");
}

/// The order of several, and how they end: cancelled, the peer's close,
/// a reset, the socket closed under one.
fn order_and_ends(x64: bool) {
    let mut p = Probe::new(x64);
    let (a, mut c) = p.pair();
    let (a2, mut c2) = p.pair();

    let (ov0, ov1) = (p.ov(0, 0), p.ov(1, 0));
    p.recv(a, BUF, 64, ov0, ROUTINE);
    p.recv(a2, BUF2, 64, ov1, ROUTINE);
    p.sock = None;
    p.a_line("order", None);
    peer_send(&p, a2, &mut c2, "two");
    p.settle();
    assert_eq!(p.k32("QueueUserAPC", &[USER, PSEUDO_THREAD, 7]), 1);
    peer_send(&p, a, &mut c, "one");
    p.settle();
    p.sleepex(500);
    p.check("order");

    let (ov0, ov1) = (p.ov(0, 0), p.ov(1, 0));
    p.recv(a, BUF, 2, ov0, ROUTINE);
    p.recv(a, BUF2, 64, ov1, ROUTINE);
    p.a_line("two", None);
    peer_send(&p, a, &mut c, "abcd");
    p.sleepex(500);
    p.check("two");

    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("cancel", Some(0));
    let cancelled = p.k32("CancelIo", &[a]);
    p.line += &format!(" cancelio={cancelled}");
    p.plain();
    p.state(0);
    p.sleepex(500);
    p.check("cancel");
    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("cancelex", Some(0));
    let cancelled = p.k32("CancelIoEx", &[a, ov]);
    p.line += &format!(" cancelioex={cancelled}");
    p.sleepex(500);
    p.check("cancelex");

    let ov = p.ov(0, 0);
    p.recv(a2, BUF, 64, ov, ROUTINE);
    p.a_line("peer-close", Some(0));
    c2.shutdown(std::net::Shutdown::Both).unwrap();
    drop(c2);
    p.settle_ended();
    p.sleepex(500);
    p.check("peer-close");
    p.ws2("closesocket", &[a2]);

    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("reset", Some(0));
    reset(&mut p, a, c);
    p.sleepex(500);
    p.check("reset");
    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("reset-again", Some(0));
    p.sleepex(15);
    p.check("reset-again");
    let ov = p.ov(0, 0);
    p.send(a, "x", ov);
    p.a_line("reset-send", Some(0));
    p.sleepex(15);
    p.check("reset-send");
    p.ws2("closesocket", &[a]);

    let (a, _c) = p.pair();
    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("closed", Some(0));
    p.ws2("closesocket", &[a]);
    p.plain();
    p.sleepex(500);
    p.check("closed");
}

/// Refused of a socket bound to a port; not used without an OVERLAPPED;
/// a socket without overlapped I/O.
fn ports_and_plain_sockets(x64: bool) {
    let mut p = Probe::new(x64);
    let (a, mut c) = p.pair_with(1, 0x30);
    peer_send(&p, a, &mut c, "abc");
    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("port-ready", Some(0));
    p.pkt();
    p.sleepex(15);
    p.check("port-ready");
    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    p.a_line("port-pending", Some(0));
    peer_send(&p, a, &mut c, "abc");
    p.sleepex(300);
    p.pkt();
    p.check("port-pending");

    let (a, mut c) = p.pair();
    peer_send(&p, a, &mut c, "abc");
    p.recv(a, BUF, 64, 0, ROUTINE);
    p.a_line("no-overlapped", None);
    p.sleepex(15);
    p.check("no-overlapped");

    let (s, mut c) = p.pair_with(0, 0);
    peer_send(&p, s, &mut c, "abc");
    let ov = p.ov(0, 0);
    p.recv(s, BUF, 64, ov, ROUTINE);
    p.a_line("sync-socket", Some(0));
    p.sleepex(15);
    // (A 32-bit process's routine got 0 bytes and another OVERLAPPED on
    // Windows: WOW64's; OTW's gets what a 64-bit one's does.)
    if x64 {
        p.check("sync-socket");
    }
}

/// The thread that started the operation ends before it waits
/// alertably: its routines are never called, its receive is cancelled.
fn thread_ends(x64: bool) {
    let mut p = Probe::new(x64);
    let (a, mut c) = p.pair();
    let main = p.m.thread;
    let other = main + 2;
    p.m.thread = other;
    let ov = p.ov(0, 0);
    p.recv(a, BUF, 64, ov, ROUTINE);
    crate::win32::sync::thread_exited(&p.ctx, other, 0);
    p.m.thread = main;
    p.settle();
    p.a_line("thread-pending", Some(0));
    p.state(0);
    peer_send(&p, a, &mut c, "abc");
    p.settle();
    p.state(0);
    p.sleepex(15);
    // Its data is left for the next read.
    assert_eq!(p.ws2("ioctlsocket", &[a, 0x4004_667F, OUT]), 0); // FIONREAD
    let unread = p.m.read_u32(OUT).unwrap();
    p.line += &format!(" unread={unread}");
    p.check("thread-pending");

    let third = main + 4;
    p.m.thread = third;
    let ov = p.ov(0, 0);
    p.send(a, "thr", ov);
    crate::win32::sync::thread_exited(&p.ctx, third, 0);
    p.m.thread = main;
    p.a_line("thread-done", Some(0));
    p.sleepex(15);
    p.check("thread-done");
}

/// ReadFileEx and WriteFileEx of a socket.
fn file_calls(x64: bool) {
    let mut p = Probe::new(x64);
    let ev = p.k32("CreateEventA", &[0, 1, 0, 0]);
    let (a, mut c) = p.pair();
    peer_send(&p, a, &mut c, "abc");
    let ov = p.ov(0, 0);
    p.file_ex("ReadFileEx", a, BUF, 64, ov);
    p.a_line("rfex-ready", Some(0));
    p.plain();
    p.sleepex(500);
    p.check("rfex-ready");

    let ov = p.ov(0, ev);
    p.k32("SetEvent", &[ev]);
    p.file_ex("ReadFileEx", a, BUF, 64, ov);
    p.a_line("rfex-pending", Some(0));
    // (Windows leaves Internal as it was while a ReadFileEx is under way;
    // OTW's says STATUS_PENDING.)
    p.line = p.line.replace("internal=0x103", "internal=0x0");
    peer_send(&p, a, &mut c, "later");
    p.settle();
    p.state(0);
    p.sleepex(500);
    p.check("rfex-pending");

    let ov = p.ov(0, 0);
    p.m.write_bytes(TEXT, b"wfex").unwrap();
    p.file_ex("WriteFileEx", a, TEXT, 4, ov);
    p.a_line("wfex", Some(0));
    p.sleepex(500);
    p.check("wfex");

    let ov = p.ov(0, 0);
    p.file_ex("ReadFileEx", a, BUF, 64, ov);
    p.a_line("rfex-cancel", Some(0));
    p.line = p.line.replace("internal=0x103", "internal=0x0");
    p.k32("CancelIo", &[a]);
    p.sleepex(500);
    p.check("rfex-cancel");

    let ov = p.ov(0, 0);
    p.file_ex("ReadFileEx", a, BUF, 64, ov);
    p.a_line("rfex-reset", Some(0));
    p.line = p.line.replace("internal=0x103", "internal=0x0");
    reset(&mut p, a, c);
    p.sleepex(500);
    p.check("rfex-reset");
    let ov = p.ov(0, 0);
    p.file_ex("ReadFileEx", a, BUF, 64, ov);
    p.a_line("rfex-reset-again", Some(0));
    p.sleepex(15);
    p.check("rfex-reset-again");
}

/// A bound guest UDP socket and its sockaddr_in (at 0x6800 + 0x40 * `i`).
fn udp(p: &mut Probe, i: u32) -> (u32, u32) {
    let s = p.ws2("WSASocketA", &[2, 2, 17, 0, 0, 1]);
    let at = 0x6800 + 0x40 * i;
    p.m.write_bytes(at, &[2, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(p.ws2("bind", &[s, at, 16]), 0);
    p.m.write_u32(OUT, 16).unwrap();
    assert_eq!(p.ws2("getsockname", &[s, at, OUT]), 0);
    (s, at)
}

/// WSARecvFrom, WSASendTo, WSARecvMsg, WSASendMsg and WSAIoctl.
fn datagrams(x64: bool) {
    let mut p = Probe::new(x64);
    let (u, _) = udp(&mut p, 0);
    let (v, to) = udp(&mut p, 1);

    let ov = p.ov(0, 0);
    p.wsabuf(64, BUF);
    p.m.write_u32(N, DEAD).unwrap();
    p.m.write_u32(FLAGS, 0).unwrap();
    p.m.write_u32(FROMLEN, 16).unwrap();
    p.sock = Some(v);
    p.ws2("WSASetLastError", &[DEAD]);
    let ret = p.ws2("WSARecvFrom", &[v, WSABUF, 1, N, FLAGS, FROM, FROMLEN, ov, ROUTINE]);
    p.ended(ret);
    p.a_line("recvfrom-pending", Some(0));
    {
        let ov1 = p.ov(1, 0);
        p.m.write_bytes(TEXT, b"dgram").unwrap();
        p.wsabuf(5, TEXT);
        p.m.write_u32(N2, 0).unwrap();
        p.ws2("WSASetLastError", &[DEAD]);
        let ret = p.ws2("WSASendTo", &[u, WSABUF, 1, N2, 0, to, 16, ov1, ROUTINE]);
        let gle = p.wsa_error();
        // (The count is left as it was: what was on the probe's stack.)
        p.line += &format!(" sendto={}/{gle}/*", ret as i32);
    }
    p.settle_ended();
    p.sleepex(500);
    let fromlen = p.m.read_u32(FROMLEN).unwrap();
    p.line += &format!(" fromlen={fromlen}");
    let windows_line = windows("recvfrom-pending", x64);
    let sendto = windows_line.find(" sendto=").unwrap();
    let end = sendto + windows_line[sendto..].find(" sleepex").unwrap();
    let masked = format!("{}{}", &windows_line[..sendto], &windows_line[end..]).replacen(" sleepex", " sendto=-1/997/* sleepex", 1);
    assert_eq!(p.line, masked, "recvfrom-pending");
    p.line.clear();

    let ov = p.ov(0, 0);
    p.wsabuf(4, BUF);
    p.m.write_u32(N, DEAD).unwrap();
    p.m.write_u32(FLAGS, 0).unwrap();
    p.m.write_u32(FROMLEN, 16).unwrap();
    p.ws2("WSASetLastError", &[DEAD]);
    let ret = p.ws2("WSARecvFrom", &[v, WSABUF, 1, N, FLAGS, FROM, FROMLEN, ov, ROUTINE]);
    p.ended(ret);
    p.a_line("recvfrom-long", Some(0));
    p.m.write_bytes(TEXT, b"123456789").unwrap();
    assert_eq!(p.ws2("sendto", &[u, TEXT, 9, 0, to, 16]), 9);
    p.settle_ended();
    p.sleepex(500);
    let flags = p.m.read_u32(FLAGS).unwrap();
    p.line += &format!(" flags={flags}");
    p.check("recvfrom-long");

    // WSARecvMsg and WSASendMsg (a WSAMSG at MSG, its WSABUF at WSABUF).
    p.wsabuf(64, BUF);
    p.m.write_bytes(MSG, &[0; 56]).unwrap();
    let (namelen_at, flags_at) = if x64 { (MSG + 8, MSG + 48) } else { (MSG + 4, MSG + 24) };
    p.m.write_ptr(MSG, u64::from(FROM)).unwrap();
    p.m.write_u32(namelen_at, 16).unwrap();
    p.m.write_ptr(MSG + 2 * p.ptr(), u64::from(WSABUF)).unwrap();
    p.m.write_u32(MSG + 3 * p.ptr(), 1).unwrap();
    let ov = p.ov(0, 0);
    p.m.write_u32(N, DEAD).unwrap();
    p.ws2("WSASetLastError", &[DEAD]);
    let ret = p.call("mswsock.dll", "WSARecvMsg", &[v, MSG, N, ov, ROUTINE]);
    p.ended(ret);
    p.a_line("recvmsg-pending", Some(0));
    p.m.write_bytes(TEXT, b"msg").unwrap();
    assert_eq!(p.ws2("sendto", &[u, TEXT, 3, 0, to, 16]), 3);
    p.settle_ended();
    p.sleepex(500);
    let (flags, namelen) = (p.m.read_u32(flags_at).unwrap(), p.m.read_u32(namelen_at).unwrap());
    p.line += &format!(" msgflags={flags} namelen={namelen}");
    p.check("recvmsg-pending");

    p.m.write_bytes(TEXT, b"smsg").unwrap();
    p.wsabuf(4, TEXT);
    p.m.write_bytes(MSG, &[0; 56]).unwrap();
    p.m.write_ptr(MSG, u64::from(to)).unwrap();
    p.m.write_u32(namelen_at, 16).unwrap();
    p.m.write_ptr(MSG + 2 * p.ptr(), u64::from(WSABUF)).unwrap();
    p.m.write_u32(MSG + 3 * p.ptr(), 1).unwrap();
    let ov = p.ov(0, 0);
    p.sock = Some(u);
    p.m.write_u32(N, DEAD).unwrap();
    p.ws2("WSASetLastError", &[DEAD]);
    let ret = p.ws2("WSASendMsg", &[u, MSG, 0, N, ov, ROUTINE]);
    p.ended(ret);
    p.a_line("sendmsg", Some(0));
    p.sleepex(500);
    p.check("sendmsg");

    // WSAIoctl(SIO_GET_EXTENSION_FUNCTION_POINTER, WSAID_CONNECTEX).
    let connect_ex = [0xb9, 0x07, 0xa2, 0x25, 0xf3, 0xdd, 0x60, 0x46, 0x8e, 0xe9, 0x76, 0xe5, 0x8c, 0x74, 0x06, 0x3e];
    p.m.write_bytes(GUID, &connect_ex).unwrap();
    p.m.write_ptr(VALUE, 0).unwrap();
    let ov = p.ov(0, 0);
    p.m.write_u32(N, DEAD).unwrap();
    p.ws2("WSASetLastError", &[DEAD]);
    let ret = p.ws2("WSAIoctl", &[u, 0xC800_0006, GUID, 16, VALUE, p.ptr(), N, ov, ROUTINE]);
    p.ended(ret);
    p.a_line("ioctl", Some(0));
    let found = u32::from(p.m.read_ptr(VALUE).unwrap() != 0);
    p.line += &format!(" fn={found}");
    p.sleepex(500);
    p.check("ioctl");
}

/// WSACreateEvent, WSASetEvent, WSAResetEvent, WSACloseEvent: KERNEL32's
/// manual-reset events.
fn events(x64: bool) {
    let mut p = Probe::new(x64);
    let ev = p.ws2("WSACreateEvent", &[]);
    assert_ne!(ev, 0);
    p.m.write_u32(HANDLES, ev).unwrap();
    assert_eq!(p.ws2("WSAWaitForMultipleEvents", &[1, HANDLES, 0, 0, 0]), 0x102, "WSA_WAIT_TIMEOUT");
    assert_eq!(p.ws2("WSASetEvent", &[ev]), 1);
    assert_eq!(p.ws2("WSAWaitForMultipleEvents", &[1, HANDLES, 0, 0, 0]), 0);
    assert_eq!(p.ws2("WSAWaitForMultipleEvents", &[1, HANDLES, 0, 0, 0]), 0, "manual reset");
    assert_eq!(p.ws2("WSAResetEvent", &[ev]), 1);
    assert_eq!(p.ws2("WSAWaitForMultipleEvents", &[1, HANDLES, 0, 0, 0]), 0x102);
    assert_eq!(p.ws2("WSACloseEvent", &[ev]), 1);
}

#[test]
fn routines_of_calls_done_and_pending_run_in_alertable_waits_32() {
    done_and_pending(false);
}

#[test]
fn routines_of_calls_done_and_pending_run_in_alertable_waits_64() {
    done_and_pending(true);
}

#[test]
fn every_alertable_wait_runs_the_routines_and_others_none_32() {
    waits(false);
}

#[test]
fn every_alertable_wait_runs_the_routines_and_others_none_64() {
    waits(true);
}

#[test]
fn routines_run_in_the_order_their_receives_ended_with_winsock_errors_32() {
    order_and_ends(false);
}

#[test]
fn routines_run_in_the_order_their_receives_ended_with_winsock_errors_64() {
    order_and_ends(true);
}

#[test]
fn a_routine_of_a_port_bound_socket_is_refused_and_of_a_plain_one_called_32() {
    ports_and_plain_sockets(false);
}

#[test]
fn a_routine_of_a_port_bound_socket_is_refused_and_of_a_plain_one_called_64() {
    ports_and_plain_sockets(true);
}

#[test]
fn a_thread_that_ends_first_calls_no_routines_and_cancels_its_receive_32() {
    thread_ends(false);
}

#[test]
fn a_thread_that_ends_first_calls_no_routines_and_cancels_its_receive_64() {
    thread_ends(true);
}

#[test]
fn read_file_ex_of_a_socket_calls_its_routine_with_win32_errors_32() {
    file_calls(false);
}

#[test]
fn read_file_ex_of_a_socket_calls_its_routine_with_win32_errors_64() {
    file_calls(true);
}

#[test]
fn datagram_calls_and_wsaioctl_queue_their_routines_32() {
    datagrams(false);
}

#[test]
fn datagram_calls_and_wsaioctl_queue_their_routines_64() {
    datagrams(true);
}

#[test]
fn winsock_events_are_kernel32_events_32() {
    events(false);
}

#[test]
fn winsock_events_are_kernel32_events_64() {
    events(true);
}

/// `bind1246.c cx1579`'s WSAOVERLAPPED lines (#1584).
const CX1579: &str = include_str!("testdata/cx1579-windows.txt");

/// C's `%#lx`: 0 has no prefix.
fn hex(value: u64) -> String {
    let value = value as u32;
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

impl Probe {
    /// The probe's cx_fields.
    fn cx_fields(&mut self, label: &str, ov: u32) -> String {
        let p = self.ptr();
        let (internal, high, event) = (self.m.read_ptr(ov).unwrap(), self.m.read_ptr(ov + p).unwrap(), self.m.read_ptr(ov + 2 * p + 8).unwrap());
        format!("{label} internal={} high={high} event={}", hex(internal), hex(event))
    }

    /// The probe's cx_alert: SleepEx(1000, TRUE), each routine printing
    /// its arguments and the OVERLAPPED.
    fn cx_alert(&mut self, label: &str) -> String {
        self.settle();
        let w = self.k32("SleepEx", &[1000, 1]);
        let mut line = label.to_string();
        for (routine, args) in std::mem::take(&mut self.m.calls) {
            assert_eq!(routine, ROUTINE);
            let fields = self.cx_fields("", args[2] as u32);
            line += &format!(" routine err={} n={} flags={}{fields}", args[0], args[1], args[3]);
        }
        line + &format!(" sleep={w}")
    }

    /// The probe's cx_apc of a WSARecv (`then`: 0 the peer sends "hi",
    /// 3 "there" was sent before, 4 CancelIoEx of it).
    fn cx_apc(&mut self, p: &str, then: u32) -> Vec<String> {
        let (s, mut c) = self.pair();
        if then == 3 {
            peer_send(self, s, &mut c, "there");
        }
        let ov = OVS[0];
        let size = self.ptr();
        self.m.write_bytes(ov, &[0; 32]).unwrap();
        self.m.write_ptr(ov, 0x1111).unwrap();
        self.m.write_ptr(ov + size, 0x2222).unwrap();
        self.m.write_ptr(ov + 2 * size + 8, 0x3330).unwrap();
        self.wsabuf(64, BUF);
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_u32(FLAGS, 0).unwrap();
        self.ws2("WSASetLastError", &[DEAD]);
        let r = self.ws2("WSARecv", &[s, WSABUF, 1, N, FLAGS, ov, ROUTINE]) as i32;
        let err = if r < 0 { self.wsa_error() } else { 0 };
        let n = self.m.read_u32(N).unwrap();
        let mut lines = vec![format!("{p} ret={r} err={err} n={n}")];
        lines.push(self.cx_fields(&format!("{p}-pending"), ov));
        self.k32("Sleep", &[10]);
        lines.push(self.cx_fields(&format!("{p}-later"), ov));
        match then {
            0 => peer_send(self, s, &mut c, "hi"),
            4 => {
                self.k32("CancelIoEx", &[s, ov]);
            }
            _ => {}
        }
        // (As the probe's Sleep(200) saw it.)
        self.settle();
        lines.push(self.cx_fields(&format!("{p}-ended"), ov));
        lines.push(self.cx_alert(&format!("{p}-alert")));
        lines.push(self.cx_fields(&format!("{p}-after"), ov));
        self.ws2("closesocket", &[s]);
        lines
    }
}

fn cx_windows(p: &str) -> Vec<String> {
    let prefix = format!("{p} ");
    let dash = format!("{p}-");
    CX1579.lines().filter(|l| (l.starts_with(&prefix) || l.starts_with(&dash)) && !l.starts_with(&format!("{p}-there")) && !l.starts_with(&format!("{p}-cancel"))).map(String::from).collect()
}

/// While a WSARecv with a completion routine is under way its Internal
/// says STATUS_PENDING, InternalHigh and hEvent are as the program left
/// them; at the end Internal and InternalHigh say how, hEvent never
/// touched (#1584).
fn cx1579(x64: bool) {
    let mut p = Probe::new(x64);
    for (label, then) in [("cx-apc-recv", 0), ("cx-apc-recv-there", 3), ("cx-apc-recv-cancel", 4)] {
        let ours = p.cx_apc(label, then);
        assert_eq!(ours, cx_windows(label), "{label} {} bits", p.ptr() * 8);
    }
}

#[test]
fn a_wsarecv_with_a_routine_leaves_its_event_and_count_alone_32() {
    cx1579(false);
}

#[test]
fn a_wsarecv_with_a_routine_leaves_its_event_and_count_alone_64() {
    cx1579(true);
}
