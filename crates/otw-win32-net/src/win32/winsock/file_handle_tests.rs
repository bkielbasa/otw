//! A socket as a file handle (#1529): `bind1246.c sock1529` replayed in a
//! 32-bit and a 64-bit process, the socket's peer a host socket of a
//! loopback TCP pair, line for line against what Windows printed. KERNEL32's
//! calls go in as a program's do (`SystemCalls::call`).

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
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/bind1246-windows.txt");

const OV: u32 = 0x6000;
const N: u32 = 0x6200;
const OUT: u32 = 0x6300;
const ADDRESS: u32 = 0x6400;
const BUF: u32 = 0x7000;
const TEXT: u32 = 0x7200;
const BEEF: u32 = 0xbeef;
const DEAD: u32 = 0xdead;

/// What Windows printed for `label`.
fn windows(label: &str) -> &'static str {
    let prefix = format!("sock-{label} ");
    WINDOWS.lines().find(|line| line.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"))
}

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    listener: TcpListener,
    event: u64,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, listener: TcpListener::bind("127.0.0.1:0").unwrap(), event: 0 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p.event = p.k32("CreateEventA", &[0, 1, 0, 0]).0;
        p
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap().value
    }

    fn wsa_error(&self) -> u32 {
        self.ctx.shared.borrow().ext.get::<super::WinSockState>().last_error
    }

    /// KERNEL32's `name`, the last error 0xbeef before: its value and the
    /// last error after.
    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = BEEF;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, BEEF).unwrap();
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        let error = if self.x64 { self.m.read_u32(teb + crate::win32::native::TEB_LAST_ERROR).unwrap() } else { self.ctx.shared.borrow().last_error };
        (value, error)
    }

    /// A connected guest socket (WSASocket's `flags`) and its host peer.
    fn pair(&mut self, flags: u32) -> (u32, TcpStream) {
        let a = self.ws2("WSASocketA", &[2, 1, 6, 0, 0, flags]);
        let port = self.listener.local_addr().unwrap().port();
        self.address(port);
        assert_eq!(self.ws2("connect", &[a, ADDRESS, 16]), 0);
        let (c, _) = self.listener.accept().unwrap();
        (a, c)
    }

    fn address(&mut self, port: u16) {
        let mut address = vec![2, 0];
        address.extend(port.to_be_bytes());
        address.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &address).unwrap();
    }

    /// An OVERLAPPED at OV with `event` (0: none).
    fn overlapped(&mut self, event: u64) {
        self.m.write_bytes(OV, &[0; 32]).unwrap();
        let _ = self.m.write_ptr(OV + if self.x64 { 24 } else { 16 }, event);
    }

    /// The probe's `ov_tail`.
    fn ov_tail(&mut self, ov: bool) -> String {
        if !ov {
            return String::new();
        }
        let size = self.m.ptr_size();
        let (internal, high) = (self.m.read_ptr(OV).unwrap(), self.m.read_ptr(OV + size).unwrap());
        let event = self.m.read_ptr(OV + if self.x64 { 24 } else { 16 }).unwrap();
        let state = if event == 0 { 999 } else { self.k32("WaitForSingleObject", &[event, 0]).0 };
        format!(" internal={internal:#x} high={high} event={state}")
    }

    /// The probe's `rf`: ReadFile into BUF.
    fn rf(&mut self, label: &str, s: u32, length: u32, ov: bool) {
        self.m.write_bytes(BUF, &[0; 64]).unwrap();
        self.m.write_u32(N, DEAD).unwrap();
        let started = Instant::now();
        let (ret, gle) = self.k32("ReadFile", &[u64::from(s), u64::from(BUF), u64::from(length), u64::from(N), if ov { u64::from(OV) } else { 0 }]);
        let waited = u8::from(started.elapsed() >= Duration::from_millis(150));
        let n = self.m.read_u32(N).unwrap();
        let got = if ret != 0 { self.text(BUF) } else { String::new() };
        let tail = self.ov_tail(ov);
        assert_eq!(format!("sock-{label} ret={ret} gle={gle} n={n} got={got} waited={waited}{tail}"), windows(label), "{label}");
    }

    /// The probe's `wf`: WriteFile of `text`.
    fn wf(&mut self, label: &str, s: u32, text: &str, ov: bool) {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        self.m.write_u32(N, DEAD).unwrap();
        let (ret, gle) = self.k32("WriteFile", &[u64::from(s), u64::from(TEXT), text.len() as u64, u64::from(N), if ov { u64::from(OV) } else { 0 }]);
        let n = self.m.read_u32(N).unwrap();
        let tail = self.ov_tail(ov);
        assert_eq!(format!("sock-{label} ret={ret} gle={gle} n={n}{tail}"), windows(label), "{label}");
    }

    /// The probe's `result`: GetOverlappedResult without waiting.
    fn result(&mut self, label: &str, s: u32) {
        settle();
        self.m.write_u32(N, DEAD).unwrap();
        let (ret, gle) = self.k32("GetOverlappedResult", &[u64::from(s), u64::from(OV), u64::from(N), 0]);
        let gle = if ret != 0 { 0 } else { gle };
        let n = self.m.read_u32(N).unwrap();
        let got = if ret != 0 { self.text(BUF) } else { String::new() };
        let tail = self.ov_tail(true);
        assert_eq!(format!("sock-{label} ret={ret} gle={gle} n={n} got={got}{tail}"), windows(label), "{label}");
    }

    fn text(&mut self, at: u32) -> String {
        let bytes = self.m.read_bytes(at, 64).unwrap();
        String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(64)]).into_owned()
    }

    /// The probe's `handle_calls`.
    fn handle_calls(&mut self, label: &str, s: u32) {
        let s = u64::from(s);
        let (kind, gle) = self.k32("GetFileType", &[s]);
        self.m.write_u32(OUT, DEAD).unwrap();
        let (info, _) = self.k32("GetHandleInformation", &[s, u64::from(OUT)]);
        let flags = self.m.read_u32(OUT).unwrap();
        assert_eq!(format!("sock-{label} type={kind} gle={gle} info={info} flags={flags}"), windows(label), "{label}");
        let (ret, gle) = self.k32("FlushFileBuffers", &[s]);
        assert_eq!(format!("sock-{label}-flush ret={ret} gle={gle}"), windows(&format!("{label}-flush")));
        self.m.write_u32(OUT, DEAD).unwrap();
        let (low, gle) = self.k32("GetFileSize", &[s, u64::from(OUT)]);
        let high = self.m.read_u32(OUT).unwrap();
        self.m.write_bytes(OUT, &0x1234u64.to_le_bytes()).unwrap();
        let (ex, gle_ex) = self.k32("GetFileSizeEx", &[s, u64::from(OUT)]);
        let size = u64::from_le_bytes(self.m.read_bytes(OUT, 8).unwrap().try_into().unwrap());
        assert_eq!(format!("sock-{label}-size ret={low:#x} gle={gle} high={high:#x} ex={ex} gle={gle_ex} size={size:#x}"), windows(&format!("{label}-size")));
        let (low, gle) = self.k32("SetFilePointer", &[s, 0, 0, 1]); // FILE_CURRENT
        assert_eq!(format!("sock-{label}-seek ret={low:#x} gle={gle}"), windows(&format!("{label}-seek")));
    }

    fn information(&mut self, handle: u64) -> u32 {
        self.m.write_u32(OUT, DEAD).unwrap();
        assert_eq!(self.k32("GetHandleInformation", &[handle, u64::from(OUT)]).0, 1);
        self.m.read_u32(OUT).unwrap()
    }

    /// DuplicateHandle in the process: the copy.
    fn duplicate(&mut self, s: u32, inherit: u64) -> (u64, u32) {
        let _ = self.m.write_ptr(OUT + 8, 0);
        let me = if self.x64 { u64::MAX } else { u64::from(u32::MAX) };
        let (ret, _) = self.k32("DuplicateHandle", &[me, u64::from(s), me, u64::from(OUT + 8), 0, inherit, 2]); // DUPLICATE_SAME_ACCESS
        (ret, self.m.read_ptr(OUT + 8).unwrap() as u32)
    }

    /// `send` of `text`: "ret=R gle=G".
    fn send(&mut self, s: u32, text: &str) -> String {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        let ret = self.ws2("send", &[s, TEXT, text.len() as u32, 0]) as i32;
        let gle = if ret < 0 { self.wsa_error() } else { 0 };
        format!("ret={ret} gle={gle}")
    }
}

