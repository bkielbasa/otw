//! A WriteFile of no bytes while a read waits (#2210) replayed against
//! what `pipezero2210.c` printed on Windows
//! (`testdata/pipezero2210-windows.txt`, Server 2025 x64; Server 2022 and
//! the x86 builds printed the same).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/pipezero2210-windows.txt");
const NAME: u32 = 0x1000;
const TEXT: u32 = 0x1800;
const N: u32 = 0x1C00;
/// Each read's OVERLAPPED and buffer.
const READS: [u32; 2] = [0x2000, 0x3000];
const DATA: u32 = 0x100;
const OVERLAPPED_FLAG: u64 = 0x4000_0000;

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
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

struct Process {
    ctx: ApiContext,
    m: Thread,
}

impl Process {
    fn new(pid: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = pid;
        Self { ctx, m: Thread { memory: Sparse::new(8), thread: crate::win32::tid::next_id() } }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let outcome = call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    /// The probe's `pair`: (server's end, client's end).
    fn pair(&mut self, mode: u64, flags: u64) -> (u64, u64) {
        let name = format!("\\\\.\\pipe\\zero2210-{}\0", crate::win32::tid::next_id());
        self.m.write_bytes(NAME, name.as_bytes()).unwrap();
        let s = self.call("CreateNamedPipeA", &[u64::from(NAME), 3 | flags, mode, 1, 512, 512, 0, 0]).0;
        let c = self.call("CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 3, flags, 0]).0;
        (s, c)
    }

    /// The probe's `start` of read `r`.
    fn start(&mut self, label: &str, r: usize, h: u64, len: u64) -> String {
        let at = READS[r];
        self.m.write_bytes(at, &[0; 0x200]).unwrap();
        let event = crate::win32::ntnative::kernel(&self.ctx, &mut self.m, "CreateEventA", &[0, 1, 0, 0]);
        self.m.write_ptr(at + 24, u64::from(event)).unwrap();
        self.m.write_u32(N, 77).unwrap();
        let (ret, gle) = self.call("ReadFile", &[h, u64::from(at + DATA), len, u64::from(N), u64::from(at)]);
        format!("{label} read ret={ret} gle={gle} n={}", self.m.read_u32(N).unwrap())
    }

    /// The probe's `look` at read `r`.
    fn look(&mut self, label: &str, r: usize, h: u64) -> String {
        let at = READS[r];
        poll(&self.ctx, &mut self.m);
        let event = self.m.read_ptr(at + 24).unwrap() as u32;
        let set = crate::win32::ntnative::kernel(&self.ctx, &mut self.m, "WaitForSingleObject", &[event, 0]);
        self.m.write_u32(N, 77).unwrap();
        let (ret, gle) = self.call("GetOverlappedResult", &[h, u64::from(at), u64::from(N), 0]);
        let n = self.m.read_u32(N).unwrap();
        let internal = self.m.read_u32(at).unwrap();
        let data = if ret == 1 { self.m.read_bytes(at + DATA, n as usize).unwrap() } else { Vec::new() };
        let gle = if ret == 1 { String::new() } else { format!(" gle={gle}") };
        format!("{label} event={set} ret={ret}{gle} n={n} internal=0x{internal:x} data=\"{}\"", String::from_utf8(data).unwrap())
    }

    /// The probe's `put`.
    fn put(&mut self, label: &str, h: u64, text: &str) -> String {
        let (ret, n) = self.write(h, text);
        format!("{label} write {} ret={ret} n={n}", text.len())
    }

    fn write(&mut self, h: u64, text: &str) -> (u64, u32) {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        self.m.write_u32(N, 77).unwrap();
        let ret = self.call("WriteFile", &[h, u64::from(TEXT), text.len() as u64, u64::from(N), 0]).0;
        (ret, self.m.read_u32(N).unwrap())
    }

    fn one(&mut self, p: &str, mode: u64, client_reads: bool, len: u64) -> Vec<String> {
        let (s, c) = self.pair(mode, OVERLAPPED_FLAG);
        let (r, w) = if client_reads { (c, s) } else { (s, c) };
        let (first, second) = (format!("{p}-first"), format!("{p}-second"));
        let mut lines = vec![self.start(&first, 0, r, len), self.put(&first, w, ""), self.look(&first, 0, r)];
        lines.extend([self.start(&second, 1, r, 16), self.put(&second, w, "go"), self.look(&second, 1, r), self.look(&format!("{first}-after"), 0, r)]);
        self.close(s, c);
        lines
    }

    fn two(&mut self, p: &str, mode: u64) -> Vec<String> {
        let (s, c) = self.pair(mode, OVERLAPPED_FLAG);
        let (a, b) = (format!("{p}-a"), format!("{p}-b"));
        let mut lines = vec![self.start(&a, 0, s, 16), self.start(&b, 1, s, 16), self.put(p, c, ""), self.look(&a, 0, s), self.look(&b, 1, s)];
        lines.extend([self.put(p, c, "go"), self.look(&format!("{a}-after"), 0, s), self.look(&format!("{b}-after"), 1, s)]);
        self.close(s, c);
        lines
    }

    fn close(&mut self, s: u64, c: u64) {
        for h in [c, s] {
            assert_eq!(self.call("CloseHandle", &[h]).0, 1);
        }
    }
}

#[test]
fn an_empty_write_ends_a_waiting_overlapped_read_of_a_message_pipe_only() {
    // (Where a write leaves the last error is `message_tests`'; a
    // GetOverlappedResult that is TRUE sets it to 0, which OTW's does not.)
    let windows: Vec<String> = WINDOWS
        .lines()
        .filter(|l| !l.starts_with("sync-") && !l.starts_with("anonymous"))
        .map(|l| if l.contains(" write ") { l.replace(" gle=57005", "") } else { l.replace("ret=1 gle=0", "ret=1") })
        .collect();
    let mut p = Process::new(crate::win32::tid::next_id());
    let mut got = p.one("byte-server", 0, false, 16);
    got.extend(p.one("byte-client", 0, true, 16));
    got.extend(p.one("byte-read0", 0, false, 0));
    got.extend(p.one("message", 6, false, 16));
    got.extend(p.one("message-as-bytes", 4, false, 16));
    got.extend(p.two("byte-two", 0));
    got.extend(p.two("message-two", 6));
    assert_eq!(got.len(), windows.len());
    for (got, windows) in got.iter().zip(&windows) {
        assert_eq!(got, windows);
    }
}

/// The probe's `sync_read`: whether the read ended by itself, its result
/// and count.
#[test]
fn an_empty_write_ends_a_blocked_read_of_a_message_pipe_only() {
    let mut p = Process::new(crate::win32::tid::next_id());
    let pid = p.ctx.shared.borrow().pid;
    let mut got = Vec::new();
    for (label, mode) in [("sync-byte", Some(0)), ("sync-message-as-bytes", Some(4)), ("anonymous", None)] {
        let (r, w) = match mode {
            Some(mode) => p.pair(mode, 0),
            None => {
                p.call("CreatePipe", &[u64::from(NAME), u64::from(NAME) + 8, 0, 0]);
                (p.m.read_ptr(NAME).unwrap(), p.m.read_ptr(NAME + 8).unwrap())
            }
        };
        let (tx, rx) = ::std::sync::mpsc::channel();
        let thread = crate::win32::tid::next_id();
        ::std::thread::spawn(move || {
            let mut p = Process::new(pid);
            p.m.thread = thread;
            let ret = p.call("ReadFile", &[r, u64::from(TEXT), 16, u64::from(N), 0]).0;
            let _ = tx.send((ret, p.m.read_u32(N).unwrap()));
        });
        while !cancel::is_blocked(pid, thread) {
            ::std::thread::yield_now();
        }
        assert_eq!(p.write(w, ""), (1, 0));
        // (A byte pipe's read has nothing to take: it waits for "go".)
        if mode != Some(4) {
            assert!(cancel::is_blocked(pid, thread), "{label}");
            assert_eq!(p.write(w, "go"), (1, 2));
        }
        let (ret, n) = rx.recv_timeout(::std::time::Duration::from_secs(10)).expect(label);
        got.push(format!("{label} read-over={} ret={ret} gle=57005 n={n}", if mode == Some(4) { 0 } else { 258 }));
        p.close(r, w);
    }
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| l.contains("read-over")).collect();
    assert_eq!(got, windows);
}
