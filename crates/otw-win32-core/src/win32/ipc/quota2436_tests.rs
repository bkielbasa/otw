//! `pipe2436.c` (#2436) replayed in a 64-bit and a 32-bit process, line
//! for line against what Windows Server 2025 printed
//! (`testdata/pipe2436-windows.txt`; Server 2022 and the x86 build the
//! same): writes larger than the room in their reader's buffer with and
//! without a read waiting for them, pipes of 0 and 16 bytes, PIPE_NOWAIT
//! writes, an end closing while the other waits.
//!
//! Nothing here looks at a clock: a blocking call that "waits" is one
//! whose thread is noted as blocked (a read) or whose write is in the
//! pipe not done (a write); one that is "over" sent its result.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemoryAt;

const WINDOWS: &str = include_str!("../testdata/pipe2436-windows.txt");

const NAME: u64 = 0x1000;
const N: u64 = 0x1400;
const MODE: u64 = 0x1480;
const OUTS: u64 = 0x1500;
const IOSB: u64 = 0x1600;
const LOCAL: u64 = 0x1700;
const TEXT: u64 = 0x2000;
/// Each overlapped call's OVERLAPPED, and its buffer at `DATA` past it.
const OPS: u64 = 0x1_0000;
const DATA: u64 = 0x100;
const OV: u64 = 0x4000_0000;

struct Thread {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for Thread {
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
        self.memory.1
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

/// The probe's `Cfg`: a pipe's type, its out and in sizes, who writes.
#[derive(Clone, Copy)]
struct Cfg {
    msg: bool,
    out: u64,
    inn: u64,
    s2c: bool,
}

const fn cfg(msg: bool, out: u64, inn: u64, s2c: bool) -> Cfg {
    Cfg { msg, out, inn, s2c }
}

/// A blocking call on a thread of its own (the probe's `Blk`).
struct Blk {
    rx: ::std::sync::mpsc::Receiver<(u64, u32, u32)>,
    thread: u32,
    handle: u64,
    len: u64,
    write: bool,
    result: Option<(u64, u32, u32)>,
}

struct Probe {
    ctx: ApiContext,
    m: Thread,
    x64: bool,
    pid: u32,
    ops: Vec<u64>,
    pre: String,
    got: Vec<String>,
    lines: usize,
}

/// Where a call that is TRUE leaves the last error is not this probe's
/// (`message_tests`): both sides are compared without it.
fn plain(line: &str) -> String {
    if !line.contains("ret=1 ") {
        return line.to_string();
    }
    line.split(' ').filter(|word| !word.starts_with("gle=")).collect::<Vec<_>>().join(" ")
}

impl Probe {
    fn new(x64: bool, pid: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().pid = pid;
        let mut m = Thread { memory: Sparse::new(if x64 { 8 } else { 4 }), thread: crate::win32::tid::next_id() };
        m.write_bytes(TEXT as u32, &[b'w'; 256]).unwrap();
        Self { ctx, m, x64, pid, ops: Vec::new(), pre: String::new(), got: Vec::new(), lines: 0 }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        let dll = if name.starts_with("Nt") { "ntdll.dll" } else { "KERNEL32.dll" };
        let import = crate::win32::ImportName::ByName(name.into());
        let args = Args::new(args.to_vec(), self.x64);
        self.ctx.shared.borrow_mut().last_error = 0xDEAD;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    fn u32_at(&mut self, at: u64) -> u32 {
        self.m.read_u32_at(at).unwrap()
    }

    fn begin(&mut self, c: Cfg, what: &str) {
        self.pre = format!("{}-{}x{}-{} {what}", if c.msg { "msg" } else { "byte" }, c.out, c.inn, if c.s2c { "s2c" } else { "c2s" });
        self.got.clear();
    }

    fn say(&mut self, what: &str, text: String) {
        self.got.push(format!("{} {what}: {text}", self.pre));
    }

    /// The scenario's lines against Windows', all of them.
    fn check(&mut self) {
        let prefix = format!("{} ", self.pre);
        let windows: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with(&prefix)).collect();
        assert!(!windows.is_empty(), "no lines kept for {prefix}");
        for (i, line) in windows.iter().enumerate() {
            let got = self.got.get(i).map(|l| plain(l));
            assert_eq!(got.as_deref(), Some(plain(line).as_str()), "line {i} of {prefix}(x64 {})", self.x64);
        }
        assert_eq!(self.got.len(), windows.len(), "{prefix}");
        self.lines += windows.len();
    }