/// The receives under way tried again (the probe's Sleep(100)).
fn settle() {
    std::thread::sleep(Duration::from_millis(30));
}

fn send(c: &mut TcpStream, text: &str) {
    c.write_all(text.as_bytes()).unwrap();
    settle();
}

/// `text` sent to the peer 200 ms from now (None: its sending shut down).
fn later(c: &TcpStream, text: Option<&'static str>) -> std::thread::JoinHandle<()> {
    let mut c = c.try_clone().unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        match text {
            Some(text) => c.write_all(text.as_bytes()).unwrap(),
            None => c.shutdown(Shutdown::Write).unwrap(),
        }
    })
}

/// The probe's `peer`: what the host peer receives within a second.
fn peer(label: &str, c: &mut TcpStream) {
    c.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let mut buffer = [0; 64];
    let line = match c.read(&mut buffer) {
        Ok(n) => format!("ret={n} gle=0 got={}", String::from_utf8_lossy(&buffer[..n])),
        Err(_) => "ret=-1 gle=10060 got=".to_owned(),
    };
    assert_eq!(format!("sock-{label} {line}"), windows(label), "{label}");
}

/// The peer resets the connection (SO_LINGER 0): closed with bytes it
/// never read.
fn reset(p: &mut Probe, a: u32, c: TcpStream) {
    p.send(a, "x");
    std::thread::sleep(Duration::from_millis(20));
    drop(c);
    std::thread::sleep(Duration::from_millis(20));
}

