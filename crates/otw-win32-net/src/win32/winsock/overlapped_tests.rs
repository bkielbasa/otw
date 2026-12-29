//! Overlapped WSASend and WSARecv (#1517): `bind1246.c iocp1517` replayed
//! in a 32-bit and a 64-bit process (whose OVERLAPPED, WSABUF and the
//! port's key and OVERLAPPED are pointer-sized, #1531), the socket's peer a
//! host socket of a loopback TCP pair, line for line against what Windows
//! printed (the same for both).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};

use super::overlapped::arrival;
use super::tests::outbound_sockets_permitted;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::nt6::testing::{call32, x64 as process64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/bind1246-windows.txt");

/// The OVERLAPPEDs, the WSABUFs, the count and flags, the buffers, the
/// port's outputs and the sockaddr.
const OV: u32 = 0x6000;
const OV2: u32 = 0x6040;
const WSABUF: u32 = 0x6100;
const N: u32 = 0x6200;
const FLAGS: u32 = 0x6204;
const OUT: u32 = 0x6300;
const ADDRESS: u32 = 0x6400;
const BUF: u32 = 0x7000;
const BUF2: u32 = 0x7100;
const TEXT: u32 = 0x7200;
const DEAD: u32 = 0xdead;

/// What Windows printed for `label`.
fn windows(label: &str) -> &'static str {
    let prefix = format!("iocp-{label} ");
    WINDOWS.lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"))
}

/// The probe's process, with one guest socket of a pair.
struct Probe {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    port: u32,
    listener: TcpListener,
    line: String,
    ret: i32,
    gle: u32,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let (ctx, m) = if x64 { process64() } else { x86() };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut p = Self { ctx, m, x64, port: 0, listener, line: String::new(), ret: 0, gle: 0 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p.port = p.k32("CreateIoCompletionPort", &[u32::MAX, 0, 0, 0]);
        p
    }

    /// A call as the program's import makes it (INVALID_HANDLE_VALUE
    /// pointer-sized).
    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        if !self.x64 {
            return call32(&self.ctx, &mut self.m, dll, name, args) as u32;
        }
        let args = Args::new(args.iter().map(|&a| if a == u32::MAX { u64::MAX } else { u64::from(a) }).collect(), true);
        let outcome = crate::win32::x64::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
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

    /// WSABUF `i` of the array at WSABUF.
    fn wsabuf(&mut self, i: u32, length: u32, at: u32) {
        let (stride, pointer) = (2 * self.ptr(), self.ptr());
        self.m.write_u32(WSABUF + stride * i, length).unwrap();
        self.m.write_ptr(WSABUF + stride * i + pointer, u64::from(at)).unwrap();
    }

    fn high(&mut self, ov: u32) -> u32 {
        let at = ov + self.ptr();
        self.m.read_ptr(at).unwrap() as u32
    }