    /// The probe's `open_pair`: (the end that reads, the one that writes).
    fn pair(&mut self, c: Cfg, rflags: u64, wflags: u64) -> (u64, u64) {
        let name = format!("\\\\.\\pipe\\otw-2436-test-{}\0", crate::win32::tid::next_id());
        self.m.write_bytes(NAME as u32, name.as_bytes()).unwrap();
        let (sflags, cflags) = if c.s2c { (wflags, rflags) } else { (rflags, wflags) };
        let kind = if c.msg { 6 } else { 0 };
        let s = self.call("CreateNamedPipeA", &[NAME, 3 | sflags, kind, 1, c.out, c.inn, 0, 0]).0;
        let cl = self.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, cflags, 0]).0;
        assert!(s as u32 != u32::MAX && cl as u32 != u32::MAX, "{}", self.pre);
        if c.msg {
            self.m.write_u32(MODE as u32, 2).unwrap();
            assert_eq!(self.call("SetNamedPipeHandleState", &[cl, MODE, 0, 0]).0, 1);
        }
        if c.s2c { (cl, s) } else { (s, cl) }
    }

    /// A new OVERLAPPED with an event of its own; the call's index.
    fn op(&mut self, h: u64) -> (usize, u64) {
        let at = OPS + self.ops.len() as u64 * 0x400;
        self.ops.push(h);
        self.m.write_bytes(at as u32, &[0; 0x100]).unwrap();
        self.m.write_bytes((at + DATA) as u32, &[b'w'; 256]).unwrap();
        let event = self.call("CreateEventA", &[0, 1, 0, 0]).0;
        let ptr = u64::from(self.m.ptr_size());
        self.m.write_ptr_at(at + 2 * ptr + 8, event).unwrap();
        self.m.write_u32(N as u32, 77).unwrap();
        (self.ops.len() - 1, at)
    }

    fn started(&mut self, what: &str, verb: &str, len: u64, (ret, gle): (u64, u32), at: u64) {
        let (n, internal) = (self.u32_at(N), self.u32_at(at));
        self.say(what, format!("{verb} {len} ret={ret} gle={gle} n={n} internal=0x{internal:x}"));
    }

    fn rd(&mut self, what: &str, h: u64, len: u64) -> usize {
        let (op, at) = self.op(h);
        let answer = self.call("ReadFile", &[h, at + DATA, len, N, at]);
        self.started(what, "read", len, answer, at);
        op
    }

    fn wr(&mut self, what: &str, h: u64, len: u64) -> usize {
        let (op, at) = self.op(h);
        let answer = self.call("WriteFile", &[h, at + DATA, len, N, at]);
        self.started(what, "write", len, answer, at);
        op
    }

    /// The event of call `op`: WaitForSingleObject's answer for it now
    /// (what the program's wait would see: the pending calls looked at).
    fn event(&mut self, op: usize) -> u64 {
        poll(&self.ctx, &mut self.m);
        let at = OPS + op as u64 * 0x400;
        let ptr = u64::from(self.m.ptr_size());
        let event = self.m.read_ptr_at(at + 2 * ptr + 8).unwrap();
        self.call("WaitForSingleObject", &[event, 0]).0
    }

    fn look(&mut self, what: &str, op: usize) {
        let event = self.event(op);
        let at = OPS + op as u64 * 0x400;
        self.m.write_u32(N as u32, 77).unwrap();
        let h = self.ops[op];
        let (ret, gle) = self.call("GetOverlappedResult", &[h, at, N, 0]);
        let (n, internal) = (self.u32_at(N), self.u32_at(at));
        self.say(what, format!("event={event} ret={ret} gle={gle} n={n} internal=0x{internal:x}"));
    }

