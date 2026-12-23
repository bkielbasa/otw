//! `bind1246.c dup1553` replayed in a 32-bit and a 64-bit process, line for
//! line against what Windows printed (the `dup-` and `fobj-` lines of
//! `bind1246-windows.txt`, a 32-bit process's own sizes in
//! `testdata/dup1553-x86-windows.txt`): a socket's copy in select's sets,
//! WSAAsyncSelect and a completion port (#1553); waits on a socket's handle
//! and its object's name (#1552). The socket's peer is a host socket of a
//! loopback TCP pair; KERNEL32's and NTDLL's calls go in as a program's do.
//! Round `ms1665`'s `ms-wf-` lines (`testdata/ms1665-windows.txt`): what
//! WriteFile does to the file object (#1597).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use super::super::tests::outbound_sockets_permitted;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/bind1246-windows.txt");
const WINDOWS_X86: &str = include_str!("testdata/dup1553-x86-windows.txt");

const OV: u32 = 0x6000;
const OV2: u32 = 0x6080;
const OUT: u32 = 0x6300;
const ADDRESS: u32 = 0x6400;
const SET: u32 = 0x6800;
const TIMEVAL: u32 = 0x6c00;
const WSABUF: u32 = 0x6d00;
const BUF: u32 = 0x7000;
const TEXT: u32 = 0x7200;
const INFO: u32 = 0x8000;
const DEAD: u64 = 0xdead;
const WM_USER: u32 = 0x400;

/// What Windows printed for `label` (`dup-...` or `fobj-...`) in a process
/// of this kind.
fn windows(x64: bool, label: &str) -> &'static str {
    let prefix = format!("{label} ");
    let find = |text: &'static str| text.lines().find(|line| line.starts_with(&prefix));
    (if x64 { None } else { find(WINDOWS_X86) }).or_else(|| find(WINDOWS)).unwrap_or_else(|| panic!("{label}"))
}

