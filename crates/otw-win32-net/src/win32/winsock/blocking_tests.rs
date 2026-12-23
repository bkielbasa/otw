//! `bind1246.c cx1579` (#1579) replayed in a 32-bit and a 64-bit
//! process: a thread of the process blocked in a socket's call (another
//! host thread, taking the process's lock for its call as a program's
//! threads do), cancelled by CancelIoEx(socket, NULL) or
//! CancelSynchronousIo, against what Windows printed
//! (`testdata/cx1579-windows.txt`, the 64-bit Server 2025 run).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::tests::outbound_sockets_permitted;
use crate::kernel::lock::{BigLock, Hold};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/cx1579-windows.txt");
const BUF: u32 = 0x10_0000;
const ARG: u32 = 0x6B00;
/// Where a blocked WSARecv's or ReadFile's count goes.
const N: u32 = 0x6BC4;
const FDS: u32 = 0x6D00;
const DEAD: u32 = 0xdead;
const THREAD: u32 = 0x7_7770;
const ADDRESS: u32 = 0x6400;
const LEN: u32 = 0x6480;
const THUNKS: u32 = 0x7F00_0000;

/// The process: its context and main thread's memory.
struct P {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl P {
    fn new(x64: bool) -> Self {
        let (mut ctx, m) = if x64 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), THUNKS)].into_iter().collect());
        let mut p = Self { ctx, m, x64 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p
    }

    fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn ws2(&mut self, name: &str, args: &[u64]) -> u32 {
        call(&self.ctx, &mut self.m, self.x64, "ws2_32.dll", name, args)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u32 {
        call(&self.ctx, &mut self.m, self.x64, "KERNEL32.dll", name, args)
    }

    /// A TCP listener on 127.0.0.1, its address left at ADDRESS.
    fn listener(&mut self) -> u32 {
        let l = self.ws2("WSASocketA", &[2, 1, 6, 0, 0, 1]);
        self.m.write_bytes(ADDRESS, &[2, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(self.ws2("bind", &[u64::from(l), u64::from(ADDRESS), 16]), 0);
        assert_eq!(self.ws2("listen", &[u64::from(l), 8]), 0);
        self.m.write_u32(LEN, 16).unwrap();
        assert_eq!(self.ws2("getsockname", &[u64::from(l), u64::from(ADDRESS), u64::from(LEN)]), 0);
        l
    }
}

/// Windows' line for `label` (then a space).
fn windows(label: &str) -> &'static str {
    WINDOWS.lines().find(|l| l.starts_with(label) && l.as_bytes().get(label.len()) == Some(&b' ')).unwrap_or_else(|| panic!("{label}"))
}

/// A thread's memory: its calls made by thread `thread`.
struct ThreadMemory {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for ThreadMemory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

#[derive(Clone, Copy)]
struct Process(*const ApiContext);
unsafe impl Send for Process {}

fn call(ctx: &ApiContext, m: &mut dyn GuestMemory, x64: bool, dll: &str, name: &str, args: &[u64]) -> u32 {
    let args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    // (KERNEL32's go in as a program's do, a 64-bit thread's last error
    // in its TEB.)
    let outcome = if x64 && dll != "KERNEL32.dll" {
        crate::win32::x64::call(ctx, m, dll, &ImportName::ByName(name.into()), &args, 0)
    } else {
        SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &args, 0)
    };
    let outcome = outcome.unwrap_or_else(|| panic!("{name}"));
    outcome.wide.map_or(outcome.value, |wide| wide as u32)
}

/// The process (its lock held by the test's thread but while it waits
/// for the call's thread), a connected pair: `s` (overlapped, or not:
/// `sync`) and its peer `a`, and the listener.
struct Case {
    p: P,
    lock: Arc<BigLock>,
    s: u32,
    a: u32,
    l: u32,
}

impl Case {
    fn new(x64: bool, sync: bool) -> Self {
        let lock = BigLock::new();
        let mut p = P::new(x64);
        let l = p.listener();
        let s = p.ws2("WSASocketA", &[2, 1, 6, 0, 0, if sync { 0 } else { 1 }]);
        assert_eq!(p.ws2("connect", &[u64::from(s), u64::from(ADDRESS), 16]), 0);
        let a = p.ws2("accept", &[u64::from(l), 0, 0]);
        assert_ne!(a, u32::MAX);
        Case { p, lock, s, a, l }
    }

    /// `name(args)` on another thread of the process (thread id `tid`);
    /// back once it waits in it: its ret and WSAGetLastError (or
    /// GetLastError for ReadFile), joined by `ended`.
    fn blocked(&mut self, name: &'static str, args: Vec<u64>, writes: Vec<(u32, Vec<u8>)>, tid: u32, socket: u32) -> std::thread::JoinHandle<(i32, u32, u32, Left)> {
        let (ctx, lock, x64) = (Process(&self.p.ctx), self.lock.clone(), self.p.x64);
        let handle = std::thread::spawn(move || {
            let process = ctx;
            let mut m = ThreadMemory { memory: Sparse::new(if x64 { 8 } else { 4 }), thread: tid };
            for (at, bytes) in writes {
                m.write_bytes(at, &bytes).unwrap();
            }
            let _hold = Hold::new(&lock);
            // (The test's process outlives the thread: it is joined first.)
            let ctx = unsafe { &*process.0 };
            let file = name == "ReadFile";
            let teb = m.current_tib() + crate::win32::native::TEB_LAST_ERROR;
            if file {
                ctx.shared.borrow_mut().last_error = 0xdead;
                m.write_u32(teb, 0xdead).unwrap();
            }
            let ret = call(ctx, &mut m, x64, if file { "KERNEL32.dll" } else { "ws2_32.dll" }, name, &args) as i32;
            // (The probe's ReadFile: 1 or -1.)
            let ret = if file { if ret != 0 { 1 } else { -1 } } else { ret };
            let error = if file && x64 { m.read_u32(teb).unwrap() } else if file { ctx.shared.borrow().last_error } else { call(ctx, &mut m, x64, "ws2_32.dll", "WSAGetLastError", &[]) };
            (ret, error, m.read_u32(N).unwrap_or(0), Left::of(&mut m))
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            {
                let _hold = Hold::new(&self.lock);
                if super::is_blocked(&self.p.ctx, socket) {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "the call does not wait");
            std::thread::sleep(Duration::from_millis(1));
        }
        handle
    }

    /// CancelIoEx(socket, NULL) or CancelSynchronousIo(thread `tid`): the
    /// probe's line.
    fn cancel(&mut self, label: &str, socket: u32, tid: Option<u32>) -> String {
        let _hold = Hold::new(&self.lock);
        self.p.k32("SetLastError", &[u64::from(DEAD)]);
        let ret = match tid {
            Some(id) => {
                self.p.ctx.shared.borrow_mut().sync.objects.insert(THREAD, crate::win32::sync::Object::Thread { id, exit: None });
                let ret = self.p.k32("CancelSynchronousIo", &[u64::from(THREAD)]);
                self.p.ctx.shared.borrow_mut().sync.objects.remove(&THREAD);
                ret
            }
            None => self.p.k32("CancelIoEx", &[u64::from(socket), 0]),
        };
        let gle = self.p.k32("GetLastError", &[]);
        format!("{label} ret={} gle={}", u32::from(ret != 0), if ret != 0 { 0 } else { gle })
    }

    fn ret_err(&mut self, label: &str, name: &str, args: &[u64]) -> String {
        let _hold = Hold::new(&self.lock);
        let r = self.p.ws2(name, args) as i32;
        let err = if r < 0 { self.p.ws2("WSAGetLastError", &[]) } else { 0 };
        format!("{label} ret={r} err={err}")
    }

    /// The probe's cx_recv_after: recv of 64 (SO_RCVTIMEO 1000).
    fn recv_after(&mut self, label: &str, s: u32) -> String {
        {
            let _hold = Hold::new(&self.lock);
            self.p.m.write_u32(ARG, 1000).unwrap();
            self.p.ws2("setsockopt", &[u64::from(s), 0xFFFF, 0x1006, u64::from(ARG), 4]);
        }
        let line = self.ret_err(label, "recv", &[u64::from(s), u64::from(BUF), 64, 0]);
        let n: i32 = line.split("ret=").nth(1).and_then(|r| r.split(' ').next()).and_then(|r| r.parse().ok()).unwrap_or(-1);
        if n > 0 {
            let text = self.p.m.read_bytes(BUF, n as usize).unwrap();
            return format!("{line} data=\"{}\"", String::from_utf8_lossy(&text));
        }
        line
    }

    fn send(&mut self, s: u32, text: &[u8]) -> i32 {
        let _hold = Hold::new(&self.lock);
        self.p.m.write_bytes(ARG + 0x40, text).unwrap();
        self.p.ws2("send", &[u64::from(s), u64::from(ARG + 0x40), text.len() as u64, 0]) as i32
    }

    /// The probe's after lines of a receive: SO_ERROR, data received,
    /// a send, the peer's receive.
    fn after_receive(&mut self, p: &str) -> Vec<String> {
        let so_error = {
            let _hold = Hold::new(&self.lock);
            self.p.m.write_u32(ARG, DEAD).unwrap();
            self.p.m.write_u32(ARG + 4, 4).unwrap();
            let r = self.p.ws2("getsockopt", &[u64::from(self.s), 0xFFFF, 0x1007, u64::from(ARG), u64::from(ARG + 4)]);
            format!("{p}-after-soerror ret={r} so_error={}", self.p.m.read_u32(ARG).unwrap())
        };
        self.send(self.a, b"go");
        let recv = self.recv_after(&format!("{p}-after-recv"), self.s);
        let sent = self.send(self.s, b"up");
        let peer = self.recv_after(&format!("{p}-after-peer"), self.a);
        vec![so_error, recv, format!("{p}-after-send ret={sent} err=0"), peer]
    }
}

fn expected(p: &str, after: &[&str]) -> Vec<String> {
    let mut lines = vec![windows(p).to_string(), windows(&format!("{p}-end")).to_string()];
    lines.extend(after.iter().map(|a| windows(&format!("{p}-after-{a}")).to_string()));
    lines
}

/// recv, WSARecv or ReadFile of `s`, cancelled `how` ("csi" or "cix").
fn receive(x64: bool, kind: &'static str, sync: bool, how: &str) {
    let mut case = Case::new(x64, sync);
    let p = format!("cx-{kind}-{}-{how}", if sync { "sync" } else { "ov" });
    let s = u64::from(case.s);
    let size = case.p.ptr() as usize;
    // (WSABUF {64, BUF} at ARG+0x80, flags at ARG+0xC0, the count at N.)
    let mut wsabuf = 64u64.to_le_bytes()[..size].to_vec();
    wsabuf.extend(&u64::from(BUF).to_le_bytes()[..size]);
    let counted = vec![(N, DEAD.to_le_bytes().to_vec())];
    let (name, args, writes) = match kind {
        "recv" => ("recv", vec![s, u64::from(BUF), 64, 0], Vec::new()),
        "wsarecv" => ("WSARecv", vec![s, u64::from(ARG + 0x80), 1, u64::from(N), u64::from(ARG + 0xC0), 0, 0], [vec![(ARG + 0x80, wsabuf), (ARG + 0xC0, vec![0; 4])], counted].concat()),
        _ => ("ReadFile", vec![s, u64::from(BUF), 64, u64::from(N), 0], counted),
    };
    let tid = crate::win32::tid::next_id();
    let call = case.blocked(name, args, writes, tid, case.s);
    let mut lines = vec![case.cancel(&p, case.s, (how == "csi").then_some(tid))];
    let (ret, error, n, _) = call.join().unwrap();
    let mut end = format!("{p}-end ended=1 ret={} err={error}", ret.clamp(-1, 0));
    if kind != "recv" {
        end += &format!(" n={n}");
    }
    lines.push(end);
    lines.extend(case.after_receive(&p));
    assert_eq!(lines, expected(&p, &["soerror", "recv", "send", "peer"]), "{} bits", case.p.ptr() * 8);
}

/// CancelIoEx(socket, NULL) ends a blocking recv, WSARecv (its count left
/// as it was) with WSAEINTR, the socket as it was after; so does
/// CancelSynchronousIo of a socket made without overlapped I/O, and a
/// ReadFile of one fails with ERROR_OPERATION_ABORTED.
fn receives(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    receive(x64, "recv", false, "cix");
    receive(x64, "recv", true, "csi");
    receive(x64, "recv", true, "cix");
    receive(x64, "wsarecv", false, "cix");
    receive(x64, "wsarecv", true, "csi");
    receive(x64, "readfile", true, "csi");
    receive(x64, "readfile", true, "cix");
}

#[test]
fn cancelling_a_blocking_receive_ends_it_with_wsaeintr_32_bit() {
    receives(false);
}

#[test]
fn cancelling_a_blocking_receive_ends_it_with_wsaeintr_64_bit() {
    receives(true);
}

/// CancelSynchronousIo of a thread in an overlapped socket's recv: FALSE,
/// ERROR_NOT_FOUND, the call goes on (CancelIoEx then ends it); and
/// CancelIoEx with nothing under way: FALSE, the last error untouched.
fn not_synchronous(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut case = Case::new(x64, false);
    let s = case.s;
    assert_eq!(case.cancel("cx-idle-cix", s, None), "cx-idle-cix ret=0 gle=57005");
    assert_eq!(windows("cx-idle-cix"), "cx-idle-cix ret=0 gle=57005");
    let tid = crate::win32::tid::next_id();
    let call = case.blocked("recv", vec![u64::from(s), u64::from(BUF), 64, 0], Vec::new(), tid, s);
    let p = "cx-recv-ov-csi";
    assert_eq!(case.cancel(p, s, Some(tid)), windows(p));
    {
        let _hold = Hold::new(&case.lock);
        assert!(super::is_blocked(&case.p.ctx, s), "it waits on");
    }
    case.cancel("cleanup", s, None);
    assert_eq!(call.join().unwrap().1, 10004);
}

#[test]
fn cancelling_an_overlapped_sockets_thread_finds_nothing_32_bit() {
    not_synchronous(false);
}

#[test]
fn cancelling_an_overlapped_sockets_thread_finds_nothing_64_bit() {
    not_synchronous(true);
}

/// CancelIoEx(listener, NULL) ends a blocking accept, and a select of the
/// socket, with WSAEINTR; the listener accepts after.
fn accept_and_select(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut case = Case::new(x64, false);
    let l = case.l;
    let tid = crate::win32::tid::next_id();
    let call = case.blocked("accept", vec![u64::from(l), 0, 0], Vec::new(), tid, l);
    let p = "cx-accept-ov-cix";
    assert_eq!(case.cancel(p, l, None), windows(p));
    assert_eq!(format!("{p}-end ended=1 ret=-1 err={}", call.join().unwrap().1), windows(&format!("{p}-end")));
    // select of `s` (readable), no timeout.
    let size = case.p.ptr() as usize;
    let mut set = vec![1, 0, 0, 0];
    set.resize(size, 0);
    set.extend(&u64::from(case.s).to_le_bytes()[..size]);
    let tid = crate::win32::tid::next_id();
    let s = case.s;
    let call = case.blocked("select", vec![0, u64::from(FDS), 0, 0, 0], vec![(FDS, set)], tid, s);
    let p = "cx-select-ov-cix";
    assert_eq!(case.cancel(p, s, None), windows(p));
    assert_eq!(format!("{p}-end ended=1 ret=-1 err={}", call.join().unwrap().1), windows(&format!("{p}-end")));
}

#[test]
fn cancelling_accept_and_select_ends_them_with_wsaeintr_32_bit() {
    accept_and_select(false);
}

#[test]
fn cancelling_accept_and_select_ends_them_with_wsaeintr_64_bit() {
    accept_and_select(true);
}

// ---- closesocket and CloseHandle from another thread (#1715) ----

/// `bind1246.c cl1715` (run 51361345531, the 64-bit Server 2025 run; the
/// four printed the same).
const CLOSES: &str = include_str!("testdata/cl1715-windows.txt");
/// Where a blocked recvfrom's address and its length go.
const FROM: u32 = 0x6E00;
const FROM_LEN: u32 = 0x6E40;

/// Windows' cl1715 line for `label`.
fn closes(label: &str) -> &'static str {
    CLOSES.lines().find(|l| l.starts_with(label) && l.as_bytes().get(label.len()) == Some(&b' ')).unwrap_or_else(|| panic!("{label}"))
}

/// What a blocked call left in its thread's memory: its buffer changed
/// (preset 'Q'), the address length (preset 16), the select's set (count,
/// first socket), the WSAPOLLFD's revents.
#[derive(Clone, Copy, Debug, Default)]
struct Left {
    buf: bool,
    from_len: u32,
    fds: u32,
    first: u32,
    revents: u16,
}

impl Left {
    fn of(m: &mut ThreadMemory) -> Self {
        let size = m.ptr_size();
        Left {
            buf: m.read_bytes(BUF, 64).is_some_and(|b| b.iter().any(|&c| c != b'Q')),
            from_len: m.read_u32(FROM_LEN).unwrap_or(0),
            fds: m.read_u32(FDS).unwrap_or(0),
            first: m.read_u32(FDS + size).unwrap_or(0),
            revents: m.read_bytes(FDS + size + 2, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])),
        }
    }
}