    /// The probe's bare look at a write whose handle is closed.
    fn event_only(&mut self, what: &str, op: usize) {
        let event = self.event(op);
        let internal = self.u32_at(OPS + op as u64 * 0x400);
        self.say(what, format!("{event} internal=0x{internal:x}"));
    }

    fn peek(&mut self, what: Option<&str>, h: u64) -> u32 {
        self.m.write_bytes(OUTS as u32, &[77, 0, 0, 0, 77, 0, 0, 0, 77, 0, 0, 0]).unwrap();
        let (ret, gle) = self.call("PeekNamedPipe", &[h, 0, 0, OUTS, OUTS + 4, OUTS + 8]);
        let (avail, left) = (self.u32_at(OUTS + 4), self.u32_at(OUTS + 8));
        if let Some(what) = what {
            self.say(what, format!("peek ret={ret} gle={gle} avail={avail} left={left}"));
        }
        if ret == 1 { avail } else { 0 }
    }

    fn local(&mut self, what: &str, h: u64) {
        self.m.write_bytes(LOCAL as u32, &[0xAA; 40]).unwrap();
        let status = self.call("NtQueryInformationFile", &[h, IOSB, LOCAL, 40, 24]).0 as u32;
        let v: Vec<u32> = (4..10).map(|i| self.u32_at(LOCAL + 4 * i)).collect();
        self.say(what, format!("local status=0x{status:x} in_quota={} readable={} out_quota={} write_quota={} state={} end={}", v[0], v[1], v[2], v[3], v[4], v[5]));
    }

    fn info(&mut self, what: &str, h: u64) {
        self.m.write_bytes(OUTS as u32, &[77, 0, 0, 0, 77, 0, 0, 0, 77, 0, 0, 0, 77, 0, 0, 0]).unwrap();
        let (ret, gle) = self.call("GetNamedPipeInfo", &[h, OUTS, OUTS + 4, OUTS + 8, OUTS + 12]);
        let v: Vec<u32> = (0..4).map(|i| self.u32_at(OUTS + 4 * i)).collect();
        self.say(what, format!("info ret={ret} gle={gle} flags={} out={} in={} most={}", v[0], v[1], v[2], v[3]));
    }

    /// The probe's `now`: a write with no OVERLAPPED.
    fn now(&mut self, what: &str, w: u64, len: u64) {
        self.m.write_u32(N as u32, 77).unwrap();
        let (ret, gle) = self.call("WriteFile", &[w, TEXT, len, N, 0]);
        let n = self.u32_at(N);
        self.say(what, format!("write {len} ret={ret} gle={gle} n={n}"));
    }

    /// The probe's `drain`.
    fn drain(&mut self, r: u64) {
        for _ in 0..40 {
            let (_, at) = self.op(r);
            let (ret, gle) = self.call("ReadFile", &[r, at + DATA, 256, N, at]);
            if ret == 1 || gle == ERROR_MORE_DATA {
                continue;
            }
            if gle == ERROR_IO_PENDING {
                assert_eq!(self.call("CancelIo", &[r]).0, 1);
                poll(&self.ctx, &mut self.m);
            }
            break;
        }
    }

    fn close(&mut self, h: u64) {
        assert_eq!(self.call("CloseHandle", &[h]).0, 1, "CloseHandle {h:#x}");
    }

    fn shut(&mut self, r: u64, w: u64) {
        self.close(w);
        self.close(r);
        self.check();
    }

