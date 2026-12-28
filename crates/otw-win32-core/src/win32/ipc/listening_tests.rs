//! A named pipe's server end nobody connected to, whose client closed and
//! that was disconnected, against what Windows answered
//! scripts/windows-oracle/hang2300.c (testdata/hang2300-windows.txt,
//! #2300): the probe's calls made again through the system call interface
//! and OTW's answers printed as the probe printed Windows'. A write to a
//! listening end that succeeded, and the read after it that waited for a
//! client for ever, were where a program hung.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/hang2300-windows.txt");
const NAME: u32 = 0x1000;
const TEXT: u32 = 0x1800;
const BUF: u32 = 0x2000;
const COUNT: u32 = 0x2800;
const AVAILABLE: u32 = 0x2804;
const LEFT: u32 = 0x2808;
const OVERLAPPED: u32 = 0x3000;
const DUPLEX: u64 = 3;
const FILE_FLAG_OVERLAPPED: u64 = 0x4000_0000;

/// What Windows answered for a case (the line after `pipe CASE: `).
fn windows(case: &str) -> String {
    let start = format!("pipe {case}: ");
    let line = WINDOWS.lines().find(|line| line.starts_with(start.as_str())).unwrap_or_else(|| panic!("no line for {case}"));
    line.to_string()
}

/// A process, the pipe's name in its memory.
struct Process {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl Process {
    /// A 64-bit one.
    fn new(test: &str) -> Self {
        Self::of(test, true)
    }

    fn of(test: &str, wide: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let mut m = Sparse::new(if wide { 8 } else { 4 });
        m.write_bytes(NAME, format!("\\\\.\\pipe\\otw-hang2300-{test}-{pid}\0").as_bytes()).unwrap();
        m.write_bytes(TEXT, b"hello").unwrap();
        Self { ctx, m, wide }
    }

    fn sys(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.wide), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// `name`: its value and the last error (57005 when it set none).
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u64) {
        self.sys("SetLastError", &[0xDEAD]);
        let value = self.sys(name, args);
        (value, self.sys("GetLastError", &[]))
    }

    fn server(&mut self, open: u64, mode: u64) -> u64 {
        let h = self.sys("CreateNamedPipeA", &[u64::from(NAME), open, mode, 1, 1024, 1024, 0, 0]);
        assert_ne!(h as u32, u32::MAX, "CreateNamedPipeA");
        h
    }

    fn slot(&mut self, at: u32) -> u32 {
        self.m.read_u32(at).unwrap()
    }

    /// The probe's reads, writes and peek of `h`, each as the probe
    /// printed it.
    fn lines(&mut self, what: &str, h: u64, overlapped: bool) -> Vec<String> {
        let ov = if overlapped { u64::from(OVERLAPPED) } else { 0 };
        let mut lines = Vec::new();
        for (name, case, at, length) in
            [("WriteFile", "WriteFile", TEXT, 5), ("WriteFile", "WriteFile no bytes", TEXT, 0), ("ReadFile", "ReadFile", BUF, 32), ("ReadFile", "ReadFile no bytes", BUF, 0)]
        {
            self.m.write_bytes(OVERLAPPED, &[0; 32]).unwrap();
            self.m.write_u32(COUNT, 0xAAAA).unwrap();
            let (ok, error) = self.call(name, &[h, u64::from(at), length, u64::from(COUNT), ov]);
            lines.push(format!("pipe {what} {case}: {ok} error {error} count {:X}", self.slot(COUNT)));
        }
        for at in [COUNT, AVAILABLE, LEFT] {
            self.m.write_u32(at, 0xAAAA).unwrap();
        }
        let (ok, error) = self.call("PeekNamedPipe", &[h, u64::from(BUF), 32, u64::from(COUNT), u64::from(AVAILABLE), u64::from(LEFT)]);
        let (count, available, left) = (self.slot(COUNT), self.slot(AVAILABLE), self.slot(LEFT));
        lines.push(format!("pipe {what} PeekNamedPipe: {ok} error {error} count {count:X} available {available:X} left {left:X}"));
        lines
    }

    /// GetFileSize of `h`, without and with the high half, against
    /// Windows' line.
    fn same_size(&mut self, what: &str, h: u64) {
        self.m.write_u32(AVAILABLE, 0xAAAA).unwrap();
        for high in [0, u64::from(AVAILABLE)] {
            let (size, error) = self.call("GetFileSize", &[h, high]);
            assert_eq!(format!("pipe {what} GetFileSize: {size:X} error {error}"), windows(&format!("{what} GetFileSize")));
        }
        assert_eq!(self.slot(AVAILABLE), 0, "the high half");
    }

