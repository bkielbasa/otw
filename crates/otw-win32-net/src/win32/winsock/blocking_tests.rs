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
    fn blocked(&mut self, name: &'static str, args: Vec<u64>, writes: Vec<(u32, Vec<u8>)>, tid: u32, socket: u32) -> std::thread::JoinHandle<(i32, u32, u32)> {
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
            (ret, error, m.read_u32(N).unwrap_or(0))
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
    let (ret, error, n) = call.join().unwrap();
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