    /// The probe's `blk`: ReadFile or WriteFile with no OVERLAPPED on a
    /// thread of its own.
    fn blk(&mut self, handle: u64, len: u64, write: bool) -> Blk {
        let (tx, rx) = ::std::sync::mpsc::channel();
        let (x64, pid, thread) = (self.x64, self.pid, crate::win32::tid::next_id());
        ::std::thread::spawn(move || {
            let mut p = Probe::new(x64, pid);
            p.m.thread = thread;
            p.m.write_u32(N as u32, 77).unwrap();
            let (ret, gle) = p.call(if write { "WriteFile" } else { "ReadFile" }, &[handle, TEXT, len, N, 0]);
            let _ = tx.send((ret, gle, p.u32_at(N)));
        });
        Blk { rx, thread, handle, len, write, result: None }
    }

    /// Whether the call of `b` waits: its write in the pipe and not done,
    /// or its read blocked with nothing to read and both ends open.
    fn waits(&self, b: &Blk) -> bool {
        let Some((pipe, side)) = pipe_end(&self.ctx, b.handle as u32) else { return false };
        let (pid, thread) = (self.pid, b.thread);
        if b.write {
            return kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| p.stalled[1 - side].iter().any(|s| (s.pid, s.thread) == (pid, thread) && !p.settled(1 - side, s.id))));
        }
        cancel::is_blocked(pid, thread) && kobj::with(|k| k.pipes.get(&pipe).is_some_and(|p| !p.waiting(side) && !p.closed[0] && !p.closed[1]))
    }

    /// The probe's `over`: whether the call came back, and with what.
    fn over(&mut self, what: &str, b: &mut Blk) -> bool {
        let verb = if b.write { "write" } else { "read" };
        let deadline = ::std::time::Instant::now() + ::std::time::Duration::from_secs(20);
        loop {
            if b.result.is_none() {
                b.result = b.rx.try_recv().ok();
            }
            if let Some((ret, gle, n)) = b.result {
                self.say(what, format!("{verb} {} over=1 ret={ret} gle={gle} n={n}", b.len));
                return true;
            }
            if self.waits(b) {
                self.say(what, format!("{verb} {} over=0", b.len));
                return false;
            }
            assert!(::std::time::Instant::now() < deadline, "{} {what}: neither over nor waiting", self.pre);
            ::std::thread::yield_now();
        }
    }

    // ---- info ----

    fn fresh(&mut self, c: Cfg) {
        self.begin(c, "fresh");
        let (r, w) = self.pair(c, OV, OV);
        self.info("reader", r);
        self.info("writer", w);
        self.local("reader", r);
        self.local("writer", w);
        self.shut(r, w);
    }

    // ---- ov ----

    fn read_first(&mut self, c: Cfg, want: u64, len: u64, locals: bool) {
        self.begin(c, &format!("rf{want}-{len}"));
        let (r, w) = self.pair(c, OV, OV);
        let a = self.rd("a", r, want);
        let b = self.wr("b", w, len);
        self.look("a", a);
        self.look("b", b);
        self.peek(Some("after"), r);
        if locals {
            self.local("reader", r);
            self.local("writer", w);
        }
        self.rd("rest", r, 100);
        self.look("b-after", b);
        self.shut(r, w);
    }

    fn two_reads(&mut self, c: Cfg) {
        self.begin(c, "rr4-10");
        let (r, w) = self.pair(c, OV, OV);
        let a = self.rd("a", r, 4);
        let a2 = self.rd("a2", r, 4);
        let b = self.wr("b", w, 10);
        self.look("a", a);
        self.look("a2", a2);
        self.look("b", b);
        self.peek(Some("after"), r);
        self.rd("rest", r, 100);
        self.look("b-after", b);
        self.shut(r, w);
    }

    fn write_first(&mut self, c: Cfg, len: u64, piece: u64) {
        self.begin(c, &format!("wf{len}-{piece}"));
        let (r, w) = self.pair(c, OV, OV);
        let b = self.wr("b", w, len);
        self.peek(Some("before"), r);
        self.local("reader", r);
        self.local("writer", w);
        for i in 0..24 {
            if self.peek(None, r) == 0 {
                break;
            }
            let what = format!("piece{i}");
            self.rd(&what, r, piece);
            self.look(&what, b);
            self.peek(Some(&what), r);
        }
        self.shut(r, w);
    }

    fn two_writes(&mut self, c: Cfg, first: u64, second: u64) {
        self.begin(c, &format!("ww{first}-{second}"));
        let (r, w) = self.pair(c, OV, OV);
        let a = self.wr("a", w, first);
        let b = self.wr("b", w, second);
        self.peek(Some("before"), r);
        for i in 0..4 {
            if self.peek(None, r) == 0 {
                break;
            }
            let what = format!("piece{i}");
            self.rd(&what, r, if i == 0 { 4 } else { 100 });
            self.look("a", a);
            self.look("b", b);
            self.peek(Some(&what), r);
        }
        self.shut(r, w);
    }

    fn zero(&mut self, c: Cfg) {
        self.begin(c, "zero");
        let (r, w) = self.pair(c, OV, OV);
        let b = self.wr("b", w, 0);
        self.peek(Some("before"), r);
        let a = self.rd("a", r, 100);
        self.look("b", b);
        self.wr("one", w, 1);
        self.look("a", a);
        self.peek(Some("after"), r);
        self.shut(r, w);
    }

    // ---- more ----

    /// The probe's `ex`: GetOverlappedResultEx. The time it is given is
    /// 1 ms here whatever the probe gave (the test does not sit out 50),
    /// and "waited" is that it ran out.
    fn ex(&mut self, what: &str, op: usize, ms: u64, alertable: u64) {
        let at = OPS + op as u64 * 0x400;
        self.m.write_u32(N as u32, 77).unwrap();
        let h = self.ops[op];
        let (ret, gle) = self.call("GetOverlappedResultEx", &[h, at, N, ms.min(1), alertable]);
        let n = self.u32_at(N);
        self.say(what, format!("ex {ms} {alertable} ret={ret} gle={gle} n={n} waited={}", u8::from(gle == 258)));
    }

    fn zero_behind(&mut self, c: Cfg) {
        self.begin(c, "wz20-0");
        let (r, w) = self.pair(c, OV, OV);
        let a = self.wr("a", w, 20);
        let z = self.wr("z", w, 0);
        self.look("z", z);
        self.peek(Some("before"), r);
        self.ex("a-0", a, 0, 0);
        self.ex("a-0-alertable", a, 0, 1);
        self.ex("a-50", a, 50, 0);
        self.ex("a-50-alertable", a, 50, 1);
        self.rd("first", r, 100);
        self.look("a", a);
        self.ex("a-done", a, 50, 0);
        self.peek(Some("between"), r);
        self.rd("second", r, 100);
        self.look("z-after", z);
        self.peek(Some("after"), r);
        self.shut(r, w);
    }

    // ---- nowait ----

    fn nowait(&mut self, c: Cfg) {
        self.begin(c, "nowait");
        let (r, w) = self.pair(c, OV, 0);
        self.m.write_u32(MODE as u32, if c.msg { 3 } else { 1 }).unwrap();
        let set = self.call("SetNamedPipeHandleState", &[w, MODE, 0, 0]).0;
        self.say("set", format!("ret={set}"));
        self.now("empty-pipe-0", w, 0);
        self.drain(r);
        for len in [1, 16, 20] {
            self.now(&format!("empty-pipe-{len}"), w, len);
            self.peek(Some(&format!("after-{len}")), r);
            self.drain(r);
        }
        self.now("first-10", w, 10);
        self.now("second-10", w, 10);
        self.peek(Some("after-10-10"), r);
        self.now("third-0", w, 0);
        self.peek(Some("after-0"), r);
        self.drain(r);
        for (name, want, len) in [("a", 100, 5), ("a4", 4, 10), ("a100", 100, 20), ("b4", 4, 30)] {
            let to = if want == 100 && len == 5 { "to-read-5".to_string() } else { format!("to-read{want}-{len}") };
            let a = self.rd(name, r, want);
            self.now(&to, w, len);
            self.look(name, a);
            self.peek(Some(&format!("after-{to}")), r);
            self.drain(r);
        }
        self.now("before-read-10", w, 10);
        self.rd("c4", r, 4);
        self.now("unread6-10", w, 10);
        self.now("unread6-11", w, 11);
        self.peek(Some("after-unread6"), r);
        self.shut(r, w);
    }

    // ---- close ----

    fn close_overlapped(&mut self, c: Cfg) {
        self.begin(c, "close-reader-ov-write");
        let (r, w) = self.pair(c, OV, OV);
        let b = self.wr("b", w, 20);
        self.close(r);
        self.look("b", b);
        self.wr("next", w, 1);
        self.close(w);
        self.check();

        self.begin(c, "close-writer-ov-write");
        let (r, w) = self.pair(c, OV, OV);
        let b = self.wr("b", w, 20);
        self.close(w);
        self.event_only("event", b);
        self.peek(Some("after"), r);
        self.rd("first", r, 4);
        self.event_only("event-after", b);
        self.rd("second", r, 100);
        self.rd("third", r, 100);
        self.close(r);
        self.check();

        self.begin(c, "close-writer-ov-read");
        let (r, w) = self.pair(c, OV, OV);
        let a = self.rd("a", r, 100);
        self.close(w);
        self.look("a", a);
        self.rd("next", r, 100);
        self.close(r);
        self.check();
    }

    fn close_blocking(&mut self, c: Cfg) {
        self.begin(c, "close-reader-blk-write");
        let (r, w) = self.pair(c, OV, 0);
        let mut t = self.blk(w, 20, true);
        self.over("b", &mut t);
        self.close(r);
        self.over("b-after", &mut t);
        self.close(w);
        self.check();

        self.begin(c, "close-writer-blk-read");
        let (r, w) = self.pair(c, 0, OV);
        let mut t = self.blk(r, 100, false);
        self.over("a", &mut t);
        self.close(w);
        self.over("a-after", &mut t);
        self.close(r);
        self.check();
    }

    // ---- blk ----

    fn blk_read_first(&mut self, c: Cfg, what: &str, rflags: u64, wflags: u64, len: u64) {
        self.begin(c, what);
        let (r, w) = self.pair(c, rflags, wflags);
        let mut a = self.blk(r, 100, false);
        self.over("a", &mut a);
        let mut b = self.blk(w, len, true);
        self.over("b", &mut b);
        // (The probe gives the read 3 s: until it has its result.)
        while a.result.is_none() {
            a.result = a.rx.recv_timeout(::std::time::Duration::from_secs(20)).ok();
            assert!(a.result.is_some(), "{} the read never ended", self.pre);
        }
        self.over("a-after", &mut a);
        self.peek(Some("after"), r);
        self.shut(r, w);
    }

    fn blk_write_first(&mut self, c: Cfg, len: u64, piece: u64) {
        self.begin(c, &format!("bwf{len}-{piece}"));
        let (r, w) = self.pair(c, OV, 0);
        let mut b = self.blk(w, len, true);
        let mut done = self.over("b", &mut b);
        self.peek(Some("before"), r);
        self.local("reader", r);
        for i in 0..24 {
            if self.peek(None, r) == 0 {
                break;
            }
            let what = format!("piece{i}");
            self.rd(&what, r, piece);
            if !done {
                done = self.over(&what, &mut b);
            }
            self.peek(Some(&what), r);
        }
        assert!(done, "{}", self.pre);
        self.shut(r, w);
    }

    fn blk_write_to_read(&mut self, c: Cfg, want: u64, len: u64) {
        self.begin(c, &format!("bwr{want}-{len}"));
        let (r, w) = self.pair(c, OV, 0);
        let a = self.rd("a", r, want);
        let mut b = self.blk(w, len, true);
        let over = self.over("b", &mut b);
        self.look("a", a);
        self.peek(Some("after"), r);
        if !over {
            self.rd("rest", r, 100);
            self.over("b-after", &mut b);
        }
        self.shut(r, w);
    }
}

