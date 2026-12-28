//! `pipe2490.c` replayed in a 64-bit and a 32-bit process, line for line
//! against what Windows Server 2025 printed (Server 2022 and the x86 build
//! the same). A line of the probe is a script with its answers: the pipe
//! (its type, `o` or `y` for an overlapped or a synchronous server and
//! client, its size), then each step and what it said
//! (`scripts/windows-oracle/notes/pipe2490.md` lists the steps). The
//! replay runs the kept line's steps and compares each answer.
//!
//! Nothing here looks at a clock: a call on a thread of its own that says
//! `io` is one noted as waiting for something that has not come.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemoryAt;

#[path = "pipe2495_tests.rs"]
mod pipe2495;

const NAME: u64 = 0x1000;
const N: u64 = 0x1400;
const OUTS: u64 = 0x1500;
const IOSB: u64 = 0x1600;
const PEEK: u64 = 0x1800;
const TEXT: u64 = 0x2000;
/// Each overlapped call's OVERLAPPED, and its buffer at `DATA` past it.
const OPS: u64 = 0x1_0000;
const DATA: u64 = 0x100;
/// From one to the next.
const STRIDE: u64 = 0x8000;
const OV: u64 = 0x4000_0000;
const FSCTL_PIPE_PEEK: u64 = 0x11_400C;
const LIMIT: ::std::time::Duration = ::std::time::Duration::from_secs(20);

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

/// A call on a thread of its own (the probe's `Blk`).
struct Blk {
    rx: ::std::sync::mpsc::Receiver<String>,
    thread: u32,
    handle: u64,
    call: char,
    result: Option<String>,
}

struct Probe {
    ctx: ApiContext,
    m: Thread,
    x64: bool,
    pid: u32,
}

impl Probe {
    fn new(x64: bool, pid: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().pid = pid;
        let mut m = Thread { memory: Sparse::new(if x64 { 8 } else { 4 }), thread: crate::win32::tid::next_id() };
        m.write_bytes(TEXT as u32, &[b'w'; 256]).unwrap();
        Self { ctx, m, x64, pid }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        let dll = if name.starts_with("Nt") { "ntdll.dll" } else { "KERNEL32.dll" };
        let import = crate::win32::ImportName::ByName(name.into());
        let args = Args::new(args.to_vec(), self.x64);
        self.ctx.shared.borrow_mut().last_error = 0;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    fn u32_at(&mut self, at: u64) -> u32 {
        self.m.read_u32_at(at).unwrap()
    }

    /// `ret,gle`, the last error only of a call that failed.
    fn ret(&mut self, name: &str, args: &[u64]) -> String {
        let (ret, gle) = self.call(name, args);
        format!("{ret},{}", if ret == 0 { gle } else { 0 })
    }

    /// The call of a `Blk`, as its thread makes it.
    fn blocking(&mut self, call: char, handle: u64, len: u64) -> String {
        self.m.write_u32(N as u32, 0).unwrap();
        let args = [handle, TEXT, len, N, 0];
        let answer = match call {
            'r' => self.ret("ReadFile", &args),
            't' => self.ret("WriteFile", &args),
            'x' => self.ret("ConnectNamedPipe", &[handle, 0]),
            'f' => self.ret("FlushFileBuffers", &[handle]),
            'n' => return self.flush(handle, IOSB),
            _ => panic!("{call}"),
        };
        format!("{answer},{}", self.u32_at(N))
    }

    /// NtFlushBuffersFile with its status block at `iosb`.
    fn flush(&mut self, handle: u64, iosb: u64) -> String {
        let ptr = u64::from(self.m.ptr_size());
        for i in 0..2 {
            self.m.write_ptr_at(iosb + i * ptr, 0x55).unwrap();
        }
        let status = self.call("NtFlushBuffersFile", &[handle, iosb]).0 as u32;
        format!("{status:x},{:x},{:x}", self.u32_at(iosb), self.u32_at(iosb + ptr))
    }
}

/// One line's pipe and calls.
struct Run {
    p: Probe,
    message: bool,
    flags: [u64; 2],
    size: u64,
    /// The server's, the client's and the duplicate's handle.
    ends: [u64; 3],
    file: u64,
    event: u64,
    ops: Vec<(u64, u64)>,
    blks: Vec<Blk>,
}

impl Run {
    fn new(cfg: &str, x64: bool) -> Self {
        let mut p = Probe::new(x64, crate::win32::tid::next_id());
        let parts: Vec<&str> = cfg.split('/').collect();
        let flag = |s: &str| if s == "o" { OV } else { 0 };
        let (flags, size) = ([flag(parts[1]), flag(parts[2])], parts[3].parse().unwrap());
        let message = parts[0] == "msg";
        let ends = if parts[0] == "anon" {
            assert_eq!(p.call("CreatePipe", &[OUTS, OUTS + 8, 0, size]).0, 1);
            [p.m.read_ptr_at(OUTS).unwrap(), p.m.read_ptr_at(OUTS + 8).unwrap(), 0]
        } else {
            let name = format!("\\\\.\\pipe\\otw-2490-test-{}\0", crate::win32::tid::next_id());
            p.m.write_bytes(NAME as u32, name.as_bytes()).unwrap();
            let s = p.call("CreateNamedPipeA", &[NAME, 3 | flags[0], if message { 6 } else { 0 }, 1, size, size, 0, 0]).0;
            assert_ne!(s as u32, u32::MAX, "{cfg}");
            [s, 0, 0]
        };
        Self { p, message, flags, size, ends, file: 0, event: 0, ops: Vec::new(), blks: Vec::new() }
    }