/// GetFileType, Get/SetHandleInformation, FlushFileBuffers, GetFileSize(Ex)
/// and SetFilePointer of a socket made each way, an accepted one, a
/// listener, as on Windows.
#[test]
fn a_sockets_handle_calls_answer_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (made, _c) = p.pair(1);
        p.handle_calls("made", made);
        let (sync, _d) = p.pair(0);
        p.handle_calls("sync", sync);
        let noinherit = p.ws2("WSASocketA", &[2, 1, 6, 0, 0, 0x81]);
        p.handle_calls("noinherit", noinherit);
        // A listener of the guest's and the socket it accepts.
        let listener = p.ws2("socket", &[2, 1, 6]);
        p.address(0);
        assert_eq!(p.ws2("bind", &[listener, ADDRESS, 16]), 0);
        assert_eq!(p.ws2("listen", &[listener, 5]), 0);
        p.m.write_u32(OUT, 16).unwrap();
        assert_eq!(p.ws2("getsockname", &[listener, ADDRESS, OUT]), 0);
        let port = u16::from_be_bytes(p.m.read_bytes(ADDRESS + 2, 2).unwrap().try_into().unwrap());
        let _e = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let accepted = p.ws2("accept", &[listener, 0, 0]);
        p.handle_calls("accepted", accepted);
        p.handle_calls("listener", listener);
        let a = u64::from(accepted);
        let cleared = p.k32("SetHandleInformation", &[a, 1, 0]).0;
        let flags = p.information(a);
        p.k32("SetHandleInformation", &[a, 1, 1]);
        let back = p.information(a);
        assert_eq!(format!("sock-set-info ret={cleared} flags={flags} back={back}"), windows("set-info"));
    }
}