    /// A connected guest socket (WSA_FLAG_OVERLAPPED) and its host peer;
    /// bound to the port with `key` (0: not bound).
    fn pair(&mut self, key: u32) -> (u32, TcpStream) {
        let a = self.ws2("WSASocketA", &[2, 1, 6, 0, 0, 1]);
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

    fn overlapped(&mut self, at: u32, event: u32) {
        self.m.write_bytes(at, &[0; 32]).unwrap();
        let place = at + 2 * self.ptr() + 8;
        self.m.write_ptr(place, u64::from(event)).unwrap();
    }

    /// WSARecv into the buffers of these lengths (BUF, then BUF2).
    fn wrecv(&mut self, a: u32, lengths: &[u32], ov: u32) {
        self.wrecv_into(a, lengths, [BUF, BUF2], ov);
    }

    /// WSARecv into buffers of these lengths at these addresses.
    fn wrecv_into(&mut self, a: u32, lengths: &[u32], buffers: [u32; 2], ov: u32) {
        for (i, (&length, at)) in lengths.iter().zip(buffers).enumerate() {
            self.wsabuf(i as u32, length, at);
        }
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_u32(FLAGS, 0).unwrap();
        let ret = self.ws2("WSARecv", &[a, WSABUF, lengths.len() as u32, N, FLAGS, ov, 0]);
        self.ended(ret);
    }

    /// WSASend of these pieces.
    fn wsend(&mut self, a: u32, pieces: &[&str], ov: u32) {
        let mut at = TEXT;
        for (i, piece) in pieces.iter().enumerate() {
            self.m.write_bytes(at, piece.as_bytes()).unwrap();
            self.wsabuf(i as u32, piece.len() as u32, at);
            at += piece.len() as u32;
        }
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_u32(FLAGS, 0).unwrap();
        let ret = self.ws2("WSASend", &[a, WSABUF, pieces.len() as u32, N, 0, ov, 0]);
        self.ended(ret);
    }

    fn ended(&mut self, ret: u32) {
        self.ret = ret as i32;
        self.gle = if ret == 0 { 0 } else { self.ws2("WSAGetLastError", &[]) };
    }

    fn internal(&mut self, ov: u32) -> u32 {
        self.m.read_ptr(ov).unwrap() as u32
    }

    /// The probe's `call_line`.
    fn call_line(&mut self, label: &str, ov: u32) {
        let (n, flags, internal) = (self.m.read_u32(N).unwrap(), self.m.read_u32(FLAGS).unwrap(), self.internal(ov));
        self.line = format!("iocp-{label} ret={} gle={} n={n} flags={flags} internal={internal:#x} ", self.ret, self.gle);
    }

    fn say(&mut self, text: &str) {
        self.line.push_str(text);
    }

    /// The process goes on (the probe's Sleep(100)): the leaves' poll, as
    /// its waits make it. What a peer did is there already (`arrival`),
    /// so one look sees it.
    fn settle(&mut self) {
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
    }

    /// The same, for what is on its way and ends everything under way.
    fn settle_ended(&mut self) {
        arrival::all_ended(&self.ctx, &mut self.m);
    }

    /// The probe's `pkt_line`, against what Windows printed for `label`.
    fn pkt_line(&mut self, label: &str, ov: u32) {
        self.settle();
        let before = self.internal(ov);
        self.say(&format!("before={before:#x} "));
        self.m.write_u32(OUT, DEAD).unwrap();
        self.m.write_ptr(OUT + 8, 0).unwrap();
        self.m.write_ptr(OUT + 16, 0).unwrap();
        let ok = self.k32("GetQueuedCompletionStatus", &[self.port, OUT, OUT + 8, OUT + 16, 0]);
        let error = self.ctx.shared.borrow().last_error;
        let got = self.m.read_ptr(OUT + 16).unwrap() as u32;
        if ok == 0 && got == 0 {
            self.say("pkt none");
        } else {
            let (bytes, key) = (self.m.read_u32(OUT).unwrap(), self.m.read_ptr(OUT + 8).unwrap());
            let (internal, high) = (self.internal(got), self.high(got));
            let same = if got == ov { "same" } else { "other" };
            let error = if ok != 0 { 0 } else { error };
            self.say(&format!("pkt ok={ok} gle={error} bytes={bytes} key={key:#x} ov={same} internal={internal:#x} high={high}"));
        }
        self.check(label);
    }

    fn check(&mut self, label: &str) {
        assert_eq!(self.line, windows(label), "{label}");
        self.line.clear();
    }

    /// WSAGetOverlappedResult without waiting: "result=R gle=G n=N".
    fn result(&mut self, a: u32, ov: u32) -> String {
        self.m.write_u32(N, DEAD).unwrap();
        self.m.write_u32(FLAGS, DEAD).unwrap();
        let ret = self.ws2("WSAGetOverlappedResult", &[a, ov, N, 0, FLAGS]);
        let gle = if ret != 0 { 0 } else { self.ws2("WSAGetLastError", &[]) };
        format!("={ret} gle={gle} n={}", self.m.read_u32(N).unwrap())
    }
}

/// The peer of the guest's `a` sends `text`: there when this returns.
fn send(p: &Probe, a: u32, c: &mut TcpStream, text: &str) {
    c.write_all(text.as_bytes()).unwrap();
    arrival::landed(&p.ctx, a, text.len());
}

/// What the guest sent the peer (a blocking read: it waits for it).
fn drain(c: &mut TcpStream) -> String {
    let mut buffer = [0; 64];
    let n = c.read(&mut buffer).unwrap();
    String::from_utf8_lossy(&buffer[..n]).into_owned()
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

/// A socket bound to a port: data there or to come, a send, two buffers
/// each way, an event, a cancel, the event's low bit, two receives under
/// way, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS, as on Windows.
fn overlapped_receives_and_sends_post_their_packets_as_on_windows(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = Probe::new(x64);
    let (a, mut c) = p.pair(0x11);
    send(&p, a, &mut c, "abc");
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("recv-ready", OV);
    p.pkt_line("recv-ready", OV);
    assert_eq!(p.m.read_bytes(BUF, 3).unwrap(), b"abc");

    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("recv-pending", OV);
    send(&p, a, &mut c, "hello");
    p.pkt_line("recv-pending", OV);
    assert_eq!(p.m.read_bytes(BUF, 5).unwrap(), b"hello");

    p.overlapped(OV, 0);
    p.wsend(a, &["xyz"], OV);
    p.call_line("send", OV);
    p.pkt_line("send", OV);
    assert_eq!(drain(&mut c), "xyz");

    p.overlapped(OV, 0);
    p.wsend(a, &["ab", "cde"], OV);
    p.call_line("send-two-buffers", OV);
    p.pkt_line("send-two-buffers", OV);
    p.line = format!("iocp-send-two-buffers-peer got={}", drain(&mut c));
    p.check("send-two-buffers-peer");

    p.m.write_bytes(BUF, &[0; 64]).unwrap();
    p.m.write_bytes(BUF2, &[0; 64]).unwrap();
    p.overlapped(OV, 0);
    p.wrecv(a, &[2, 64], OV);
    p.call_line("recv-two-buffers", OV);
    send(&p, a, &mut c, "abcdef");
    p.pkt_line("recv-two-buffers", OV);
    let text = |m: &mut Sparse, at: u32| String::from_utf8(m.read_bytes(at, 64).unwrap().into_iter().take_while(|&b| b != 0).collect()).unwrap();
    p.line = format!("iocp-recv-two-buffers-got first={} second={}", text(&mut p.m, BUF), text(&mut p.m, BUF2));
    p.check("recv-two-buffers-got");

    // An event, set before: unset by the call, set when it ends.
    let event = p.k32("CreateEventA", &[0, 1, 0, 0]);
    p.overlapped(OV, event);
    p.k32("SetEvent", &[event]);
    p.wrecv(a, &[64], OV);
    p.call_line("recv-event", OV);
    let at_call = p.k32("WaitForSingleObject", &[event, 0]);
    let result = p.result(a, OV);
    p.say(&format!("event-at-call={at_call} result-at-call{result} "));
    send(&p, a, &mut c, "q");
    p.settle();
    let now = p.k32("WaitForSingleObject", &[event, 0]);
    let result = p.result(a, OV);
    let flags = p.m.read_u32(FLAGS).unwrap();
    p.say(&format!("event={now} result{result} flags={flags} "));
    p.pkt_line("recv-event", OV);

    p.overlapped(OV, event);
    p.wrecv(a, &[64], OV);
    p.call_line("cancel", OV);
    let cancel = p.k32("CancelIoEx", &[a, OV]);
    p.say(&format!("cancel={cancel} "));
    p.pkt_line("cancel", OV);
    let result = p.result(a, OV);
    let now = p.k32("WaitForSingleObject", &[event, 0]);
    p.line = format!("iocp-cancel-result ret{result} event={now}");
    p.check("cancel-result");

    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("cancelio", OV);
    let cancel = p.k32("CancelIo", &[a]);
    p.say(&format!("cancel={cancel} "));
    p.pkt_line("cancelio", OV);

    send(&p, a, &mut c, "e");
    p.overlapped(OV, event | 1);
    p.wrecv(a, &[64], OV);
    p.call_line("recv-event-bit", OV);
    p.pkt_line("recv-event-bit", OV);

    p.overlapped(OV, 0);
    p.overlapped(OV2, 0);
    p.wrecv(a, &[2], OV);
    p.call_line("recv-first-of-two", OV);
    p.check("recv-first-of-two");
    p.wrecv_into(a, &[64], [BUF2, 0], OV2);
    p.call_line("recv-second-of-two", OV2);
    send(&p, a, &mut c, "abcdef");
    p.pkt_line("recv-second-of-two", OV);
    p.line = "iocp-recv-two-next ".into();
    p.pkt_line("recv-two-next", OV2);
    assert_eq!(p.m.read_bytes(BUF, 2).unwrap(), b"ab");
    assert_eq!(p.m.read_bytes(BUF2, 4).unwrap(), b"cdef");

    let modes = p.k32("SetFileCompletionNotificationModes", &[a, 1]);
    p.line = format!("iocp-skip-mode ret={modes}");
    p.check("skip-mode");
    send(&p, a, &mut c, "s");
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("recv-ready-skip", OV);
    p.pkt_line("recv-ready-skip", OV);
    p.overlapped(OV, 0);
    p.wsend(a, &["s"], OV);
    p.call_line("send-skip", OV);
    p.pkt_line("send-skip", OV);
    drain(&mut c);
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("recv-pending-skip", OV);
    send(&p, a, &mut c, "t");
    p.pkt_line("recv-pending-skip", OV);
    p.ws2("closesocket", &[a]);
}

/// The connection ends under a receive: the peer closes (0 bytes), resets
/// (STATUS_CONNECTION_RESET, ERROR_NETNAME_DELETED; calls after fail at
/// once with WSAECONNRESET and post nothing), or the socket is closed
/// (STATUS_CONNECTION_ABORTED, ERROR_CONNECTION_ABORTED), as on Windows.
fn a_receive_the_connection_ends_posts_what_windows_posts(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = Probe::new(x64);
    let (a, c) = p.pair(0x22);
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("graceful", OV);
    c.shutdown(Shutdown::Write).unwrap();
    p.settle_ended();
    p.pkt_line("graceful", OV);
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("recv-after-graceful", OV);
    p.pkt_line("recv-after-graceful", OV);
    p.overlapped(OV, 0);
    p.wsend(a, &["gs"], OV);
    p.call_line("send-after-graceful", OV);
    p.pkt_line("send-after-graceful", OV);
    p.ws2("closesocket", &[a]);

    let (a, c) = p.pair(0x33);
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("reset", OV);
    reset(&mut p, a, c);
    p.pkt_line("reset", OV);
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("recv-after-reset", OV);
    p.pkt_line("recv-after-reset", OV);
    p.overlapped(OV, 0);
    p.wsend(a, &["rs"], OV);
    p.call_line("send-after-reset", OV);
    p.pkt_line("send-after-reset", OV);
    p.ws2("closesocket", &[a]);

    let (a, _c) = p.pair(0x44);
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.call_line("closed-pending", OV);
    p.ws2("closesocket", &[a]);
    p.pkt_line("closed-pending", OV);
}

/// A socket bound to no port: the OVERLAPPED and the event say it all, a
/// reset's WSAGetOverlappedResult WSAECONNRESET, as on Windows.
fn an_unbound_sockets_overlapped_and_event_say_how_it_ended_as_on_windows(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = Probe::new(x64);
    let event = p.k32("CreateEventA", &[0, 1, 0, 0]);
    let (a, mut c) = p.pair(0);
    send(&p, a, &mut c, "u");
    p.overlapped(OV, event);
    p.wrecv(a, &[64], OV);
    p.call_line("unbound-ready", OV);
    let (high, now) = (p.high(OV), p.k32("WaitForSingleObject", &[event, 0]));
    p.say(&format!("high={high} event={now}"));
    p.check("unbound-ready");

    p.overlapped(OV, event);
    p.wrecv(a, &[64], OV);
    p.call_line("unbound-pending", OV);
    send(&p, a, &mut c, "uv");
    p.settle();
    let (internal, high, now) = (p.internal(OV), p.high(OV), p.k32("WaitForSingleObject", &[event, 0]));
    p.say(&format!("internal={internal:#x} high={high} event={now}"));
    p.check("unbound-pending");

    p.overlapped(OV, 0);
    p.wsend(a, &["us"], OV);
    p.call_line("unbound-send", OV);
    let high = p.high(OV);
    p.say(&format!("high={high}"));
    p.check("unbound-send");
    drain(&mut c);

    p.overlapped(OV, event);
    p.wrecv(a, &[64], OV);
    p.call_line("unbound-reset", OV);
    reset(&mut p, a, c);
    p.settle();
    let (internal, now) = (p.internal(OV), p.k32("WaitForSingleObject", &[event, 0]));
    let result = p.result(a, OV);
    p.say(&format!("internal={internal:#x} event={now} result{result}"));
    p.check("unbound-reset");
    p.ws2("closesocket", &[a]);
}

/// BindIoCompletionCallback of a socket: no port's packet is left for a
/// thread to take, and the OVERLAPPED's status, which the callback is
/// given, is what Windows' callback was given.
fn a_pool_bound_sockets_io_ends_with_the_status_windows_calls_back_with(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    let status = |label: &str| {
        let line = windows(label);
        let internal = line.split(" internal=").nth(1).unwrap();
        u32::from_str_radix(internal.trim_start_matches("0x"), 16).unwrap()
    };
    let mut p = Probe::new(x64);
    let bind = |p: &mut Probe, a: u32, label: &str| {
        let ret = p.k32("BindIoCompletionCallback", &[a, 0x0040_1000, 0]);
        p.line = format!("iocp-{label} ret={ret} gle=0");
        p.check(label);
    };
    let (a, mut c) = p.pair(0);
    bind(&mut p, a, "pool-bind");
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    assert_eq!((p.ret, p.gle), (-1, 997));
    send(&p, a, &mut c, "pool");
    p.settle();
    assert_eq!((p.internal(OV), p.high(OV)), (status("pool-recv"), 4));
    p.overlapped(OV, 0);
    p.wsend(a, &["ps"], OV);
    assert_eq!((p.ret, p.internal(OV)), (0, status("pool-send")));
    drain(&mut c);
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.k32("CancelIoEx", &[a, OV]);
    assert_eq!(p.internal(OV), status("pool-cancel"));
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    c.shutdown(Shutdown::Write).unwrap();
    p.settle_ended();
    p.settle();
    assert_eq!(p.internal(OV), status("pool-graceful"));
    p.ws2("closesocket", &[a]);

    let (a, c) = p.pair(0);
    bind(&mut p, a, "pool-bind2");
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    reset(&mut p, a, c);
    p.settle();
    assert_eq!(p.internal(OV), status("pool-reset"));
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    assert_eq!(format!("ret=0 gle={} cb none", p.gle), windows("pool-after-reset").trim_start_matches("iocp-pool-after-reset "));
    p.ws2("closesocket", &[a]);

    let (a, _c) = p.pair(0);
    bind(&mut p, a, "pool-bind3");
    p.overlapped(OV, 0);
    p.wrecv(a, &[64], OV);
    p.ws2("closesocket", &[a]);
    assert_eq!(p.internal(OV), status("pool-closed-pending"));
    // None of it was left in a port for a thread to take.
    let ok = p.k32("GetQueuedCompletionStatus", &[p.port, OUT, OUT + 4, OUT + 8, 0]);
    assert_eq!(ok, 0);
}

#[test]
fn overlapped_receives_and_sends_post_their_packets_as_on_windows_32() {
    overlapped_receives_and_sends_post_their_packets_as_on_windows(false);
}

#[test]
fn overlapped_receives_and_sends_post_their_packets_as_on_windows_64() {
    overlapped_receives_and_sends_post_their_packets_as_on_windows(true);
}

#[test]
fn a_receive_the_connection_ends_posts_what_windows_posts_32() {
    a_receive_the_connection_ends_posts_what_windows_posts(false);
}

#[test]
fn a_receive_the_connection_ends_posts_what_windows_posts_64() {
    a_receive_the_connection_ends_posts_what_windows_posts(true);
}

#[test]
fn an_unbound_sockets_overlapped_and_event_say_how_it_ended_as_on_windows_32() {
    an_unbound_sockets_overlapped_and_event_say_how_it_ended_as_on_windows(false);
}

#[test]
fn an_unbound_sockets_overlapped_and_event_say_how_it_ended_as_on_windows_64() {
    an_unbound_sockets_overlapped_and_event_say_how_it_ended_as_on_windows(true);
}

#[test]
fn a_pool_bound_sockets_io_ends_with_the_status_windows_calls_back_with_32() {
    a_pool_bound_sockets_io_ends_with_the_status_windows_calls_back_with(false);
}

#[test]
fn a_pool_bound_sockets_io_ends_with_the_status_windows_calls_back_with_64() {
    a_pool_bound_sockets_io_ends_with_the_status_windows_calls_back_with(true);
}