    fn handle(&mut self, end: Option<char>) -> u64 {
        match end {
            Some('s') => self.ends[0],
            Some('c') => self.ends[1],
            Some('d') => self.ends[2],
            Some('f') => {
                if self.file == 0 {
                    let name = format!("C:\\pipe2490-{}.tmp\0", self.p.pid);
                    self.p.m.write_bytes(OUTS as u32, name.as_bytes()).unwrap();
                    // GENERIC_READ, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE.
                    self.file = self.p.call("CreateFileA", &[OUTS, 0x8000_0000, 0, 0, 2, 0x0400_0000, 0]).0;
                    assert_ne!(self.file as u32, u32::MAX);
                }
                self.file
            }
            Some('v') => {
                if self.event == 0 {
                    self.event = self.p.call("CreateEventA", &[0, 1, 0, 0]).0;
                }
                self.event
            }
            _ => 0,
        }
    }

    /// A new OVERLAPPED, with an event of its own if `mode` is `e`.
    fn op(&mut self, h: u64, mode: char) -> u64 {
        let at = OPS + self.ops.len() as u64 * STRIDE;
        self.p.m.write_bytes(at as u32, &[0; 0x100]).unwrap();
        self.p.m.write_bytes((at + DATA) as u32, &[b'w'; 256]).unwrap();
        let event = if mode == 'e' { self.p.call("CreateEventA", &[0, 1, 0, 0]).0 } else { 0 };
        let ptr = u64::from(self.p.m.ptr_size());
        self.p.m.write_ptr_at(at + 2 * ptr + 8, event).unwrap();
        self.ops.push((h, event));
        at
    }

    fn open(&mut self, access: u64) -> String {
        let (c, gle) = self.p.call("CreateFileA", &[NAME, access, 0, 0, 3, self.flags[1], 0]);
        if c as u32 == u32::MAX {
            return format!("0,{gle}");
        }
        self.ends[1] = c;
        if self.message {
            self.p.m.write_u32(OUTS as u32, 2).unwrap();
            assert_eq!(self.p.call("SetNamedPipeHandleState", &[c, OUTS, 0, 0]).0, 1);
        }
        "1".into()
    }

    /// FSCTL_PIPE_PEEK: the status, the status block, the buffer's four
    /// fields (`-`: left alone), how many bytes of data.
    fn peek(&mut self, h: u64, size: u64, event: u64, null: bool) -> String {
        let ptr = u64::from(self.p.m.ptr_size());
        self.p.m.write_bytes(PEEK as u32, &[0xAA; 256]).unwrap();
        for i in 0..2 {
            self.p.m.write_ptr_at(IOSB + i * ptr, 0x55).unwrap();
        }
        let status = self.p.call("NtFsControlFile", &[h, event, 0, 0, IOSB, FSCTL_PIPE_PEEK, 0, 0, if null { 0 } else { PEEK }, size]).0 as u32;
        let mut out = format!("{status:x},{:x},{:x}", self.p.u32_at(IOSB), self.p.u32_at(IOSB + ptr));
        for i in 0..4 {
            match self.p.u32_at(PEEK + 4 * i) {
                0xAAAA_AAAA => out += ",-",
                value => out += &format!(",{value:x}"),
            }
        }
        let bytes = self.p.m.read_bytes(PEEK as u32 + 16, 240).unwrap();
        out + &format!(",{}", bytes.iter().rposition(|&b| b != 0xAA).map_or(0, |i| i + 1))
    }