/// ReadFile and WriteFile of an overlapped socket: without an OVERLAPPED
/// ERROR_INVALID_PARAMETER at once, blocking or not; with one done in the
/// call, pending, ended by data or a reset, as on Windows.
#[test]
fn an_overlapped_sockets_reads_and_writes_need_an_overlapped_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (a, mut c) = p.pair(1);
        send(&mut c, "abc");
        p.rf("read-ready", a, 64, false);
        p.rf("read-wait", a, 64, false);
        p.rf("read-short", a, 4, false);
        p.rf("read-zero", a, 0, false);
        p.wf("write", a, "wx", false);
        peer("write-peer", &mut c);
        p.wf("write-zero", a, "", false);

        // With an OVERLAPPED and an event (set before), no port. (What the
        // reads without one left there comes too.)
        send(&mut c, "lateabcdefzov");
        let event = p.event;
        p.overlapped(event);
        p.k32("SetEvent", &[event]);
        p.rf("ov-read-ready", a, 64, true);
        p.overlapped(event);
        p.rf("ov-read-pending", a, 64, true);
        send(&mut c, "pq");
        p.result("ov-read-result", a);
        p.overlapped(event);
        p.wf("ov-write", a, "ow", true);
        peer("ov-write-peer", &mut c);
        p.overlapped(0);
        p.rf("ov-read-noevent", a, 64, true);
        send(&mut c, "w");
        settle();
        crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);

        // Non-blocking: the same.
        p.m.write_u32(OUT, 1).unwrap();
        assert_eq!(p.ws2("ioctlsocket", &[a, 0x8004_667E, OUT]), 0); // FIONBIO
        p.rf("nb-read", a, 64, false);
        p.overlapped(event);
        p.rf("nb-ov-read", a, 64, true);
        send(&mut c, "nb");
        p.result("nb-ov-result", a);
        p.wf("nb-write", a, "nw", false);
        peer("nb-write-peer", &mut c);
        p.ws2("closesocket", &[a]);

        // A read pending when the peer resets.
        let (a, c) = p.pair(1);
        p.overlapped(event);
        p.rf("ov-read-to-reset", a, 64, true);
        reset(&mut p, a, c);
        p.result("ov-read-reset-result", a);
        p.ws2("closesocket", &[a]);
    }
}

/// ReadFile and WriteFile of a socket made without overlapped I/O wait,
/// with an OVERLAPPED or not, non-blocking or not, as on Windows: the
/// data, the peer's shutdown (0), a reset (ERROR_NETNAME_DELETED, and
/// after).
#[test]
fn a_synchronous_sockets_reads_and_writes_wait_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let event = p.event;
        let (s, mut c) = p.pair(0);
        send(&mut c, "sy");
        p.rf("sync-read", s, 64, false);
        send(&mut c, "so");
        p.overlapped(event);
        p.rf("sync-ov-read-ready", s, 64, true);
        p.overlapped(event);
        let t = later(&c, Some("sl"));
        p.rf("sync-ov-read-wait", s, 64, true);
        t.join().unwrap();
        p.overlapped(event);
        p.wf("sync-ov-write", s, "sw", true);
        peer("sync-ov-write-peer", &mut c);
        let t = later(&c, Some("lw"));
        p.rf("sync-read-wait", s, 64, false);
        t.join().unwrap();
        send(&mut c, "abcdef");
        p.rf("sync-read-short", s, 4, false);
        p.rf("sync-read-rest", s, 64, false);
        send(&mut c, "z");
        p.rf("sync-read-zero", s, 0, false);
        p.rf("sync-read-after-zero", s, 64, false);
        p.wf("sync-write", s, "wy", false);
        peer("sync-write-peer", &mut c);
        p.wf("sync-write-zero", s, "", false);
        p.m.write_u32(OUT, 1).unwrap();
        assert_eq!(p.ws2("ioctlsocket", &[s, 0x8004_667E, OUT]), 0); // FIONBIO
        let t = later(&c, Some("x"));
        p.rf("sync-nb-read", s, 64, false);
        t.join().unwrap();
        p.overlapped(event);
        let t = later(&c, Some("y"));
        p.rf("sync-nb-ov-read", s, 64, true);
        t.join().unwrap();
        p.wf("sync-nb-write", s, "nv", false);
        peer("sync-nb-write-peer", &mut c);
        // Still non-blocking for WinSock.
        assert_eq!(p.ws2("recv", &[s, BUF, 64, 0]), u32::MAX);
        assert_eq!(p.wsa_error(), 10035);
        p.m.write_u32(OUT, 0).unwrap();
        p.ws2("ioctlsocket", &[s, 0x8004_667E, OUT]);
        let t = later(&c, None);
        p.rf("sync-read-graceful", s, 64, false);
        t.join().unwrap();
        p.rf("sync-read-after-graceful", s, 64, false);
        p.wf("sync-write-after-graceful", s, "g", false);
        peer("sync-write-after-graceful-peer", &mut c);
        p.ws2("closesocket", &[s]);

        let (s, c) = p.pair(0);
        reset(&mut p, s, c);
        p.rf("sync-read-reset", s, 64, false);
        p.rf("sync-read-after-reset", s, 64, false);
        p.wf("sync-write-after-reset", s, "r", false);
        p.ws2("closesocket", &[s]);
    }
}