/// `line` is what Windows printed for its label.
fn check(x64: bool, line: String) {
    let label = line.split(' ').next().unwrap().to_owned();
    assert_eq!(line, windows(x64, &label), "{label} ({})", if x64 { "x64" } else { "x86" });
}

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    listener: TcpListener,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, listener: TcpListener::bind("127.0.0.1:0").unwrap() };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p
    }

    fn check(&self, line: String) {
        check(self.x64, line);
    }

    fn read_u16(&mut self, at: u32) -> u16 {
        let bytes = self.m.read_bytes(at, 2).unwrap();
        u16::from_le_bytes([bytes[0], bytes[1]])
    }

    fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap().value
    }

    fn wsa_error(&self) -> u32 {
        self.ctx.shared.borrow().ext.get::<super::WinSockState>().last_error
    }

    /// `dll`'s `name`: its value and the last error after.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        let teb = self.m.current_tib();
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        let error = if self.x64 { self.m.read_u32(teb + crate::win32::native::TEB_LAST_ERROR).unwrap() } else { self.ctx.shared.borrow().last_error };
        (value, error)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("KERNEL32.dll", name, args)
    }

    fn set_error(&mut self, error: u32) {
        self.ctx.shared.borrow_mut().last_error = error;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, error).unwrap();
    }

    /// A connected overlapped guest socket and its host peer.
    fn pair(&mut self) -> (u32, TcpStream) {
        let a = self.ws2("socket", &[2, 1, 6]);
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

    /// DuplicateHandle in the process: the copy.
    fn copy(&mut self, s: u32) -> u32 {
        let me = if self.x64 { u64::MAX } else { u64::from(u32::MAX) };
        let _ = self.m.write_ptr(OUT + 8, 0);
        assert_eq!(self.k32("DuplicateHandle", &[me, u64::from(s), me, u64::from(OUT + 8), 0, 0, 2]).0, 1);
        self.m.read_ptr(OUT + 8).unwrap() as u32
    }

    /// An OVERLAPPED at `at` with `event` (0: none).
    fn overlapped(&mut self, at: u32, event: u64) {
        self.m.write_bytes(at, &[0; 32]).unwrap();
        let _ = self.m.write_ptr(at + if self.x64 { 24 } else { 16 }, event);
    }

    /// The probe's `d_io`: WSARecv into BUF (`receive`) or WSASend of "dw"
    /// with the OVERLAPPED at `ov` (0: none): 0, or the WinSock error.
    fn io(&mut self, s: u32, receive: bool, ov: u32) -> u32 {
        self.m.write_bytes(BUF, &[0; 64]).unwrap();
        self.m.write_bytes(TEXT, b"dw").unwrap();
        self.m.write_u32(WSABUF, if receive { 64 } else { 2 }).unwrap();
        let _ = self.m.write_ptr(WSABUF + if self.x64 { 8 } else { 4 }, u64::from(if receive { BUF } else { TEXT }));
        self.m.write_u32(OUT + 32, 0).unwrap();
        let name = if receive { "WSARecv" } else { "WSASend" };
        let flags = if receive { OUT + 32 } else { 0 };
        let r = self.ws2(name, &[s, WSABUF, 1, OUT + 36, flags, ov, 0]);
        if r == 0 {
            0
        } else {
            self.wsa_error()
        }
    }

    /// WaitForSingleObject(`s`, `ms`).
    fn wait(&mut self, s: u32, ms: u64) -> u64 {
        self.k32("WaitForSingleObject", &[u64::from(s), ms]).0
    }

    /// The probe's `D_STEP`.
    fn step(&mut self, label: &str, s: u32, call: impl FnOnce(&mut Probe) -> i64) {
        let before = self.wait(s, 0);
        let r = call(self);
        let after = self.wait(s, 0);
        check(self.x64, format!("fobj-{label} before={before} ret={r} after={after}"));
    }

    /// The probe's `d_pkt` (no wait: what has come is there).
    fn packet(&mut self, label: &str, port: u64, mine: u32) {
        settle();
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
        let _ = self.m.write_ptr(OUT, DEAD);
        let _ = self.m.write_ptr(OUT + 8, DEAD);
        let _ = self.m.write_ptr(OUT + 16, 0);
        self.m.write_u32(OUT, DEAD as u32).unwrap();
        self.set_error(0);
        let (r, e) = self.k32("GetQueuedCompletionStatus", &[port, u64::from(OUT), u64::from(OUT + 8), u64::from(OUT + 16), 0]);
        let (n, key, got) = (self.m.read_u32(OUT).unwrap(), self.m.read_ptr(OUT + 8).unwrap(), self.m.read_ptr(OUT + 16).unwrap() as u32);
        let ov = if got == 0 { "null" } else if got == mine { "same" } else { "other" };
        check(self.x64, format!("dup-{label} ret={r} gle={} bytes={n} key={key} ov={ov}", if r != 0 { 0 } else { e }));
    }

    /// The probe's `d_select`.
    fn select(&mut self, label: &str, handles: &[u32], write: bool, a: u32, d: u32, seconds: u32) {
        let size = self.m.ptr_size();
        self.m.write_u32(SET, handles.len() as u32).unwrap();
        for (at, &h) in handles.iter().enumerate() {
            let _ = self.m.write_ptr(SET + size + at as u32 * size, u64::from(h));
        }
        self.m.write_u32(TIMEVAL, seconds).unwrap();
        self.m.write_u32(TIMEVAL + 4, if seconds == 0 { 50_000 } else { 0 }).unwrap();
        let (read, written) = if write { (0, SET) } else { (SET, 0) };
        let r = self.ws2("select", &[0, read, written, 0, TIMEVAL]) as i32;
        let gle = if r < 0 { self.wsa_error() } else { 0 };
        let count = self.m.read_u32(SET).unwrap();
        let first = self.m.read_ptr(SET + size).unwrap() as u32;
        let first = if count == 0 { "none" } else if first == d { "copy" } else if first == a { "original" } else { "other" };
        let is_set = |p: &mut Probe, s: u32| p.ws2("__WSAFDIsSet", &[s, SET]);
        let (copy, original) = (is_set(self, d), is_set(self, a));
        check(self.x64, format!("dup-{label} ret={r} gle={gle} count={count} first={first} isset-copy={copy} isset-original={original}"));
    }

    /// The probe's `d_async`: the messages posted, at most three (its
    /// PeekMessage runs the leaf's poll, which posts what came, #1595).
    fn async_messages(&mut self, label: &str, a: u32, d: u32) {
        crate::win32::dlls::registry::poll(&self.ctx, &mut self.m);
        let messages: Vec<_> = self.ctx.shared.borrow_mut().gui.posted.drain(..).filter(|m| m.message == WM_USER + 7 || m.message == WM_USER + 8).collect();
        let which: Vec<String> = messages
            .iter()
            .take(3)
            .map(|m| format!("{}:{}:{:#x}", m.message - WM_USER, if m.wparam == d { "copy" } else if m.wparam == a { "original" } else { "other" }, m.lparam & 0xffff))
            .collect();
        check(self.x64, format!("dup-{label} got={} msgs={}", which.len(), which.join(",")));
    }

    /// The probe's `d_name`: NtQueryObject's name and type.
    fn name(&mut self, label: &str, s: u32) {
        for (class, kind) in [(1, "name"), (2, "type")] {
            self.m.write_bytes(INFO, &[0; 256]).unwrap();
            self.m.write_u32(OUT, DEAD as u32).unwrap();
            let (status, _) = self.call("ntdll.dll", "NtQueryObject", &[u64::from(s), class, u64::from(INFO), 1024, u64::from(OUT)]);
            let got = self.m.read_u32(OUT).unwrap();
            let (length, max) = (self.read_u16(INFO), self.read_u16(INFO + 2));
            let text = if status == 0 {
                let at = self.m.read_ptr(INFO + self.m.ptr_size()).unwrap() as u32;
                let units: Vec<u16> = (0..u32::from(length) / 2).map(|i| self.read_u16(at + 2 * i)).collect();
                String::from_utf16(&units).unwrap()
            } else {
                String::new()
            };
            check(self.x64, format!("fobj-{label}-{kind} status={status:#x} got={got} length={length} max={max} name={text}"));
        }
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

/// `text` sent to the peer 200 ms from now.
fn later(c: &TcpStream, text: &'static str) -> std::thread::JoinHandle<()> {
    let mut c = c.try_clone().unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c.write_all(text.as_bytes()).unwrap();
    })
}

