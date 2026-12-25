//! ReadFileEx and WriteFileEx of a named pipe, an anonymous pipe and a
//! file (#1530): `bind1246.c apc1530` replayed in a 32-bit and a 64-bit
//! process, line for line against what Windows printed (a socket's lines
//! are `otw-win32-net`'s `winsock::routines_tests`). The routine is not
//! run: the calls an alertable wait makes are noted (`Noting`) and
//! printed as the probe's routine prints itself.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::own_code::testing::Noting;

const WINDOWS: &str = include_str!("testdata/apc1530-windows.txt");

const OVS: [u32; 4] = [0x6000, 0x6040, 0x6080, 0x60C0];
const N: u32 = 0x6300;
const N2: u32 = 0x6308;
const PIPE: u32 = 0x6400;
const PATH: u32 = 0x6500;
const ENDS: u32 = 0x6600;
const BUF: u32 = 0x7000;
const TEXT: u32 = 0x7200;
const DEAD: u32 = 0xdead;
const ROUTINE: u32 = 0x0040_1100;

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
    events: [u32; 4],
    handle: u32,
    line: String,
    ret: u32,
    gle: u32,
    _drive: crate::win32::crt::TestDir,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let drive = crate::win32::crt::TestDir::drive(if x64 { "apc1530w" } else { "apc1530n" });
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Noting::new(x64);
        // A pipe name of each test's own (pipe names are the machine's).
        let pipe: &[u8] = if x64 { b"\\\\.\\pipe\\apc1530w\0" } else { b"\\\\.\\pipe\\apc1530n\0" };
        m.write_bytes(PIPE, pipe).unwrap();
        m.write_bytes(PATH, b"C:\\apc1530.txt\0").unwrap();
        Self { ctx, m, x64, events: [0; 4], handle: 0, line: String::new(), ret: 0, gle: 0, _drive: drive }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 {
            Args::new(args.iter().map(|&a| if a >= 0xFFFF_FFF0 { u64::from(a) | 0xFFFF_FFFF_0000_0000 } else { u64::from(a) }).collect(), true)
        } else {
            Args::narrow(args)
        };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn ov(&mut self, i: usize, event: u32, offset: u32) -> u32 {
        let ov = OVS[i];
        self.m.write_bytes(ov, &[0; 32]).unwrap();
        let p = self.ptr();
        self.m.write_u32(ov + 2 * p, offset).unwrap();
        self.m.write_ptr(ov + 2 * p + 8, u64::from(event)).unwrap();
        self.events[i] = event;
        ov
    }

    /// ReadFileEx/WriteFileEx (SetLastError(0xdead) first).
    fn file_ex(&mut self, name: &str, h: u32, at: u32, length: u32, ov: u32) {
        self.handle = h;
        self.m.write_u32(N, DEAD).unwrap();
        self.call("SetLastError", &[DEAD]);
        self.ret = self.call(name, &[h, at, length, ov, ROUTINE]);
        self.gle = self.ctx.shared.borrow().last_error;
    }

    fn rfex(&mut self, h: u32, length: u32, ov: u32) {
        self.file_ex("ReadFileEx", h, BUF, length, ov);
    }

    fn wfex(&mut self, h: u32, text: &str, ov: u32) {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        self.file_ex("WriteFileEx", h, TEXT, text.len() as u32, ov);
    }

    fn event(&mut self, i: usize) -> u32 {
        match self.events[i] {
            0 => 999,
            event => self.call("WaitForSingleObject", &[event, 0]),
        }
    }

    /// The probe's `a_line`. (Internal is as it was while a ReadFileEx is
    /// under way, #1584.)
    fn a_line(&mut self, label: &str) {
        let n = self.m.read_u32(N).unwrap();
        let internal = self.m.read_ptr(OVS[0]).unwrap();
        let event = self.event(0);
        self.line = format!("apc-{label} ret={} gle={} n={n} internal={internal:#x} event={event}", self.ret as i32, self.gle);
    }

    fn state(&mut self) {
        let internal = self.m.read_ptr(OVS[0]).unwrap();
        let place = OVS[0] + self.ptr();
        let high = self.m.read_ptr(place).unwrap();
        let event = self.event(0);
        self.line += &format!(" now internal={internal:#x} high={high} event={event}");
    }

    fn calls(&mut self) {
        let made = std::mem::take(&mut self.m.calls);
        self.line += &format!(" calls={}", made.len());
        for (routine, args) in made {
            assert_eq!(routine, ROUTINE);
            assert_eq!(args.len(), 3, "a file routine's three arguments");
            let (err, bytes, ov) = (args[0], args[1], args[2] as u32);
            let index = OVS.iter().position(|&o| o == ov).map_or(-1, |i| i as i32);
            let (internal, high) = (self.m.read_ptr(ov).unwrap(), self.m.read_ptr(ov + self.ptr()).unwrap());
            self.m.write_u32(N2, DEAD).unwrap();
            let ret = self.call("GetOverlappedResult", &[self.handle, ov, N2, 0]);
            let gle = if ret != 0 { 0 } else { self.ctx.shared.borrow().last_error };
            let n = self.m.read_u32(N2).unwrap();
            self.line += &format!(" [err={err:#x} bytes={bytes} ov={index} flags=999 tid=same internal={internal:#x} high={high} gor={ret}/{n}/{gle}]");
        }
    }

    fn settle(&mut self) {
        for _ in 0..5 {
            crate::win32::ipc::poll(&self.ctx, &mut self.m);
            crate::win32::io_routines::look(&self.ctx, &mut self.m);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn sleepex(&mut self, ms: u32) {
        self.settle();
        let start = Instant::now();
        let w = self.call("SleepEx", &[ms, 1]);
        // took=1: the call waited its whole timeout (and that is longer than
        // 150 ms). Decided from what the call did (timed out, or was woken
        // by a routine), not from the clock: under load a call let go at
        // once can take longer than 150 ms (#2107). A real timeout must
        // have passed, though.
        if w == 0 {
            assert!(start.elapsed() >= Duration::from_millis(u64::from(ms) * 4 / 5), "SleepEx({ms}) timed out early");
        }
        let took = u32::from(w == 0 && ms > 150);
        self.line += &format!(" sleepex={w} took={took}");
        self.calls();
    }

    fn plain(&mut self) {
        self.settle();
        self.call("Sleep", &[10]);
        self.line += " sleep";
        self.calls();
    }

    fn check(&mut self, label: &str) {
        assert_eq!(self.line, windows(label, self.x64), "{label}");
        self.line.clear();
    }
}

/// ReadFileEx and WriteFileEx of a named pipe (byte mode), then an
/// anonymous pipe's read end.
fn pipes(x64: bool) {
    let mut p = Probe::new(x64);
    // PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE.
    let server = p.call("CreateNamedPipeA", &[PIPE, 0x4000_0003, 0, 1, 4096, 4096, 0, 0]);
    let client = p.call("CreateFileA", &[PIPE, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0]);
    assert_ne!(client, u32::MAX);
    let ov3 = p.ov(3, 0, 0);
    p.call("ConnectNamedPipe", &[server, ov3]);
    p.m.write_bytes(TEXT + 0x100, b"abclaterabcd").unwrap();
    let ov3 = p.ov(3, 0, 0);
    p.call("WriteFile", &[client, TEXT + 0x100, 3, N2, ov3]);

    let ov = p.ov(0, 0, 0);
    p.rfex(server, 64, ov);
    p.a_line("pipe-rfex-ready");
    p.plain();
    p.sleepex(500);
    p.check("pipe-rfex-ready");

    let ov = p.ov(0, 0, 0);
    p.rfex(server, 64, ov);
    p.a_line("pipe-rfex-pending");
    let ov3 = p.ov(3, 0, 0);
    p.call("WriteFile", &[client, TEXT + 0x103, 5, N2, ov3]);
    p.settle();
    p.state();
    p.sleepex(500);
    p.check("pipe-rfex-pending");

    let ov = p.ov(0, 0, 0);
    p.wfex(server, "back", ov);
    p.a_line("pipe-wfex");
    p.sleepex(500);
    p.check("pipe-wfex");

    let ov = p.ov(0, 0, 0);
    p.rfex(server, 2, ov);
    p.a_line("pipe-rfex-short");
    let ov3 = p.ov(3, 0, 0);
    p.call("WriteFile", &[client, TEXT + 0x108, 4, N2, ov3]);
    p.sleepex(500);
    p.check("pipe-rfex-short");
    let ov = p.ov(0, 0, 0);
    p.rfex(server, 64, ov);
    p.a_line("pipe-rfex-rest");
    p.sleepex(500);
    p.check("pipe-rfex-rest");

    let ov = p.ov(0, 0, 0);
    p.rfex(server, 64, ov);
    p.a_line("pipe-rfex-cancel");
    p.call("CancelIo", &[server]);
    p.sleepex(500);
    p.check("pipe-rfex-cancel");

    let ov = p.ov(0, 0, 0);
    p.rfex(server, 64, ov);
    p.a_line("pipe-rfex-broken");
    p.call("CloseHandle", &[client]);
    p.sleepex(500);
    p.check("pipe-rfex-broken");
    let ov = p.ov(0, 0, 0);
    p.rfex(server, 64, ov);
    p.a_line("pipe-rfex-after");
    p.sleepex(100);
    p.check("pipe-rfex-after");
    p.call("CloseHandle", &[server]);

    // An anonymous pipe: TRUE, its routine never called.
    assert_eq!(p.call("CreatePipe", &[ENDS, ENDS + 8, 0, 0]), 1);
    let (read, write) = (p.m.read_u32(ENDS).unwrap(), p.m.read_u32(ENDS + 8).unwrap());
    p.m.write_bytes(TEXT, b"abc").unwrap();
    assert_eq!(p.call("WriteFile", &[write, TEXT, 3, N2, 0]), 1);
    let ov = p.ov(0, 0, 0);
    p.rfex(read, 64, ov);
    p.a_line("anon-rfex");
    p.sleepex(100);
    p.check("anon-rfex");
}

/// ReadFileEx and WriteFileEx of a file opened with overlapped I/O, and
/// WriteFileEx of one without.
fn files(x64: bool) {
    let mut p = Probe::new(x64);
    let ev = p.call("CreateEventA", &[0, 1, 0, 0]);
    // CREATE_ALWAYS, FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE.
    let f = p.call("CreateFileA", &[PATH, 0xC000_0000, 0, 0, 2, 0x4400_0000, 0]);
    assert_ne!(f, u32::MAX);
    let ov = p.ov(0, 0, 0);
    p.wfex(f, "hello", ov);
    p.a_line("file-wfex");
    p.plain();
    p.sleepex(500);
    p.check("file-wfex");

    p.call("ResetEvent", &[ev]);
    let ov = p.ov(0, ev, 0);
    p.rfex(f, 64, ov);
    p.a_line("file-rfex");
    p.sleepex(500);
    p.state();
    p.check("file-rfex");

    let ov = p.ov(0, 0, 5);
    p.rfex(f, 64, ov);
    p.a_line("file-rfex-eof");
    p.sleepex(100);
    p.check("file-rfex-eof");

    let ov = p.ov(0, 0, 2);
    p.rfex(f, 2, ov);
    p.a_line("file-rfex-offset");
    p.sleepex(500);
    let got = String::from_utf8(p.m.read_bytes(BUF, 2).unwrap()).unwrap();
    p.line += &format!(" got={got}");
    p.check("file-rfex-offset");
    p.call("CloseHandle", &[f]);

    // Without overlapped I/O: done in the call, its routine queued. (A
    // 32-bit process's routine got 0 bytes and another OVERLAPPED on
    // Windows, WOW64's; OTW's gets what a 64-bit one's does.)
    let f = p.call("CreateFileA", &[PATH, 0xC000_0000, 0, 0, 2, 0x0400_0000, 0]);
    let ov = p.ov(0, 0, 0);
    p.wfex(f, "sync", ov);
    p.a_line("file-sync-wfex");
    p.sleepex(100);
    if x64 {
        p.check("file-sync-wfex");
    }
    p.call("CloseHandle", &[f]);
}

#[test]
fn read_file_ex_of_pipes_calls_its_routine_in_an_alertable_wait_32() {
    pipes(false);
}

#[test]
fn read_file_ex_of_pipes_calls_its_routine_in_an_alertable_wait_64() {
    pipes(true);
}

#[test]
fn read_file_ex_of_files_calls_its_routine_with_the_win32_error_32() {
    files(false);
}

#[test]
fn read_file_ex_of_files_calls_its_routine_with_the_win32_error_64() {
    files(true);
}

/// A thread's completion routine with four arguments goes in turn with
/// QueueUserAPC's calls; one that ended goes with its thread.
#[test]
fn completion_routines_are_queued_in_turn_and_forgotten_with_their_thread() {
    let mut apcs = crate::win32::apc::Apcs::default();
    apcs.queue_routine(1, 0x1000, &[0, 3, 0x6000, 0]);
    apcs.queue(1, 0x2000, 7);
    apcs.queue_routine(1, 0x3000, &[0x26, 0, 0x6040]);
    apcs.queue_routine(2, 0x1000, &[0, 1, 0x6080, 0]);
    assert_eq!(apcs.queued_to(1), vec![(0x1000, vec![0, 3, 0x6000, 0]), (0x2000, vec![7]), (0x3000, vec![0x26, 0, 0x6040])]);
    apcs.forget_thread(2);
    assert!(apcs.queued_to(2).is_empty());
}

/// `pipe1518.exe x1579`'s output on Windows (Server 2025, 64-bit; the
/// lines replayed here were the same on 2022 and in 32-bit processes).
const X1579: &str = include_str!("testdata/pipe1518-x1579-windows.txt");

impl Probe {
    /// The probe's x_fields: the OVERLAPPED as it is now.
    fn x_fields(&mut self, label: &str, ov: u32) -> String {
        let p = self.ptr();
        let (internal, high, event) = (self.m.read_ptr(ov).unwrap(), self.m.read_ptr(ov + p).unwrap(), self.m.read_ptr(ov + 2 * p + 8).unwrap());
        format!("{label} internal={} high={high} event={}", hex(internal), hex(event))
    }

    /// The probe's x_alert: SleepEx(1000, TRUE), the routine printing the
    /// OVERLAPPED as it finds it.
    fn x_alert(&mut self, label: &str) -> String {
        self.settle();
        let w = self.call("SleepEx", &[1000, 1]);
        let mut line = label.to_string();
        for (routine, args) in std::mem::take(&mut self.m.calls) {
            assert_eq!(routine, ROUTINE);
            let fields = self.x_fields("", args[2] as u32);
            line += &format!(" routine err={} n={}{fields}", args[0], args[1]);
        }
        line + &format!(" sleep={w}")
    }

    /// The probe's x_ex: ReadFileEx or WriteFileEx of `h`, its OVERLAPPED
    /// set to 0x1111, 0x2222, 0x3330 first, looked at under way, after
    /// `then` ended it (0: the other end reads or writes, 1: CancelIoEx,
    /// 2: the other end closes), after the routine ran.
    fn x_ex(&mut self, p: &str, h: u32, write: bool, length: u32, then: u32, other: u32) -> Vec<String> {
        let ov = OVS[0];
        let size = self.ptr();
        self.m.write_bytes(ov, &[0; 32]).unwrap();
        self.m.write_ptr(ov, 0x1111).unwrap();
        self.m.write_ptr(ov + size, 0x2222).unwrap();
        self.m.write_ptr(ov + 2 * size + 8, 0x3330).unwrap();
        if write {
            self.m.write_bytes(TEXT, &[0; 200]).unwrap();
            self.file_ex("WriteFileEx", h, TEXT, length, ov);
        } else {
            self.rfex(h, length, ov);
        }
        let mut lines = vec![format!("{p} ret={} gle={}", self.ret, if self.ret != 0 { 0 } else { self.gle })];
        lines.push(self.x_fields(&format!("{p}-pending"), ov));
        self.call("Sleep", &[10]);
        lines.push(self.x_fields(&format!("{p}-later"), ov));
        match then {
            0 if write => {
                self.call("ReadFile", &[other, BUF, 200, N2, 0]);
            }
            0 => {
                self.m.write_bytes(TEXT + 0x100, b"hello").unwrap();
                self.call("WriteFile", &[other, TEXT + 0x100, 5, N2, 0]);
            }
            1 => {
                self.call("CancelIoEx", &[h, ov]);
            }
            _ => {
                self.call("CloseHandle", &[other]);
            }
        }
        self.settle();
        lines.push(self.x_fields(&format!("{p}-ended"), ov));
        lines.push(self.x_alert(&format!("{p}-alert")));
        lines.push(self.x_fields(&format!("{p}-after"), ov));
        lines
    }
}

/// C's `%#lx`: 0 has no prefix.
fn hex(value: u64) -> String {
    let value = value as u32;
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

/// While a ReadFileEx or WriteFileEx is under way its OVERLAPPED is as
/// the program left it, Internal, InternalHigh and hEvent; at the end
/// Internal and InternalHigh say how it ended, before the routine runs,
/// and hEvent is never touched (`pipe1518.c x-ex-*`, #1584).
fn x1579(x64: bool) {
    let mut p = Probe::new(x64);
    let pipe: &[u8] = if x64 { b"\\\\.\\pipe\\x1579w\0" } else { b"\\\\.\\pipe\\x1579n\0" };
    p.m.write_bytes(PIPE, pipe).unwrap();
    // PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 16 bytes.
    let server = p.call("CreateNamedPipeA", &[PIPE, 0x4000_0003, 0, 4, 16, 16, 0, 0]);
    let client = p.call("CreateFileA", &[PIPE, 0xC000_0000, 0, 0, 3, 0, 0]);
    assert_ne!(client, u32::MAX);
    let mut ours = vec!["x-ex-open ret=1 gle=0".to_string()];
    ours.extend(p.x_ex("x-ex-read", server, false, 64, 0, client));
    ours.extend(p.x_ex("x-ex-read-cancel", server, false, 64, 1, client));
    ours.extend(p.x_ex("x-ex-write", server, true, 100, 0, client));
    ours.extend(p.x_ex("x-ex-read-broken", server, false, 64, 2, client));
    p.call("CloseHandle", &[server]);
    let windows: Vec<&str> = X1579.lines().filter(|l| l.starts_with("x-ex-")).collect();
    assert_eq!(ours, windows, "{} bits", if x64 { 64 } else { 32 });
}

#[test]
fn read_file_ex_leaves_the_overlapped_as_it_was_while_under_way_32() {
    x1579(false);
}

#[test]
fn read_file_ex_leaves_the_overlapped_as_it_was_while_under_way_64() {
    x1579(true);
}