const BYTE0: Cfg = cfg(false, 0, 0, false);
const BYTE16: Cfg = cfg(false, 16, 16, false);
const MSG0: Cfg = cfg(true, 0, 0, false);
const MSG16: Cfg = cfg(true, 16, 16, false);

/// The overlapped sections of the probe, the kept scenarios.
fn replay_overlapped(x64: bool) -> usize {
    let mut p = Probe::new(x64, crate::win32::tid::next_id());
    for c in [BYTE0, cfg(false, 0, 0, true), cfg(false, 0, 16, false), cfg(false, 16, 0, false), BYTE16, MSG0] {
        p.fresh(c);
    }
    for c in [BYTE0, MSG0] {
        p.read_first(c, 100, 1, false);
        p.zero(c);
    }
    for c in [BYTE0, BYTE16, MSG0, MSG16] {
        p.read_first(c, 4, 10, true);
        p.write_first(c, 10, 4);
    }
    p.read_first(BYTE0, 100, 20, false);
    for c in [BYTE0, BYTE16, MSG0] {
        p.two_reads(c);
        p.nowait(c);
    }
    for c in [BYTE16, MSG0] {
        p.two_writes(c, 20, 1);
    }
    for c in [BYTE0, MSG16] {
        p.close_overlapped(c);
        p.zero_behind(c);
    }
    // Whose buffer a write waits for: the server's in size for the
    // client's writes, its out size for its own.
    for c in [cfg(false, 0, 16, false), cfg(false, 0, 16, true), cfg(false, 16, 0, false), cfg(false, 16, 0, true)] {
        p.read_first(c, 4, 10, false);
    }
    p.lines
}