/// select of a socket's copy: the copy's value in the set Windows gives
/// back, both values when both were given (#1553).
#[test]
fn a_copy_in_selects_sets_is_the_socket_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (a, mut c) = p.pair();
        let d = p.copy(a);
        send(&mut c, "se");
        p.select("select-copy", &[d], false, a, d, 1);
        p.select("select-both", &[a, d], false, a, d, 1);
        p.select("select-write-copy", &[d], true, a, d, 1);
        p.ws2("recv", &[a, BUF, 64, 0]);
        p.select("select-copy-empty", &[d], false, a, d, 0);
    }
}

/// WSAAsyncSelect of a copy: its messages name the copy; asked again of
/// the socket, the socket (#1553); FD_READ posted as the data comes, none
/// after the receive that takes it (#1595).
#[test]
fn wsaasyncselect_of_a_copy_names_the_copy_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let (a, mut c) = p.pair();
        let d = p.copy(a);
        let window = 0x1_0040;
        check(p.x64, format!("dup-async-copy ret={}", p.ws2("WSAAsyncSelect", &[d, window, WM_USER + 7, 1])));
        send(&mut c, "as");
        p.async_messages("async-copy-msgs", a, d);
        p.ws2("recv", &[a, BUF, 64, 0]);
        p.async_messages("async-copy-after-recv", a, d);
        check(p.x64, format!("dup-async-original ret={}", p.ws2("WSAAsyncSelect", &[a, window, WM_USER + 8, 1])));
        send(&mut c, "ao");
        p.async_messages("async-original-msgs", a, d);
        p.ws2("recv", &[d, BUF, 64, 0]);
        p.async_messages("async-original-after-recv", a, d);
    }
}

/// A completion port bound through a copy is the socket's: bound once
/// for both (a second binding, CreateIoCompletionPort or
/// BindIoCompletionCallback, either value, ERROR_INVALID_PARAMETER), the
/// I/O of either posting there with its key, also after the copy or the
/// socket's own value is closed; the copy's notification mode the
/// socket's (#1553).
#[test]
fn a_completion_port_bound_through_a_copy_is_the_sockets_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let invalid = if x64 { u64::MAX } else { u64::from(u32::MAX) };
        let (a, mut c) = p.pair();
        let d = p.copy(a);
        let port = p.k32("CreateIoCompletionPort", &[u64::from(d), 0, 55, 0]).0;
        check(p.x64, format!("dup-iocp-bind-copy valid={}", u8::from(port != 0 && port != invalid)));
        p.set_error(0);
        let (r, e) = p.k32("CreateIoCompletionPort", &[u64::from(a), port, 66, 0]);
        check(p.x64, format!("dup-iocp-bind-original ret={} gle={e}", u8::from(r != 0)));
        p.set_error(0);
        let (r, e) = p.k32("BindIoCompletionCallback", &[u64::from(a), 0x40_1000, 0]);
        check(p.x64, format!("dup-iocp-bind-pool ret={r} gle={e}"));
        send(&mut c, "ab");
        p.overlapped(OV, 0);
        check(p.x64, format!("dup-iocp-recv-original ret={}", p.io(a, true, OV)));
        p.packet("iocp-recv-original-packet", port, OV);
        p.overlapped(OV2, 0);
        check(p.x64, format!("dup-iocp-send-copy ret={}", p.io(d, false, OV2)));
        p.packet("iocp-send-copy-packet", port, OV2);
        p.overlapped(OV, 0);
        check(p.x64, format!("dup-iocp-pending-copy ret={}", p.io(d, true, OV)));
        send(&mut c, "cd");
        p.packet("iocp-pending-copy-packet", port, OV);
        check(p.x64, format!("dup-iocp-close-copy ret={}", p.ws2("closesocket", &[d])));
        p.overlapped(OV2, 0);
        check(p.x64, format!("dup-iocp-send-after-close ret={}", p.io(a, false, OV2)));
        p.packet("iocp-send-after-close-packet", port, OV2);
        p.packet("iocp-none", port, 0);
        p.ws2("closesocket", &[a]);

        let (a, mut c) = p.pair();
        let port = p.k32("CreateIoCompletionPort", &[u64::from(a), 0, 66, 0]).0;
        let d = p.copy(a);
        p.set_error(0);
        let (r, e) = p.k32("CreateIoCompletionPort", &[u64::from(d), port, 55, 0]);
        check(p.x64, format!("dup-iocp2-bind-copy ret={} gle={e}", u8::from(r != 0)));
        p.overlapped(OV2, 0);
        check(p.x64, format!("dup-iocp2-send-copy ret={}", p.io(d, false, OV2)));
        p.packet("iocp2-send-copy-packet", port, OV2);
        check(p.x64, format!("dup-iocp2-skip-copy ret={}", p.k32("SetFileCompletionNotificationModes", &[u64::from(d), 1]).0));
        p.overlapped(OV2, 0);
        check(p.x64, format!("dup-iocp2-send-original ret={}", p.io(a, false, OV2)));
        p.packet("iocp2-send-original-packet", port, OV2);
        p.ws2("closesocket", &[a]);
        p.overlapped(OV, 0);
        check(p.x64, format!("dup-iocp2-pending-after-close ret={}", p.io(d, true, OV)));
        send(&mut c, "ef");
        p.packet("iocp2-pending-after-close-packet", port, OV);
        p.ws2("closesocket", &[d]);
    }
}