    /// Whether the call of `b` waits: noted so, and what it waits for not
    /// there.
    fn waits(&self, b: &Blk) -> bool {
        let Some((pipe, side)) = pipe_end(&self.p.ctx, b.handle as u32) else { return false };
        let (pid, thread) = (self.p.pid, b.thread);
        kobj::with(|k| {
            let Some(p) = k.pipes.get(&pipe) else { return false };
            match b.call {
                'r' => cancel::is_blocked(pid, thread) && !p.waiting(side) && !handed::is_done(p, side, (pid, thread)) && !p.closed[0] && !p.closed[1] && !p.disconnected,
                'x' => cancel::is_blocked(pid, thread) && !p.connected && !p.disconnected,
                'f' | 'n' => p.flushing(1 - side, pid, thread),
                _ => p.stalled[1 - side].iter().any(|s| (s.pid, s.thread) == (pid, thread) && !p.settled(1 - side, s.id)),
            }
        })
    }

    /// The answer of the call of thread `at`, or `waiting` while it waits
    /// (None: it must come back).
    fn look(&mut self, at: usize, waiting: Option<&str>) -> String {
        let deadline = ::std::time::Instant::now() + LIMIT;
        loop {
            if self.blks[at].result.is_none() {
                self.blks[at].result = self.blks[at].rx.try_recv().ok();
            }
            if let Some(result) = &self.blks[at].result {
                return result.clone();
            }
            if waiting.is_some() && self.waits(&self.blks[at]) {
                return waiting.unwrap().into();
            }
            if ::std::time::Instant::now() >= deadline {
                return "neither over nor waiting".into();
            }
            ::std::thread::yield_now();
        }
    }