/// The blocking sections, the kept scenarios.
fn replay_blocking(x64: bool) -> usize {
    let mut p = Probe::new(x64, crate::win32::tid::next_id());
    for c in [BYTE0, MSG0] {
        p.blk_read_first(c, "brf-sync", 0, 0, 1);
        p.blk_read_first(c, "brf-ovhandle", OV, 0, 1);
        p.blk_write_first(c, 10, 4);
        p.blk_write_to_read(c, 100, 1);
        p.blk_write_to_read(c, 4, 10);
    }
    p.blk_read_first(BYTE0, "brf-both-ovhandle", OV, OV, 1);
    p.blk_read_first(BYTE0, "brf-sync20", 0, 0, 20);
    p.blk_write_to_read(BYTE0, 100, 20);
    p.blk_write_to_read(BYTE16, 4, 10);
    p.close_blocking(BYTE0);
    p.lines
}

fn kept() -> usize {
    WINDOWS.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).count()
}

#[test]
fn a_64_bit_programs_writes_past_the_room_wait_for_their_reads_as_on_windows() {
    assert_eq!(replay_overlapped(true) + replay_blocking(true), kept(), "every line Windows printed");
}

#[test]
fn a_32_bit_programs_writes_past_the_room_wait_for_their_reads_as_on_windows() {
    assert_eq!(replay_overlapped(false) + replay_blocking(false), kept(), "every line Windows printed");
}

/// The trace of #2436: a server thread blocked in ReadFile (no
/// OVERLAPPED) of an overlapped end of a message pipe whose buffers are 0
/// bytes; the client's WriteFile of one byte is done at once, and the
/// read has the byte.
#[test]
fn a_write_to_a_pipe_of_no_bytes_whose_read_waits_returns_at_once() {
    let mut p = Probe::new(true, crate::win32::tid::next_id());
    p.begin(MSG0, "issue");
    let (r, w) = p.pair(MSG0, OV, 0);
    let mut a = p.blk(r, 100, false);
    assert!(!p.over("a", &mut a), "the read waits");
    p.m.write_u32(N as u32, 77).unwrap();
    assert_eq!(p.call("WriteFile", &[w, TEXT, 1, N, 0]).0, 1);
    assert_eq!(p.u32_at(N), 1);
    assert_eq!(a.rx.recv_timeout(::std::time::Duration::from_secs(20)).map(|(ret, _, n)| (ret, n)), Ok((1, 1)));
    p.close(w);
    p.close(r);
}