    /// OTW's lines for `what` against Windows'.
    fn same(&mut self, what: &str, h: u64, overlapped: bool) {
        for line in self.lines(what, h, overlapped) {
            let case = line.strip_prefix("pipe ").and_then(|rest| rest.split(": ").next()).unwrap().to_string();
            assert_eq!(line, windows(&case));
        }
    }
}

#[test]
fn a_byte_pipe_s_server_end_answers_as_windows_does_before_during_and_after_its_client() {
    let mut p = Process::new("byte");
    let server = p.server(DUPLEX, 0);
    // Nobody connected: nothing is written or read, and nothing waits.
    p.same("byte listening", server, false);
    let client = p.sys("CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 3, 0, 0]);
    assert_ne!(client as u32, u32::MAX);
    p.m.write_bytes(BUF + 0x100, b"abc").unwrap();
    p.m.write_u32(COUNT, 0xAAAA).unwrap();
    let (ok, error) = p.call("WriteFile", &[client, u64::from(BUF + 0x100), 3, u64::from(COUNT), 0]);
    assert_eq!(format!("pipe byte client WriteFile: {ok} error {error} count {:X}", p.slot(COUNT)), windows("byte client WriteFile"));
    assert_eq!(p.sys("CloseHandle", &[client]), 1);
    // The client's three bytes are still there: read, then gone.
    p.same("byte client closed with data", server, false);
    assert_eq!(p.m.read_bytes(BUF, 3).unwrap(), b"abc");
    p.same("byte client closed", server, false);
    let (ok, error) = p.call("DisconnectNamedPipe", &[server]);
    assert_eq!(format!("pipe byte DisconnectNamedPipe: {ok} error {error}"), windows("byte DisconnectNamedPipe"));
    p.same("byte disconnected", server, false);
}

/// #2350: written where the server only reads, read where it only writes.
#[test]
fn a_one_way_pipe_s_server_is_refused_the_other_way() {
    for wide in [true, false] {
        for (what, open, name) in [("inbound listening WriteFile", 1, "WriteFile"), ("outbound listening ReadFile", 2, "ReadFile")] {
            let mut p = Process::of("oneway", wide);
            let server = p.server(open, 0);
            p.m.write_u32(COUNT, 0xAAAA).unwrap();
            let (ok, error) = p.call(name, &[server, u64::from(BUF), 5, u64::from(COUNT), 0]);
            assert_eq!(format!("pipe {what}: {ok} error {error} count {:X}", p.slot(COUNT)), windows(what));
        }
    }
}

/// #2350: no bytes waiting at the end, no size.
#[test]
fn the_size_of_a_named_pipe_s_end_is_0() {
    for wide in [true, false] {
        let mut p = Process::of("size", wide);
        let server = p.server(DUPLEX, 0);
        p.same_size("byte listening", server);
        let client = p.sys("CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 3, 0, 0]);
        assert_ne!(client as u32, u32::MAX);
        assert_eq!(p.sys("CloseHandle", &[client]), 1);
        p.same_size("byte client closed", server);
        assert_eq!(p.sys("DisconnectNamedPipe", &[server]), 1);
        p.same_size("byte disconnected", server);
    }
}

#[test]
fn a_listening_server_end_of_any_kind_refuses_reads_writes_and_peeks_at_once() {
    // PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE; PIPE_NOWAIT; overlapped.
    for (what, open, mode) in [("message", DUPLEX, 4 | 2), ("nowait", DUPLEX, 1), ("overlapped", DUPLEX | FILE_FLAG_OVERLAPPED, 0)] {
        let mut p = Process::new(what);
        let server = p.server(open, mode);
        p.same(&format!("{what} listening"), server, open & FILE_FLAG_OVERLAPPED != 0);
    }
}

#[test]
fn a_write_after_the_client_came_is_kept_for_it() {
    let mut p = Process::new("kept");
    let server = p.server(DUPLEX, 0);
    let client = p.sys("CreateFileA", &[u64::from(NAME), 0xC000_0000, 0, 0, 3, 0, 0]);
    assert_eq!(p.call("WriteFile", &[server, u64::from(TEXT), 5, u64::from(COUNT), 0]).0, 1);
    assert_eq!(p.slot(COUNT), 5);
    assert_eq!(p.call("ReadFile", &[client, u64::from(BUF), 32, u64::from(COUNT), 0]).0, 1);
    assert_eq!(p.m.read_bytes(BUF, 5).unwrap(), b"hello");
}