/// A wait on a socket's handle is on its file object's event: unset as
/// a socket with overlapped I/O is made, by an I/O that pends and by
/// ReadFile; set as one of those ends without an hEvent; I/O done in the
/// call otherwise leaves it; one event for the socket and its copies (a
/// wait for all of both refused); a timed wait ends as the I/O does, among
/// others and with messages too; a socket without overlapped I/O always
/// set; a closed one no handle (#1552).
#[test]
fn a_wait_on_a_socket_waits_on_its_file_object_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.k32("CreateEventA", &[0, 1, 0, 0]).0;
        let (a, mut c) = p.pair();
        let d = p.copy(a);
        let line = format!("fobj-fresh ret={} copy={} peer=258", p.wait(a, 0), p.wait(d, 0));
        p.check(line);
        // A listener, one not connected, a UDP socket; connect and accept.
        let l = p.ws2("socket", &[2, 1, 6]);
        p.address(0);
        p.ws2("bind", &[l, ADDRESS, 16]);
        p.ws2("listen", &[l, 4]);
        p.m.write_u32(OUT, 16).unwrap();
        p.ws2("getsockname", &[l, ADDRESS, OUT]);
        let un = p.ws2("socket", &[2, 1, 6]);
        let u = p.ws2("socket", &[2, 2, 17]);
        let line = format!("fobj-kinds listener={} unconnected={} udp={}", p.wait(l, 0), p.wait(un, 0), p.wait(u, 0));
        p.check(line);
        let cl = p.ws2("socket", &[2, 1, 6]);
        let r = p.ws2("connect", &[cl, ADDRESS, 16]);
        let line = format!("fobj-connected ret={r} wait={} listener={}", p.wait(cl, 0), p.wait(l, 0));
        p.check(line);
        let x = p.ws2("accept", &[l, 0, 0]);
        let line = format!("fobj-accept wait={} listener={} accepted={}", p.wait(x, 0), p.wait(l, 0), p.wait(x, 0));
        p.check(line);
        p.ws2("closesocket", &[x]);
        p.ws2("closesocket", &[cl]);

        // Each kind of I/O.
        let pend = |p: &mut Probe, ov_event: u64| {
            p.overlapped(OV, ov_event);
            p.io(a, true, OV) as i64
        };
        send(&mut c, "e1");
        p.step("recv-event-done", a, |p| pend(p, ev));
        send(&mut c, "n1");
        p.step("recv-noevent-done", a, |p| pend(p, 0));
        p.step("recv-event-pending", a, |p| pend(p, ev));
        send(&mut c, "e2");
        let line = format!("fobj-recv-event-ended event={} wait={}", p.wait(ev as u32, 0), p.wait(a, 0));
        p.check(line);
        p.step("recv-noevent-pending", a, |p| pend(p, 0));
        send(&mut c, "n2");
        let line = format!("fobj-recv-noevent-ended wait={}", p.wait(a, 0));
        p.check(line);
        p.step("recv-event-pending2", a, |p| pend(p, ev));
        send(&mut c, "e3");
        let line = format!("fobj-recv-event-ended2 event={} wait={}", p.wait(ev as u32, 0), p.wait(a, 0));
        p.check(line);
        for (label, event) in [("send-event", ev), ("send-noevent", 0), ("send-event2", ev)] {
            p.step(label, a, |p| {
                p.overlapped(OV, event);
                p.io(a, false, OV) as i64
            });
        }
        send(&mut c, "b1");
        p.step("recv-blocking", a, |p| i64::from(p.ws2("recv", &[a, BUF, 64, 0]) as i32));
        p.m.write_bytes(TEXT, b"sb").unwrap();
        p.step("send-blocking", a, |p| i64::from(p.ws2("send", &[a, TEXT, 2, 0]) as i32));
        p.step("recv-noevent-pending3", a, |p| pend(p, 0));
        send(&mut c, "n3");
        let line = format!("fobj-recv-noevent-ended3 wait={}", p.wait(a, 0));
        p.check(line);
        send(&mut c, "b2");
        p.step("recv-blocking2", a, |p| i64::from(p.ws2("recv", &[a, BUF, 64, 0]) as i32));
        send(&mut c, "b3");
        p.step("wsarecv-blocking", a, |p| if p.io(a, true, 0) == 0 { 0 } else { -1 });
        for (label, event, data) in [("readfile-event", ev, "rf"), ("readfile-noevent", 0, "rn")] {
            send(&mut c, data);
            p.step(label, a, |p| {
                p.overlapped(OV, event);
                p.k32("ReadFile", &[u64::from(a), u64::from(BUF), 64, u64::from(OUT), u64::from(OV)]).0 as i64
            });
        }
        // Cancelled.
        p.step("recv-event-pending3", a, |p| pend(p, ev));
        p.step("recv-event-cancel", a, |p| p.k32("CancelIoEx", &[u64::from(a), u64::from(OV)]).0 as i64);
        let line = format!("fobj-recv-event-cancelled event={} internal={:#x}", p.wait(ev as u32, 0), p.m.read_ptr(OV).unwrap() as u32);
        p.check(line);
        p.step("recv-noevent-pending4", a, |p| pend(p, 0));
        p.step("recv-noevent-cancel", a, |p| p.k32("CancelIoEx", &[u64::from(a), u64::from(OV)]).0 as i64);
        let line = format!("fobj-recv-noevent-cancelled wait={} internal={:#x}", p.wait(a, 0), p.m.read_ptr(OV).unwrap() as u32);
        p.check(line);

        // The copy is the same object.
        pend(&mut p, ev);
        send(&mut c, "cz");
        crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);
        let line = format!("fobj-copy-unset wait={} copy={}", p.wait(a, 0), p.wait(d, 0));
        p.check(line);
        p.step("copy-pending", d, |p| {
            p.overlapped(OV, 0);
            p.io(d, true, OV) as i64
        });
        let line = format!("fobj-copy-pending-original wait={}", p.wait(a, 0));
        p.check(line);
        send(&mut c, "cp");
        let line = format!("fobj-copy-ended wait={} copy={}", p.wait(a, 0), p.wait(d, 0));
        p.check(line);

        // Timed.
        pend(&mut p, 0);
        let t = later(&c, "tw");
        let began = Instant::now();
        let r = p.wait(a, 3000) as i32;
        check(p.x64, format!("fobj-timed ret={r} waited={}", u8::from(began.elapsed() >= Duration::from_millis(150))));
        t.join().unwrap();
        pend(&mut p, 0);
        let began = Instant::now();
        let r = p.wait(a, 300) as i32;
        check(p.x64, format!("fobj-timed-out ret={r} waited={}", u8::from(began.elapsed() >= Duration::from_millis(150))));

        // Among others, with messages.
        p.k32("ResetEvent", &[ev]);
        let size = p.m.ptr_size();
        let two = |p: &mut Probe, first: u64| {
            let _ = p.m.write_ptr(SET, first);
            let _ = p.m.write_ptr(SET + size, u64::from(a));
        };
        two(&mut p, ev);
        let any = p.k32("WaitForMultipleObjects", &[2, u64::from(SET), 0, 0]).0;
        let msg = p.k32("MsgWaitForMultipleObjects", &[1, u64::from(SET + size), 0, 0, 0x4FF]).0;
        check(p.x64, format!("fobj-multi-unset any={any} msg={msg}"));
        let t = later(&c, "mw");
        let began = Instant::now();
        let r = p.k32("WaitForMultipleObjects", &[2, u64::from(SET), 0, 3000]).0;
        check(p.x64, format!("fobj-multi-ended ret={r} waited={}", u8::from(began.elapsed() >= Duration::from_millis(150))));
        t.join().unwrap();
        let any = p.k32("WaitForMultipleObjects", &[2, u64::from(SET), 0, 0]).0;
        let all = p.k32("WaitForMultipleObjects", &[2, u64::from(SET), 1, 0]).0;
        let msg = p.k32("MsgWaitForMultipleObjects", &[1, u64::from(SET + size), 0, 0, 0x4FF]).0;
        check(p.x64, format!("fobj-multi-set any={any} all={all} msg={msg}"));
        two(&mut p, u64::from(d));
        p.set_error(0);
        let (r, e) = p.k32("WaitForMultipleObjects", &[2, u64::from(SET), 1, 0]);
        let any = p.k32("WaitForMultipleObjects", &[2, u64::from(SET), 0, 0]).0;
        check(p.x64, format!("fobj-multi-copy-all ret={} gle={e} any={any}", r as u32 as i32));

        // Bound to a completion port.
        let port = p.k32("CreateIoCompletionPort", &[u64::from(a), 0, 9, 0]).0;
        let take = |p: &mut Probe| {
            settle();
            crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);
            p.k32("GetQueuedCompletionStatus", &[port, u64::from(OUT), u64::from(OUT + 8), u64::from(OUT + 16), 0]).0
        };
        send(&mut c, "p1");
        p.step("port-recv-done", a, |p| pend(p, 0));
        take(&mut p);
        p.step("port-recv-pending", a, |p| pend(p, 0));
        send(&mut c, "p2");
        let r = take(&mut p);
        let line = format!("fobj-port-recv-ended packet={r} wait={}", p.wait(a, 0));
        p.check(line);
        p.step("port-send", a, |p| {
            p.overlapped(OV2, 0);
            p.io(a, false, OV2) as i64
        });
        take(&mut p);

        // Without overlapped I/O.
        let s = p.ws2("WSASocketA", &[2, 1, 6, 0, 0, 0]);
        let port_number = p.listener.local_addr().unwrap().port();
        p.address(port_number);
        p.ws2("connect", &[s, ADDRESS, 16]);
        let (sp, _) = p.listener.accept().unwrap();
        let t = later(&sp, "sy");
        let before = p.wait(s, 0);
        let r = p.ws2("recv", &[s, BUF, 64, 0]) as i32;
        let line = format!("fobj-sync-recv before={before} ret={r} after={}", p.wait(s, 0));
        p.check(line);
        t.join().unwrap();

        // Names.
        for (label, socket) in [("accepted", a), ("copy", d), ("listener", l), ("udp", u), ("unconnected", un), ("sync", s)] {
            p.name(label, socket);
        }
        for (class, kind) in [(1, "name"), (2, "type")] {
            for (length, how) in [(8, "small"), (0, "zero")] {
                p.m.write_u32(OUT, DEAD as u32).unwrap();
                let buffer = if length == 0 { 0 } else { u64::from(INFO) };
                let (status, _) = p.call("ntdll.dll", "NtQueryObject", &[u64::from(a), class, buffer, length, u64::from(OUT)]);
                let line = format!("fobj-{how}-{kind} status={status:#x} got={}", p.m.read_u32(OUT).unwrap());
                p.check(line);
            }
        }
        let fobj_lines = WINDOWS.lines().filter(|line| line.starts_with("fobj-final-path "));
        for (flags, windows) in [0, 1, 2, 4].into_iter().zip(fobj_lines) {
            p.m.write_bytes(INFO, &[0; 64]).unwrap();
            p.set_error(0xbeef);
            let (r, e) = p.k32("GetFinalPathNameByHandleW", &[u64::from(a), u64::from(INFO), 260, flags]);
            assert_eq!(format!("fobj-final-path flags={flags} ret={r} gle={e} path="), windows);
        }
        p.set_error(0xbeef);
        let (r, e) = p.k32("GetFileInformationByHandleEx", &[u64::from(a), 2, u64::from(INFO), 1024]);
        check(p.x64, format!("fobj-file-name-info ret={r} gle={e} length=0 name="));

        // A socket closed.
        p.ws2("closesocket", &[un]);
        p.set_error(0);
        let (r, e) = p.k32("WaitForSingleObject", &[u64::from(un), 0]);
        check(p.x64, format!("fobj-closed ret={} gle={e}", r as u32 as i32));
        let mut rest = [0; 64];
        c.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let _ = c.read(&mut rest);
    }
}