    /// Step `t`, to which Windows said `windows`: what OTW says.
    fn step(&mut self, t: &str, windows: &str) -> String {
        let chars: Vec<char> = t.chars().collect();
        let end = chars.get(1).copied();
        let index = end.and_then(|c| c.to_digit(10)).unwrap_or(0) as usize;
        let mut dots = t.split('.').skip(1);
        let (first, second) = (dots.next().unwrap_or(""), dots.next().unwrap_or(""));
        let number: u64 = first.parse().unwrap_or(0);
        match chars[0] {
            'O' => {
                return self.open(match end {
                    Some('r') => 0x8000_0100,
                    Some('w') => 0x4000_0000,
                    _ => 0xC000_0000,
                })
            }
            'j' => return self.look(index, (windows == "stuck").then_some("stuck")),
            'k' => return self.look(index, Some("io")),
            'g' => {
                self.p.m.write_u32(N as u32, 0).unwrap();
                let at = OPS + index as u64 * STRIDE;
                let answer = self.p.ret("GetOverlappedResult", &[self.ops[index].0, at, N, 0]);
                return format!("{answer},{}", self.p.u32_at(N));
            }
            'e' => return self.p.call("WaitForSingleObject", &[self.ops[index].1, 0]).0.to_string(),
            'i' => {
                // (What the kernel would have written meanwhile.)
                poll(&self.p.ctx, &mut self.p.m);
                let (at, ptr) = (OPS + index as u64 * STRIDE, u64::from(self.p.m.ptr_size()));
                return format!("{:x},{:x}", self.p.u32_at(at), self.p.u32_at(at + ptr));
            }
            'Y' => return self.p.ret("CancelIoEx", &[self.ops[index].0, OPS + index as u64 * STRIDE]),
            'y' => {
                let handle = 0x7_7770;
                let thread = self.blks[index].thread;
                self.p.ctx.shared.borrow_mut().sync.objects.insert(handle, crate::win32::sync::Object::Thread { id: thread, exit: None });
                let answer = self.p.ret("CancelSynchronousIo", &[u64::from(handle)]);
                self.p.ctx.shared.borrow_mut().sync.objects.remove(&handle);
                return answer;
            }
            'D' => return self.p.ret("DisconnectNamedPipe", &[self.ends[0]]),
            'U' => {
                let me = if self.p.x64 { u64::MAX } else { u64::from(u32::MAX) };
                let ret = self.p.call("DuplicateHandle", &[me, self.ends[0], me, OUTS, 0, 0, 2]).0;
                self.ends[2] = self.p.m.read_ptr_at(OUTS).unwrap();
                return ret.to_string();
            }
            _ => {}
        }
        let h = self.handle(end);
        let side = usize::from(end == Some('c'));
        let mode = match second {
            "a" => if self.flags[side] != 0 { 'e' } else { 's' },
            mode => mode.chars().next().unwrap_or('n'),
        };
        match chars[0] {
            'w' => self.p.call("WaitForSingleObject", &[h, 0]).0.to_string(),
            'r' | 't' => {
                let at = if mode == 's' { 0 } else { self.op(h, mode) };
                self.p.m.write_u32(N as u32, 0).unwrap();
                let buffer = if at == 0 { TEXT } else { at + DATA };
                let answer = self.p.ret(if chars[0] == 'r' { "ReadFile" } else { "WriteFile" }, &[h, buffer, number, N, at]);
                format!("{answer},{}", self.p.u32_at(N))
            }
            'x' => {
                let at = self.op(h, first.chars().next().unwrap());
                self.p.ret("ConnectNamedPipe", &[h, at])
            }
            'N' => {
                let at = self.op(h, 'n');
                self.p.flush(h, at)
            }
            'b' => {
                let (tx, rx) = ::std::sync::mpsc::channel();
                let (x64, pid, thread) = (self.p.x64, self.p.pid, crate::win32::tid::next_id());
                let (call, len) = (first.chars().next().unwrap(), second.parse().unwrap_or(0));
                ::std::thread::spawn(move || {
                    let mut p = Probe::new(x64, pid);
                    p.m.thread = thread;
                    let _ = tx.send(p.blocking(call, h, len));
                });
                self.blks.push(Blk { rx, thread, handle: h, call, result: None });
                self.look(self.blks.len() - 1, Some("io"))
            }
            'm' => {
                self.p.m.write_bytes(OUTS as u32, &[0; 12]).unwrap();
                let answer = self.p.ret("PeekNamedPipe", &[h, 0, 0, OUTS, OUTS + 4, OUTS + 8]);
                format!("{answer},{},{}", self.p.u32_at(OUTS + 4), self.p.u32_at(OUTS + 8))
            }
            'p' => self.peek(h, number, 0, false),
            'B' => self.peek(h, number, 0, true),
            'E' => {
                let event = self.p.call("CreateEventA", &[0, 1, 0, 0]).0;
                let answer = self.peek(h, number, event, false);
                format!("{answer},{}", self.p.call("WaitForSingleObject", &[event, 0]).0)
            }
            'q' => self.p.ret("GetNamedPipeInfo", &[h, OUTS, OUTS + 4, OUTS + 8, OUTS + 12]),
            'h' => self.p.ret("GetNamedPipeHandleStateA", &[h, OUTS, OUTS + 4, 0, 0, 0, 0]),
            'H' => {
                self.p.m.write_u32(OUTS as u32, number as u32).unwrap();
                self.p.ret("SetNamedPipeHandleState", &[h, OUTS, 0, 0])
            }
            'l' => format!("{:x}", self.p.call("NtQueryInformationFile", &[h, IOSB, PEEK, 40, 24]).0),
            'z' => self.p.ret("CancelIo", &[h]),
            'Z' => self.p.ret("CancelIoEx", &[h, 0]),
            'C' => {
                let slot = self.ends.iter().position(|&e| e == h).unwrap();
                self.ends[slot] = 0;
                self.p.call("CloseHandle", &[h]).0.to_string()
            }
            'P' => u8::from(self.p.call("CreateIoCompletionPort", &[h, 0, 7, 1]).0 != 0).to_string(),
            'M' => self.p.call("SetFileCompletionNotificationModes", &[h, number]).0.to_string(),
            step => panic!("{step}"),
        }
    }