/// ReadFile and WriteFile of a socket bound to a completion port
/// (`bind1246.c iocp1517`): the read pends and posts its packet when the
/// data comes, the write is done in the call and posts its own, as on
/// Windows.
#[test]
fn a_bound_sockets_readfile_and_writefile_post_their_packets_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let invalid = if x64 { u64::MAX } else { u64::from(u32::MAX) };
        let port = p.k32("CreateIoCompletionPort", &[invalid, 0, 0, 0]).0;
        let (a, mut c) = p.pair(1);
        assert_eq!(p.k32("CreateIoCompletionPort", &[u64::from(a), port, 0x11, 0]).0, port);
        let size = p.m.ptr_size();
        let packet = |p: &mut Probe| {
            settle();
            crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);
            let before = p.m.read_ptr(OV).unwrap();
            p.m.write_bytes(OUT, &[0; 24]).unwrap();
            let (ok, gle) = p.k32("GetQueuedCompletionStatus", &[port, u64::from(OUT), u64::from(OUT + 8), u64::from(OUT + 16), 0]);
            let (bytes, key, got) = (p.m.read_u32(OUT).unwrap(), p.m.read_ptr(OUT + 8).unwrap(), p.m.read_ptr(OUT + 16).unwrap() as u32);
            let (internal, high) = (p.m.read_ptr(got).unwrap(), p.m.read_ptr(got + size).unwrap());
            let (gle, same) = (if ok != 0 { 0 } else { gle }, if got == OV { "same" } else { "other" });
            format!("before={before:#x} pkt ok={ok} gle={gle} bytes={bytes} key={key:#x} ov={same} internal={internal:#x} high={high}")
        };
        for (label, read) in [("readfile", true), ("writefile", false)] {
            p.overlapped(0);
            let name = if read { "ReadFile" } else { "WriteFile" };
            p.m.write_bytes(TEXT, b"wf").unwrap();
            let (ret, gle) = p.k32(name, &[u64::from(a), u64::from(if read { BUF } else { TEXT }), if read { 64 } else { 2 }, 0, u64::from(OV)]);
            let gle = if ret != 0 { 0 } else { gle };
            let internal = p.m.read_ptr(OV).unwrap();
            if read {
                send(&mut c, "rf");
            }
            let line = format!("iocp-{label} ret={ret} gle={gle} n=57005 flags=0 internal={internal:#x} {}", packet(&mut p));
            let windows = WINDOWS.lines().find(|line| line.starts_with(&format!("iocp-{label} "))).unwrap();
            assert_eq!(line, windows, "{label}");
        }
        assert_eq!(p.m.read_bytes(BUF, 2).unwrap(), b"rf");
        peer_gets(&mut c, "wf");
    }
}