/// A socket that is never waited on gives the waits nothing to keep: its
/// I/O's state goes with it as it is closed.
#[test]
fn a_closed_sockets_file_object_is_forgotten() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = Probe::new(true);
    let (a, mut c) = p.pair();
    p.overlapped(OV, 0);
    assert_eq!(p.io(a, true, OV), 997);
    send(&mut c, "zz");
    crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);
    assert_eq!(crate::win32::sync::file_signalled(&p.ctx, a), Some(true));
    p.ws2("closesocket", &[a]);
    assert_eq!(crate::win32::sync::file_signalled(&p.ctx, a), None);
}

const MS: &str = include_str!("testdata/ms1665-windows.txt");
/// Where the probe's 33 MB of sd1620's pattern are.
const BIG: u32 = 0x3000_0000;
const SD_BIG: u32 = 32 << 20;
const MB: u32 = 1 << 20;
const STATUS_PENDING: u64 = 0x103;

/// `line` is what Windows printed for its label in round ms1665.
fn ms(line: String) {
    let label = line.split(' ').next().unwrap().to_owned();
    let prefix = format!("{label} ");
    let windows = MS.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("{label}"));
    assert_eq!(line, windows, "{label}");
}

/// sd1620's byte at `pos`.
fn sd_byte(pos: u64) -> u8 {
    (pos.wrapping_mul(131).wrapping_add((pos >> 9) * 7).wrapping_add(pos >> 17)) as u8
}