    /// What still waits is let go, and the handles closed.
    fn finish(mut self) {
        let deadline = ::std::time::Instant::now() + LIMIT;
        for at in 0..self.blks.len() {
            let handle = self.blks[at].handle as u32;
            while self.blks[at].result.is_none() {
                assert!(::std::time::Instant::now() < deadline, "a call that no cancel ends");
                quota::cancel_blocking(&self.p.ctx, Some(handle), None);
                cancel::cancel(&self.p.ctx, Some(handle), None);
                self.blks[at].result = self.blks[at].rx.try_recv().ok();
                ::std::thread::yield_now();
            }
        }
        for h in self.ends.into_iter().chain([self.file, self.event]).filter(|&h| h != 0) {
            assert_eq!(self.p.call("CloseHandle", &[h]).0, 1);
        }
        assert!(self.size > 0);
    }
}

/// Every line of `kept` replayed: how many, those that differ in the
/// panic, all of them.
pub(in crate::win32::ipc) fn replay(kept: &str, x64: bool) -> usize {
    let (mut lines, mut wrong) = (0, Vec::new());
    for line in kept.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        lines += 1;
        let mut words = line.split(' ').skip(1);
        let mut run = Run::new(words.next().unwrap(), x64);
        for word in words {
            let (step, windows) = word.split_once('=').unwrap();
            let got = run.step(step, windows);
            if got != windows {
                wrong.push(format!("{line}\n    {step}: {got}, Windows {windows}"));
                break;
            }
        }
        run.finish();
    }
    assert!(wrong.is_empty(), "x64 {x64}: {} of {lines} lines differ:\n{}", wrong.len(), wrong.join("\n"));
    lines
}

const WINDOWS: &str = include_str!("../testdata/pipe2490-windows.txt");

#[test]
fn a_64_bit_programs_wait_on_a_pipe_handle_follows_its_io_as_on_windows() {
    assert_eq!(replay(WINDOWS, true), 100);
}

#[test]
fn a_32_bit_programs_wait_on_a_pipe_handle_follows_its_io_as_on_windows() {
    assert_eq!(replay(WINDOWS, false), 100);
}

/// A thread that waits on the handle itself, with no time limit, while an
/// overlapped read without an event is under way: it is woken as the read
/// ends, though the write came from another thread.
#[test]
fn a_wait_under_way_on_a_pipe_handle_ends_as_its_read_does() {
    let mut run = Run::new("byte/o/o/64", true);
    assert_eq!(run.step("O", ""), "1");
    assert_eq!(run.step("rs.5.n", ""), "0,997,0");
    let (server, client, pid) = (run.ends[0], run.ends[1], run.p.pid);
    let writer = ::std::thread::spawn(move || {
        let mut p = Probe::new(true, pid);
        p.blocking('t', client, 5)
    });
    assert_eq!(run.p.call("WaitForSingleObject", &[server, u64::from(u32::MAX)]).0, 0);
    assert_eq!(writer.join().unwrap(), "1,0,5");
    assert_eq!(run.step("g0", ""), "1,0,5");
    run.finish();
}

/// What the wait of one handle of several takes: the pipe's end among
/// events, for any and for all.
#[test]
fn a_wait_on_a_pipe_handle_among_events_takes_its_event_too() {
    let mut run = Run::new("byte/o/o/64", true);
    assert_eq!(run.step("O", ""), "1");
    let event = run.p.call("CreateEventA", &[0, 1, 1, 0]).0;
    let (server, wait) = (run.ends[0], "WaitForMultipleObjects");
    for (i, h) in [server, event].into_iter().enumerate() {
        run.p.m.write_ptr_at(OUTS + 8 * i as u64, h).unwrap();
    }
    assert_eq!(run.p.call(wait, &[2, OUTS, 0, 0]).0, 1, "the event alone");
    assert_eq!(run.p.call(wait, &[2, OUTS, 1, 0]).0, 258);
    assert_eq!(run.step("ts.5.n", ""), "1,0,5");
    assert_eq!(run.p.call(wait, &[2, OUTS, 0, 0]).0, 0);
    assert_eq!(run.p.call(wait, &[2, OUTS, 1, 0]).0, 0);
    assert_eq!(run.step("ws", ""), "0", "no wait takes it");
    run.p.call("CloseHandle", &[event]);
    run.finish();
}