fn peer_gets(c: &mut TcpStream, text: &str) {
    c.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let mut buffer = [0; 64];
    let n = c.read(&mut buffer).unwrap();
    assert_eq!(&buffer[..n], text.as_bytes());
}

/// DuplicateHandle in the process: a copy that works as the socket,
/// either closed leaving the other; CloseHandle beside closesocket, as on
/// Windows.
#[test]
fn a_sockets_copies_and_closehandle_work_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (a, mut c) = p.pair(1);
        let (ret, d) = p.duplicate(a, 0);
        let (kind, _) = p.k32("GetFileType", &[u64::from(d)]);
        let flags = p.information(u64::from(d));
        assert_eq!(format!("sock-dup ret={ret} other={} type={kind} flags={flags}", u8::from(d != a)), windows("dup"));
        assert_eq!(format!("sock-dup-send {}", p.send(d, "dd")), windows("dup-send"));
        peer("dup-send-peer", &mut c);
        send(&mut c, "dr");
        p.m.write_bytes(BUF, &[0; 64]).unwrap();
        let r = p.ws2("recv", &[d, BUF, 63, 0]);
        assert_eq!(format!("sock-dup-recv ret={r} got={}", p.text(BUF)), windows("dup-recv"));
        p.m.write_u32(OUT, 16).unwrap();
        let r = p.ws2("getsockname", &[d, ADDRESS, OUT]);
        let mine = p.m.read_bytes(ADDRESS, 8).unwrap();
        p.ws2("getsockname", &[a, ADDRESS, OUT]);
        assert_eq!(format!("sock-dup-name ret={r} same={}", u8::from(mine == p.m.read_bytes(ADDRESS, 8).unwrap())), windows("dup-name"));
        p.rf("dup-readfile", d, 64, false);
        assert_eq!(format!("sock-dup-closesocket-original ret={}", p.ws2("closesocket", &[a])), windows("dup-closesocket-original"));
        assert_eq!(format!("sock-dup-after-original {}", p.send(d, "da")), windows("dup-after-original"));
        peer("dup-after-original-peer", &mut c);
        assert_eq!(format!("sock-original-after-close {}", p.send(a, "x")), windows("original-after-close"));
        // (The value closed is no handle either.)
        assert_eq!(p.k32("GetFileType", &[u64::from(a)]), (0, 6));
        let (ret, gle) = p.k32("CloseHandle", &[u64::from(d)]);
        assert_eq!(format!("sock-dup-closehandle ret={ret} gle={gle}"), windows("dup-closehandle"));
        assert_eq!(format!("sock-after-closehandle {}", p.send(d, "x")), windows("after-closehandle"));
        let r = p.ws2("closesocket", &[d]) as i32;
        assert_eq!(format!("sock-closesocket-after-closehandle ret={r} gle=0"), windows("closesocket-after-closehandle"));
        // The socket itself is closed: its peer reads the end.
        c.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        assert_eq!(c.read(&mut [0; 8]).unwrap(), 0);

        let (a, _c) = p.pair(1);
        p.ws2("closesocket", &[a]);
        let (ret, gle) = p.k32("CloseHandle", &[u64::from(a)]);
        assert_eq!(format!("sock-closehandle-after-closesocket ret={ret} gle={gle}"), windows("closehandle-after-closesocket"));

        // An inherited copy; the original closed by CloseHandle.
        let (a, mut c) = p.pair(1);
        let (ret, d) = p.duplicate(a, 1);
        assert_eq!(format!("sock-dup-inherit ret={ret} flags={}", p.information(u64::from(d))), windows("dup-inherit"));
        assert_eq!(format!("sock-closehandle-original ret={}", p.k32("CloseHandle", &[u64::from(a)]).0), windows("closehandle-original"));
        assert_eq!(format!("sock-dup-after-closehandle {}", p.send(d, "ci")), windows("dup-after-closehandle"));
        peer("dup-after-closehandle-peer", &mut c);
        p.ws2("closesocket", &[d]);
        peer("dup-closed-peer", &mut c);

        // CloseHandle of the socket itself; closesocket after it 0 once.
        let (s, mut c) = p.pair(0);
        let (ret, gle) = p.k32("CloseHandle", &[u64::from(s)]);
        assert_eq!(format!("sock-sync-closehandle ret={ret} gle={gle}"), windows("sync-closehandle"));
        peer("sync-closehandle-peer", &mut c);
        let first = p.ws2("closesocket", &[s]) as i32;
        let again = p.ws2("closesocket", &[s]) as i32;
        let line = format!("sock-sync-closesocket-after ret={first} gle=0 again={again} gle={}", p.wsa_error());
        assert_eq!(line, windows("sync-closesocket-after"));
    }
}