/// Until `s` has `bytes` to read (FIONREAD), five seconds at most.
fn wait_bytes(p: &mut Probe, s: u32, bytes: u32) {
    let started = Instant::now();
    loop {
        p.m.write_u32(OUT + 40, 0).unwrap();
        p.ws2("ioctlsocket", &[s, 0x4004_667F, OUT + 40]);
        if p.m.read_u32(OUT + 40).unwrap() >= bytes {
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "{bytes} bytes for {s}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The probe's `ms_wf_set`: a ReadFile without an hEvent done in the call.
fn wf_set(p: &mut Probe, s: u32, c: &mut TcpStream) {
    c.write_all(b"rn").unwrap();
    wait_bytes(p, s, 2);
    p.overlapped(OV, 0);
    assert_eq!(p.k32("ReadFile", &[u64::from(s), u64::from(BUF), 64, u64::from(OUT), u64::from(OV)]).0, 1);
}

/// The probe's `ms_wf_unset`: a WSARecv with an hEvent that pends,
/// cancelled.
fn wf_unset(p: &mut Probe, s: u32, ev: u64) {
    p.overlapped(OV2, ev);
    assert_eq!(p.io(s, true, OV2), 997);
    p.k32("CancelIoEx", &[u64::from(s), u64::from(OV2)]);
    p.k32("ResetEvent", &[ev]);
}

/// WSASend's one buffer of `length` at `at`.
fn wsabuf(p: &mut Probe, length: u32, at: u32) {
    p.m.write_u32(WSABUF, length).unwrap();
    let _ = p.m.write_ptr(WSABUF + if p.x64 { 8 } else { 4 }, u64::from(at));
}

/// The probe's `ms_wf_step`: WriteFile (or WSASend) of two bytes with the
/// OVERLAPPED's hEvent `ev` (0: none), done in the call.
fn wf_step(p: &mut Probe, label: &str, s: u32, ev: u64, wsasend: bool) {
    p.overlapped(OV, ev);
    let before = p.wait(s, 0);
    p.m.write_u32(OUT, DEAD as u32).unwrap();
    let (r, gle) = if wsasend {
        p.m.write_bytes(TEXT, b"ws").unwrap();
        wsabuf(p, 2, TEXT);
        let r = p.ws2("WSASend", &[s, WSABUF, 1, OUT, 0, OV, 0]) as i32;
        (r, if r != 0 { p.wsa_error() } else { 0 })
    } else {
        p.m.write_bytes(TEXT, b"wf").unwrap();
        let (r, e) = p.k32("WriteFile", &[u64::from(s), u64::from(TEXT), 2, u64::from(OUT), u64::from(OV)]);
        (r as i32, if r == 0 { e } else { 0 })
    };
    let after = p.wait(s, 0);
    let size = p.m.ptr_size();
    let (n, internal, high) = (p.m.read_u32(OUT).unwrap(), p.m.read_ptr(OV).unwrap(), p.m.read_ptr(OV + size).unwrap());
    ms(format!("ms-wf-{label} before={before} ret={r} gle={gle} after={after} n={n} internal={internal:#x} high={high}"));
    if ev != 0 {
        p.k32("ResetEvent", &[ev]);
    }
}

/// The probe's `ms_wf_pending`: WriteFile of 32 MB (done in the call),
/// then one of 1 MB (or WSASend's) that pends while the peer does not
/// read, its OVERLAPPED's hEvent `ev` or none; then the peer reads all.
fn wf_pending(p: &mut Probe, label: &str, ev: u64, with_event: bool, wsasend: bool) {
    let (s, mut c) = p.pair();
    wf_set(p, s, &mut c);
    let first_event = p.k32("CreateEventA", &[0, 1, 0, 0]).0;
    p.overlapped(OV, first_event);
    p.overlapped(OV2, if with_event { ev } else { 0 });
    let b1 = p.wait(s, 0);
    let (r1, e1) = p.k32("WriteFile", &[u64::from(s), u64::from(BIG), u64::from(SD_BIG), u64::from(OUT), u64::from(OV)]);
    let g1 = if r1 == 0 { e1 } else { 0 };
    let a1 = p.wait(s, 0);
    let n1 = p.m.read_u32(OUT).unwrap();
    let (r2, g2) = if wsasend {
        wsabuf(p, MB, BIG + SD_BIG);
        let r = p.ws2("WSASend", &[s, WSABUF, 1, OUT + 4, 0, OV2, 0]) as i32;
        (r, if r != 0 { p.wsa_error() } else { 0 })
    } else {
        let (r, e) = p.k32("WriteFile", &[u64::from(s), u64::from(BIG + SD_BIG), u64::from(MB), u64::from(OUT + 4), u64::from(OV2)]);
        (r as i32, if r == 0 { e } else { 0 })
    };
    let a2 = p.wait(s, 0);
    let internal = p.m.read_ptr(OV2).unwrap();
    let n1 = if n1 == SD_BIG { "all" } else if n1 == DEAD as u32 { "left" } else { "other" };
    ms(format!("ms-wf-{label} first before={b1} ret={r1} gle={g1} after={a1} n={n1} second before={a1} ret={r2} gle={g2} after={a2} internal={internal:#x}"));
    crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);
    let (wait, internal) = (p.wait(s, 0), p.m.read_ptr(OV2).unwrap());
    ms(format!("ms-wf-{label}-later wait={wait} internal={internal:#x}"));
    // The peer reads everything, checking the pattern.
    let mut reader = c.try_clone().unwrap();
    let want = u64::from(SD_BIG + MB);
    let read = std::thread::spawn(move || {
        let mut buf = vec![0u8; 65536];
        let (mut got, mut bad) = (0u64, 0u32);
        reader.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        while got < want {
            match reader.read(&mut buf[..(want - got).min(65536) as usize]) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    bad += buf[..n].iter().enumerate().filter(|&(i, &b)| b != sd_byte(got + i as u64)).count() as u32;
                    got += n as u64;
                }
            }
        }
        (got, bad)
    });
    let started = Instant::now();
    while p.m.read_ptr(OV2).unwrap() == STATUS_PENDING {
        assert!(started.elapsed() < Duration::from_secs(20), "{label}: the second send");
        crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);
        std::thread::sleep(Duration::from_millis(1));
    }
    let size = p.m.ptr_size();
    let (internal, high) = (p.m.read_ptr(OV2).unwrap(), p.m.read_ptr(OV2 + size).unwrap());
    let event = if with_event { p.wait(ev as u32, 0) } else { 999 };
    let high = if high == u64::from(MB) { "all" } else { "other" };
    ms(format!("ms-wf-{label}-ended wait={} internal={internal:#x} high={high} event={event}", p.wait(s, 0)));
    if with_event {
        p.k32("ResetEvent", &[ev]);
    }
    // (What the sends took and the host socket has not yet goes as the
    // process's calls and waits poll: they go on until the peer has all.)
    let started = Instant::now();
    while !read.is_finished() {
        assert!(started.elapsed() < Duration::from_secs(20), "{label}: the peer's read");
        crate::win32::dlls::registry::poll(&p.ctx, &mut p.m);
        std::thread::sleep(Duration::from_millis(1));
    }
    let (got, bad) = read.join().unwrap();
    ms(format!("sd-ms-wf-read got={} bad={bad}", if got == want { "want" } else { "less" }));
    p.ws2("closesocket", &[s]);
}