/// The probe's cl_result for `kind` (its socket `s`).
fn result(kind: &str, s: u32, (ret, error, n, left): (i32, u32, u32, Left)) -> String {
    let ret = if kind == "accept" { if ret == -1 { -1 } else { 1 } } else { ret };
    let mut line = format!(" ret={ret} err={}", if ret < 0 { error } else { 0 });
    match kind {
        "wsarecv" | "readfile" | "wsarecvfrom" => line += &format!(" n={n}"),
        "select" => line += &format!(" fds={} same={}", left.fds, u32::from(left.fds > 0 && left.first == s)),
        "wsapoll" => line += &if left.revents == 0 { " revents=0".to_string() } else { format!(" revents={:#x}", left.revents) },
        _ => {}
    }
    if matches!(kind, "recvfrom" | "recvfromtcp" | "wsarecvfrom") {
        line += &format!(" fromlen={}", left.from_len);
    }
    if matches!(kind, "recv" | "wsarecv" | "readfile" | "recvfrom" | "recvfromtcp" | "recvudp" | "wsarecvfrom") {
        line += &format!(" buf={}", u32::from(left.buf));
    }
    line
}

impl Case {
    /// A UDP socket (overlapped, or not) bound to 127.0.0.1, its address
    /// left at ADDRESS + 0x20.
    fn udp(&mut self, sync: bool) -> u32 {
        let u = self.p.ws2("WSASocketA", &[2, 2, 17, 0, 0, if sync { 0 } else { 1 }]);
        let at = ADDRESS + 0x20;
        self.p.m.write_bytes(at, &[2, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(self.p.ws2("bind", &[u64::from(u), u64::from(at), 16]), 0);
        self.p.m.write_u32(LEN, 16).unwrap();
        assert_eq!(self.p.ws2("getsockname", &[u64::from(u), u64::from(at), u64::from(LEN)]), 0);
        u
    }

    /// The socket `kind` blocks in, and its call: name, arguments and
    /// what its thread's memory holds first.
    fn blocking_call(&mut self, kind: &str, sync: bool) -> (u32, &'static str, Vec<u64>, Vec<(u32, Vec<u8>)>) {
        let size = self.p.ptr() as usize;
        let mut wsabuf = 64u64.to_le_bytes()[..size].to_vec();
        wsabuf.extend(&u64::from(BUF).to_le_bytes()[..size]);
        let mut writes = vec![(BUF, vec![b'Q'; 64]), (N, DEAD.to_le_bytes().to_vec()), (FROM_LEN, 16u32.to_le_bytes().to_vec()), (ARG + 0x80, wsabuf), (ARG + 0xC0, vec![0; 4])];
        let s = match kind {
            "recvfrom" | "recvudp" | "wsarecvfrom" => {
                let u = self.udp(sync);
                if kind == "recvudp" {
                    assert_eq!(self.p.ws2("connect", &[u64::from(u), u64::from(ADDRESS + 0x20), 16]), 0);
                }
                u
            }
            "accept" if sync => {
                let l = self.p.ws2("WSASocketA", &[2, 1, 6, 0, 0, 0]);
                self.p.m.write_bytes(ADDRESS + 0x40, &[2, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
                assert_eq!(self.p.ws2("bind", &[u64::from(l), u64::from(ADDRESS + 0x40), 16]), 0);
                assert_eq!(self.p.ws2("listen", &[u64::from(l), 8]), 0);
                self.p.m.write_u32(LEN, 16).unwrap();
                assert_eq!(self.p.ws2("getsockname", &[u64::from(l), u64::from(ADDRESS + 0x40), u64::from(LEN)]), 0);
                l
            }
            "accept" => self.l,
            _ => self.s,
        };
        let s64 = u64::from(s);
        let (name, args) = match kind {
            "recv" | "recvudp" => ("recv", vec![s64, u64::from(BUF), 64, 0]),
            "wsarecv" => ("WSARecv", vec![s64, u64::from(ARG + 0x80), 1, u64::from(N), u64::from(ARG + 0xC0), 0, 0]),
            "wsarecvfrom" => ("WSARecvFrom", vec![s64, u64::from(ARG + 0x80), 1, u64::from(N), u64::from(ARG + 0xC0), u64::from(FROM), u64::from(FROM_LEN), 0, 0]),
            "readfile" => ("ReadFile", vec![s64, u64::from(BUF), 64, u64::from(N), 0]),
            "recvfrom" | "recvfromtcp" => ("recvfrom", vec![s64, u64::from(BUF), 64, 0, u64::from(FROM), u64::from(FROM_LEN)]),
            "accept" => ("accept", vec![s64, 0, 0]),
            "send" => {
                // (32 MB taken first, the peer not reading: the next send waits.)
                let _hold = Hold::new(&self.lock);
                let big = 32usize << 20;
                self.p.m.write_bytes(0x0100_0000, &vec![7; big]).unwrap();
                assert_eq!(self.p.ws2("send", &[s64, 0x0100_0000, big as u64, 0]), big as u32, "cl-send-ov-close-fill");
                writes.push((ARG + 0x40, b"x".to_vec()));
                ("send", vec![s64, u64::from(ARG + 0x40), 1, 0])
            }
            "select" => {
                let mut set = vec![1, 0, 0, 0];
                set.resize(size, 0);
                set.extend(&s64.to_le_bytes()[..size]);
                writes.push((FDS, set));
                ("select", vec![0, u64::from(FDS), 0, 0, 0])
            }
            _ => {
                // A WSAPOLLFD: the socket, POLLRDNORM, revents 0x7777.
                let mut fd = s64.to_le_bytes()[..size].to_vec();
                fd.extend([0x00, 0x01, 0x77, 0x77]);
                writes.push((FDS, fd));
                ("WSAPoll", vec![u64::from(FDS), 1, u64::from(u32::MAX)])
            }
        };
        (s, name, args, writes)
    }

    /// closesocket (`close`) or CloseHandle (`handle`) of `s`: the
    /// probe's line (`ret=0 err=0` for either's success).
    fn close(&mut self, label: &str, s: u32, how: &str) -> String {
        let _hold = Hold::new(&self.lock);
        let ok = if how == "handle" { self.p.k32("CloseHandle", &[u64::from(s)]) != 0 } else { self.p.ws2("closesocket", &[u64::from(s)]) == 0 };
        assert!(ok, "{label}");
        format!("{label} ret=0 err=0")
    }
}

/// A call of an overlapped socket blocked on another thread, its socket
/// closed (`close`: closesocket, `handle`: CloseHandle) from this one:
/// the close returns at once, and the call ends with Windows' error, its
/// buffer, count and address length as they were.
fn closed_under(x64: bool, kind: &str, how: &str) {
    let mut case = Case::new(x64, false);
    let p = format!("cl-{kind}-ov-{how}");
    let (s, name, args, writes) = case.blocking_call(kind, false);
    let tid = crate::win32::tid::next_id();
    let call = case.blocked(name, args, writes, tid, s);
    let mut lines = vec![format!("{p}-waits waits=1"), case.close(&p, s, how)];
    lines.push(format!("{p}-end ended=1{}", result(kind, s, call.join().unwrap())));
    let want: Vec<String> = [format!("{p}-waits"), p.clone(), format!("{p}-end")].iter().map(|l| closes(l).to_string()).collect();
    assert_eq!(lines, want, "{} bits", case.p.ptr() * 8);
}

/// closesocket and CloseHandle from another thread end a blocked recv,
/// WSARecv, recvfrom (of a stream: WSAECONNABORTED) and send
/// (WSAECONNABORTED), a UDP socket's recv, recvfrom and WSARecvFrom and a
/// listener's accept (WSAEINTR), a select (1, the set left holding the
/// socket) and a WSAPoll (1, POLLNVAL).
fn closes_end_blocked_calls(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    for kind in ["recv", "wsarecv", "recvfrom", "recvfromtcp", "recvudp", "wsarecvfrom", "accept", "send", "select", "wsapoll"] {
        for how in ["close", "handle"] {
            closed_under(x64, kind, how);
        }
    }
}

#[test]
fn closing_a_socket_ends_the_calls_blocked_in_it_32_bit() {
    closes_end_blocked_calls(false);
}

#[test]
fn closing_a_socket_ends_the_calls_blocked_in_it_64_bit() {
    closes_end_blocked_calls(true);
}

/// A connect waits only on the bare-metal kernel (a host's connect is
/// made in the call): its error after a close is `blocking::error`'s,
/// pinned against Windows' lines, beside a stream's and a datagram's.
#[test]
fn a_closed_sockets_blocked_connect_ends_as_on_windows() {
    use super::End;
    let err = |label: &str| closes(label).split("err=").nth(1).unwrap().split(' ').next().unwrap().parse::<u32>().unwrap();
    let closed = |stream, handle| End::Closed { socket: 4, stream, handle };
    for kind in ["connect", "connectfar"] {
        assert_eq!(super::error(closed(false, false), "connect"), err(&format!("cl-{kind}-ov-close-end")));
        assert_eq!(super::error(closed(false, true), "connect"), err(&format!("cl-{kind}-ov-handle-end")));
    }
    assert_eq!(super::error(closed(true, false), "recv"), err("cl-recv-ov-close-end"));
    assert_eq!(super::error(closed(false, false), "recvfrom"), err("cl-recvfrom-ov-close-end"));
    assert_eq!(super::error(End::Cancelled, "connect"), err("cl-connect-ov-shrd-then"));
}

/// The closed socket's value given to a new socket before the blocked
/// call looks again: the call ends as closed, and the new socket keeps
/// the datagram waiting in it.
fn reused(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut case = Case::new(x64, false);
    let (u, v) = (case.udp(false), case.udp(false));
    {
        let _hold = Hold::new(&case.lock);
        case.p.m.write_bytes(ARG + 0x40, b"dg").unwrap();
        // (v sends to u.)
        case.p.m.write_u32(LEN, 16).unwrap();
        assert_eq!(case.p.ws2("getsockname", &[u64::from(u), u64::from(ADDRESS + 0x60), u64::from(LEN)]), 0);
        assert_eq!(case.p.ws2("sendto", &[u64::from(v), u64::from(ARG + 0x40), 2, 0, u64::from(ADDRESS + 0x60), 16]), 2);
    }
    // (The datagram there: macOS hands loopback data over later.)
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        {
            let _hold = Hold::new(&case.lock);
            assert_eq!(case.p.ws2("ioctlsocket", &[u64::from(u), 0x4004_667F, u64::from(ARG)]), 0);
            if case.p.m.read_u32(ARG).unwrap() > 0 {
                break;
            }
        }
        assert!(Instant::now() < deadline, "the datagram does not come");
        std::thread::sleep(Duration::from_millis(1));
    }
    let s = case.s;
    let tid = crate::win32::tid::next_id();
    let call = case.blocked("recv", vec![u64::from(s), u64::from(BUF), 64, 0], vec![(BUF, vec![b'Q'; 64])], tid, s);
    {
        let _hold = Hold::new(&case.lock);
        assert_eq!(case.p.ws2("closesocket", &[u64::from(s)]), 0);
        let mut shared = case.p.ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<super::WinSockState>();
        let entry = state.sockets.remove(&u).unwrap();
        state.sockets.insert(s, entry);
    }
    let (ret, error, _, left) = call.join().unwrap();
    assert_eq!((ret, error, left.buf), (-1, 10053, false), "{} bits", case.p.ptr() * 8);
    let _hold = Hold::new(&case.lock);
    assert_eq!(case.p.ws2("recv", &[u64::from(s), u64::from(BUF), 64, 0]), 2, "the new socket's datagram stayed");
}

#[test]
fn a_blocked_call_does_not_take_up_a_new_socket_given_the_closed_ones_value_32_bit() {
    reused(false);
}

#[test]
fn a_blocked_call_does_not_take_up_a_new_socket_given_the_closed_ones_value_64_bit() {
    reused(true);
}

/// A socket made without overlapped I/O: closesocket (`close`, the cx1579
/// lines) or CloseHandle (`handle`, cl1715) waits while another thread's
/// call of it waits, the call going on; CancelIoEx then ends only an
/// accept under closesocket. Data (or a connection) ends the call, then
/// the close returns 0.
fn synchronous_close(x64: bool, kind: &str, how: &str) {
    let mut case = Case::new(x64, true);
    let (s, name, args, writes) = case.blocking_call(kind, true);
    let p = if how == "close" { format!("cx-{kind}-sync-close") } else { format!("cl-{kind}-sync-handle") };
    let line = |label: &str| if how == "close" { windows(label) } else { closes(label) };
    let tid = crate::win32::tid::next_id();
    let waiting = case.blocked(name, args, writes, tid, s);
    let (process, lock, by_handle) = (Process(&case.p.ctx), case.lock.clone(), how == "handle");
    let closer = std::thread::spawn(move || {
        let process = process;
        let mut m = ThreadMemory { memory: Sparse::new(if x64 { 8 } else { 4 }), thread: crate::win32::tid::next_id() };
        let _hold = Hold::new(&lock);
        // (The test's process outlives the thread: it is joined first.)
        let ctx = unsafe { &*process.0 };
        if by_handle { call(ctx, &mut m, x64, "KERNEL32.dll", "CloseHandle", &[u64::from(s)]) == 1 } else { call(ctx, &mut m, x64, "ws2_32.dll", "closesocket", &[u64::from(s)]) == 0 }
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        {
            let _hold = Hold::new(&case.lock);
            if super::close_waits(&case.p.ctx, s) {
                break;
            }
        }
        assert!(Instant::now() < deadline, "the close does not wait");
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut lines = vec![format!("{p} {}waits=1", if how == "close" { "close-" } else { "" })];
    {
        let _hold = Hold::new(&case.lock);
        lines.push(format!("{p}-end ended={}", u32::from(!super::is_blocked(&case.p.ctx, s))));
        case.p.k32("CancelIoEx", &[u64::from(s), 0]);
    }
    let still = {
        let _hold = Hold::new(&case.lock);
        super::is_blocked(&case.p.ctx, s)
    };
    if still {
        lines.push(format!("{p}-then ended=0"));
        // (What ends it here: data, or a connection.)
        let _peer = if kind == "accept" {
            let port = { let _hold = Hold::new(&case.lock); u16::from_be_bytes(case.p.m.read_bytes(ADDRESS + 0x42, 2).unwrap().try_into().unwrap()) };
            Some(std::net::TcpStream::connect(("127.0.0.1", port)).unwrap())
        } else {
            assert_eq!(case.send(case.a, b"go"), 2);
            None
        };
        let (ended, closed) = (waiting.join().unwrap(), closer.join().unwrap());
        assert!(ended.0 != -1 && closed, "{p}: data or a connection ends it, then the close goes: {ended:?} {closed}");
    } else {
        lines.push(format!("{p}-then ended=1{}", result(kind, s, waiting.join().unwrap())));
        assert!(closer.join().unwrap(), "the close went once the call was over");
    }
    let want: Vec<String> = [p.clone(), format!("{p}-end"), format!("{p}-then")].iter().map(|l| line(l).to_string()).collect();
    assert_eq!(lines, want, "{} bits", case.p.ptr() * 8);
}

fn synchronous_closes(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    for kind in ["recv", "wsarecv", "readfile", "accept"] {
        for how in ["close", "handle"] {
            synchronous_close(x64, kind, how);
        }
    }
}

#[test]
fn closing_a_socket_without_overlapped_io_waits_for_its_calls_32_bit() {
    synchronous_closes(false);
}

#[test]
fn closing_a_socket_without_overlapped_io_waits_for_its_calls_64_bit() {
    synchronous_closes(true);
}

/// shutdown from another thread ends no blocked call (CancelIoEx then
/// does, WSAEINTR); of a listener it fails with WSAENOTCONN.
fn shut_under(x64: bool, kind: &str, how: &str) {
    let mut case = Case::new(x64, false);
    let p = format!("cl-{kind}-ov-{how}");
    let (s, name, args, writes) = case.blocking_call(kind, false);
    let tid = crate::win32::tid::next_id();
    let call = case.blocked(name, args, writes, tid, s);
    let mut lines = vec![format!("{p}-waits waits=1")];
    let how_arg = match how { "shrd" => 0, "shwr" => 1, _ => 2 };
    let before = {
        let _hold = Hold::new(&case.lock);
        super::rounds(&case.p.ctx)
    };
    lines.push(case.ret_err(&p, "shutdown", &[u64::from(s), how_arg]));
    // (Until the call has looked at its socket twice since, or ended.)
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        {
            let _hold = Hold::new(&case.lock);
            if call.is_finished() || super::rounds(&case.p.ctx) >= before + 2 {
                break;
            }
        }
        assert!(Instant::now() < deadline, "{p}: the call does not look again");
        std::thread::sleep(Duration::from_millis(1));
    }
    lines.push(format!("{p}-end ended={}", u32::from(call.is_finished())));
    case.cancel("cancel", s, None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !call.is_finished() {
        assert!(Instant::now() < deadline, "{p}: CancelIoEx does not end it");
        std::thread::sleep(Duration::from_millis(1));
    }
    lines.push(format!("{p}-then ended=1{}", result(kind, s, call.join().unwrap())));
    let want: Vec<String> = [format!("{p}-waits"), p.clone(), format!("{p}-end"), format!("{p}-then")].iter().map(|l| closes(l).to_string()).collect();
    assert_eq!(lines, want, "{} bits", case.p.ptr() * 8);
}

fn shutdowns(x64: bool) {
    if !outbound_sockets_permitted() {
        return;
    }
    for how in ["shrd", "shwr", "shboth"] {
        shut_under(x64, "accept", how);
    }
    // (SD_RECEIVE and SD_BOTH of a stream, and a UDP socket's shutdown,
    // are not yet as on Windows: #1741.)
    for kind in ["recv", "wsarecv", "select", "wsapoll"] {
        shut_under(x64, kind, "shwr");
    }
}

#[test]
fn a_shutdown_ends_no_blocked_call_32_bit() {
    shutdowns(false);
}

#[test]
fn a_shutdown_ends_no_blocked_call_64_bit() {
    shutdowns(true);
}