/// A copy is the socket in the extension functions too (#1531's AcceptEx,
/// ConnectEx and DisconnectEx come in through `dispatch` as well): both of
/// AcceptEx's sockets, the listener and the one it connects, and
/// DisconnectEx's.
#[test]
fn a_copy_is_the_socket_in_the_extension_functions() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let handles = super::Handles { copies: [(0x900, 0x100), (0x904, 0x104)].into_iter().collect(), ..Default::default() };
    *ctx.shared.borrow_mut().ext.get_mut::<super::Handles>() = handles;
    let accept = [0x900, 0x904, 0x5000, 0, 32, 32, OUT, OV];
    let own = super::enter(&ctx, &mut memory, "AcceptEx", &accept, 8).ok().flatten().unwrap();
    assert_eq!(own, [0x100, 0x104, 0x5000, 0, 32, 32, OUT, OV]);
    // Only the copy among them is changed; a socket itself stays.
    let own = super::enter(&ctx, &mut memory, "AcceptEx", &[0x100, 0x904, 0, 0, 0, 0, 0, OV], 8).ok().flatten().unwrap();
    assert_eq!(own[..2], [0x100, 0x104]);
    assert!(super::enter(&ctx, &mut memory, "AcceptEx", &[0x100, 0x104, 0, 0, 0, 0, 0, OV], 8).unwrap().is_none());
    let own = super::enter(&ctx, &mut memory, "DisconnectEx", &[0x904, OV, 0, 0], 4).ok().flatten().unwrap();
    assert_eq!(own, [0x104, OV, 0, 0]);
    let own = super::enter(&ctx, &mut memory, "ConnectEx", &[0x900, ADDRESS, 16, 0, 0, 0, OV], 7).ok().flatten().unwrap();
    assert_eq!(own[0], 0x100);
}

/// SetFilePointerEx of a synchronous socket (at 0, as its SetFilePointer
/// is, `sock-sync-seek`) writes its new position, 0, where the program's
/// pointer is: a 64-bit program's call is (socket, distance, &new
/// position, method), a 32-bit one's has the distance in two halves
/// (#2094: a 64-bit one's position was written at its method, 1, and its
/// own pointer kept what it had).
#[test]
fn a_synchronous_sockets_set_file_pointer_ex_writes_the_programs_position() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (s, _c) = p.pair(0);
        p.m.write_bytes(OUT, &[0xAA; 8]).unwrap();
        let args: Vec<u64> = if x64 { vec![u64::from(s), 0, u64::from(OUT), 1] } else { vec![u64::from(s), 0, 0, u64::from(OUT), 1] };
        assert_eq!(p.k32("SetFilePointerEx", &args).0, 1, "x64={x64}");
        assert_eq!(p.m.read_bytes(OUT, 8), Some(vec![0; 8]), "x64={x64}");
    }
}