/// WriteFile of a socket is the I/O manager's, as ReadFile is: done in the
/// call it unsets the socket's file object with an hEvent and sets it
/// without one (a WSASend done in the call leaves it alone); one that pends
/// sets it as it ends without an hEvent (#1597).
#[test]
fn writefile_of_a_socket_unsets_and_sets_its_file_object_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    let pattern: Vec<u8> = (0..u64::from(SD_BIG + MB)).map(sd_byte).collect();
    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let ev = p.k32("CreateEventA", &[0, 1, 0, 0]).0;
        let (s, mut c) = p.pair();
        ms(format!("ms-wf-fresh wait={}", p.wait(s, 0)));
        wf_set(&mut p, s, &mut c);
        wf_step(&mut p, "event-done-set", s, ev, false);
        wf_set(&mut p, s, &mut c);
        wf_step(&mut p, "noevent-done-set", s, 0, false);
        wf_unset(&mut p, s, ev);
        wf_step(&mut p, "event-done-unset", s, ev, false);
        wf_unset(&mut p, s, ev);
        wf_step(&mut p, "noevent-done-unset", s, 0, false);
        wf_unset(&mut p, s, ev);
        wf_step(&mut p, "wsasend-noevent-done-unset", s, 0, true);
        p.ws2("closesocket", &[s]);
        p.m.write_bytes(BIG, &pattern).unwrap();
        wf_pending(&mut p, "pend-event", ev, true, false);
        wf_pending(&mut p, "pend-noevent", ev, false, false);
        wf_pending(&mut p, "wsasend-pend-noevent", ev, false, true);
    }
}
