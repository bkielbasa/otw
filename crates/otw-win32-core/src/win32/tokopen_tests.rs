//! TokenSource, the token open calls and DuplicateTokenEx's bits (#2371):
//! what `obj2369.c`'s "tokens" part did on Windows, done by a 32-bit and
//! a 64-bit process of the test's own and printed the same way, against
//! the lines it printed there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::security::{Sid, Token};

/// `scripts/windows-oracle/obj2369.c`'s "tokens" lines (runs in its
/// notes).
const WINDOWS: &str = include_str!("security/testdata/obj2369-tokens-windows.txt");

const OUT: u32 = 0x1000;
const NEED: u32 = 0x1100;
const FLAGS: u32 = 0x1200;
const INFO: u32 = 0x2000;
const ME: u64 = u64::MAX;
/// GetCurrentThread().
const THIS_THREAD: u64 = u64::MAX - 1;
/// What the probe leaves where an answer may be written (57005).
const UNTOUCHED: u32 = 0xDEAD;
const TOKEN_ALL_ACCESS: u64 = 0x000F_01FF;

/// The probe's ACCESSES.
const ACCESSES: [u64; 26] = [
    0, 0x1, 0x2, 0x4, 0x8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x0002_0000, 0x0002_0008, 0x0002_00E0, 0x0002_0000, 0xA, 0x000F_01FF, 0x200, 0x0010_0000, 0x208, 0x0100_0000,
    0x8000_0000, 0x4000_0000, 0x2000_0000, 0x1000_0000, 0x0200_0000, 0x0200_0200,
];
/// The probe's FEW.
const FEW: [u64; 5] = [0, 0x8, 0x200, 0x8000_0000, 0x0200_0000];
/// The probe's BITS.
const BITS: [u64; 19] = [
    0x200, 0x400, 0x8000, 0xFFFF, 0x0010_0000, 0x0010_0008, 0x208, 0x0001_0000, 0x0004_0000, 0x000F_0000, 0x001F_01FF, 0x0100_0000, 0x4000_0000, 0x1000_0000, 0x0200_0200,
    0x0200_0008, 0x20, 0x1, 0x10,
];

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    lines: Vec<String>,
}

impl Process {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.needs_nt = true;
            shared.pid = crate::win32::tid::next_id();
            shared.token = Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), false, "C:\\Users\\Alice", false);
        }
        Self { ctx, m: Sparse::new(ptr), x64: ptr == 8, lines: Vec::new() }
    }

    /// `dll`'s `name` after SetLastError(0xdead): its value and the last
    /// error.
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u32, u32) {
        self.ctx.shared.borrow_mut().last_error = UNTOUCHED;
        if self.x64 {
            // (A 64-bit thread's is in its TEB.)
            let teb = self.m.current_tib();
            self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, UNTOUCHED).unwrap();
        }
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.map_or(outcome.value, |wide| wide as u32), self.ctx.shared.borrow().last_error)
    }

    fn advapi(&mut self, name: &str, args: &[u64]) -> (u32, u32) {
        self.call("ADVAPI32.dll", name, args)
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("ntdll.dll", name, args).0
    }

    /// A call that gives a handle at OUT: what it returned, its error and
    /// the handle.
    fn handle(&mut self, dll: &str, name: &str, args: &[u64]) -> (u32, u32, u64) {
        self.m.write_ptr(OUT, 0).unwrap();
        let (value, error) = self.call(dll, name, args);
        (value, error, self.m.read_ptr(OUT).unwrap())
    }

    fn token(&mut self, access: u64) -> u64 {
        let (ok, _, handle) = self.handle("ADVAPI32.dll", "OpenProcessToken", &[ME, access, OUT.into()]);
        assert_ne!(ok, 0, "{access:#x}");
        handle
    }

    fn close(&mut self, handle: u64) {
        self.call("KERNEL32.dll", "CloseHandle", &[handle]);
    }

    /// The probe's `granted_of`.
    fn granted_of(&mut self, handle: u64) -> u32 {
        self.m.write_bytes(INFO, &[0; 64]).unwrap();
        self.nt("NtQueryObject", &[handle, 0, INFO.into(), 56, NEED.into()]);
        self.m.read_u32(INFO + 4).unwrap()
    }

    /// The probe's `source`.
    fn source(&mut self, label: &str, handle: u64, length: u64) {
        self.m.write_bytes(INFO, &[0xAA; 64]).unwrap();
        self.m.write_u32(NEED, UNTOUCHED).unwrap();
        let buffer = if length == 0 { 0 } else { u64::from(INFO) };
        let (ok, error) = self.advapi("GetTokenInformation", &[handle, 7, buffer, length, NEED.into()]);
        let said = if ok != 0 { "ok".to_string() } else { format!("err {error}") };
        let mut line = format!("source {label} len={length}: {said} need={}", self.m.read_u32(NEED).unwrap());
        if ok != 0 {
            let info = self.m.read_bytes(INFO, 16).unwrap();
            let name: String = info[..8].iter().map(|&c| if c > 32 && c < 127 { char::from(c).to_string() } else { format!("\\x{c:02x}") }).collect();
            line += &format!(" name={name} luid={}", if info[8..].iter().any(|&byte| byte != 0) { "set" } else { "0" });
        }
        self.lines.push(line);
    }

    /// The probe's `nt_source`.
    fn nt_source(&mut self, label: &str, handle: u64, length: u64) {
        self.m.write_u32(NEED, UNTOUCHED).unwrap();
        let buffer = if length == 0 { 0 } else { u64::from(INFO) };
        let status = self.nt("NtQueryInformationToken", &[handle, 7, buffer, length, NEED.into()]);
        self.lines.push(format!("nt-source {label} len={length}: status={status:#010x} need={}", self.m.read_u32(NEED).unwrap()));
    }

    /// The probe's `token_line` for ADVAPI32's `name`.
    fn token_line(&mut self, label: &str, access: u64, name: &str, args: &[u64]) {
        let (ok, error, handle) = self.handle("ADVAPI32.dll", name, args);
        if ok == 0 {
            self.lines.push(format!("{label} {access:#010x}: err {error}"));
            return;
        }
        let granted = self.granted_of(handle);
        self.lines.push(format!("{label} {access:#010x}: granted={granted:#08x}"));
        self.close(handle);
    }

    /// The probe's `nt_token_line` for NTDLL's `name`.
    fn nt_token_line(&mut self, label: &str, access: u64, name: &str, args: &[u64]) {
        let (status, _, handle) = self.handle("ntdll.dll", name, args);
        let mut line = format!("{label} {access:#010x}: status={status:#010x}");
        if status == 0 {
            self.m.write_u32(FLAGS, 0).unwrap();
            self.call("KERNEL32.dll", "GetHandleInformation", &[handle, FLAGS.into()]);
            line += &format!(" granted={:#08x} inherit={}", self.granted_of(handle), self.m.read_u32(FLAGS).unwrap() & 1);
            self.close(handle);
        }
        self.lines.push(line);
    }

    /// "ok" or "err N", a handle it gave closed.
    fn res(&mut self, dll: &str, name: &str, args: &[u64]) -> String {
        match self.handle(dll, name, args) {
            (0, error, _) => format!("err {error}"),
            (_, _, handle) => {
                self.close(handle);
                "ok".to_string()
            }
        }
    }
}

/// The probe's `tokens`.
fn probe(ptr: u32) -> Vec<String> {
    let mut me = Process::new(ptr);
    let out = u64::from(OUT);
    let all = me.token(TOKEN_ALL_ACCESS);
    let query = me.token(0x8);
    let source_only = me.token(0x10);
    let narrow = me.token(0xA);
    let (_, _, imp) = me.handle("ADVAPI32.dll", "DuplicateTokenEx", &[all, TOKEN_ALL_ACCESS, 0, 2, 2, out]);
    let (_, _, primary) = me.handle("ADVAPI32.dll", "DuplicateTokenEx", &[all, TOKEN_ALL_ACCESS, 0, 2, 1, out]);
    let event = u64::from(me.call("KERNEL32.dll", "CreateEventW", &[0, 1, 0, 0]).0);
    assert!(imp != 0 && primary != 0 && event != 0);

    // TokenSource.
    for length in [16, 64, 15, 8, 0] {
        me.source("every right", all, length);
    }
    me.source("may query", query, 16);
    me.source("may query", query, 0);
    me.source("may query the source", source_only, 16);
    me.source("may query the source", source_only, 0);
    me.source("an impersonation copy", imp, 16);
    me.source("a primary copy", primary, 16);
    me.source("an event", event, 16);
    for length in [16, 64, 15, 0] {
        me.nt_source("every right", all, length);
    }
    me.nt_source("may query", query, 16);
    me.nt_source("may query", query, 0);
    me.nt_source("may query the source", source_only, 16);

    // The process's token by NTDLL.
    for access in ACCESSES {
        me.nt_token_line("nt-process-token", access, "NtOpenProcessToken", &[ME, access, out]);
    }
    for access in FEW {
        me.nt_token_line("nt-process-token-ex", access, "NtOpenProcessTokenEx", &[ME, access, 0, out]);
    }
    for (label, attributes) in [("inherit", 2), ("kernel-handle", 0x200), ("bad-attributes", 0x8000_0000)] {
        me.nt_token_line(&format!("nt-process-token-ex {label}"), 0x8, "NtOpenProcessTokenEx", &[ME, 0x8, attributes, out]);
    }

    // The thread's token: none, then an impersonation copy's.
    for access in FEW {
        me.token_line("thread-token none", access, "OpenThreadToken", &[THIS_THREAD, access, 1, out]);
        me.nt_token_line("nt-thread-token none", access, "NtOpenThreadToken", &[THIS_THREAD, access, 1, out]);
    }
    let set = me.advapi("SetThreadToken", &[0, imp]).0;
    me.lines.push(format!("impersonates {set}"));
    for access in ACCESSES {
        me.token_line("thread-token", access, "OpenThreadToken", &[THIS_THREAD, access, 1, out]);
    }
    for access in ACCESSES {
        me.nt_token_line("nt-thread-token", access, "NtOpenThreadToken", &[THIS_THREAD, access, 1, out]);
    }
    for access in FEW {
        me.token_line("thread-token not-as-self", access, "OpenThreadToken", &[THIS_THREAD, access, 0, out]);
        me.nt_token_line("nt-thread-token-ex", access, "NtOpenThreadTokenEx", &[THIS_THREAD, access, 1, 0, out]);
    }
    me.nt_token_line("nt-thread-token-ex inherit", 0x8, "NtOpenThreadTokenEx", &[THIS_THREAD, 0x8, 1, 2, out]);

    // The thread's handle they need.
    let thread_id = u64::from(me.call("KERNEL32.dll", "GetCurrentThreadId", &[]).0);
    for rights in [0x0010_0000u64, 0x800, 0x40, 0x80, 0x100, 0x200, 0x001F_FFFF] {
        let thread = u64::from(me.call("KERNEL32.dll", "OpenThread", &[rights, 0, thread_id]).0);
        assert_ne!(thread, 0, "OpenThread {rights:#x}");
        let said = me.res("ADVAPI32.dll", "OpenThreadToken", &[thread, 0x8, 1, out]);
        me.lines.push(format!("thread-token by a thread handle {rights:#010x}: {said}"));
        let (status, _, handle) = me.handle("ntdll.dll", "NtOpenThreadToken", &[thread, 0x8, 1, out]);
        me.lines.push(format!("nt-thread-token by a thread handle {rights:#010x}: status={status:#010x}"));
        me.close(handle);
        me.close(thread);
    }
    let reverted = me.advapi("RevertToSelf", &[]).0;
    me.lines.push(format!("reverts {reverted}"));

    // The process's handle they need.
    let pid = u64::from(me.ctx.shared.borrow().pid);
    for rights in [0x0010_0000u64, 0x1000, 0x400, 0x10, 0x40, 0x001F_FFFF] {
        let process = u64::from(me.call("KERNEL32.dll", "OpenProcess", &[rights, 0, pid]).0);
        assert_ne!(process, 0, "OpenProcess {rights:#x}");
        let said = me.res("ADVAPI32.dll", "OpenProcessToken", &[process, 0x8, out]);
        me.lines.push(format!("process-token by a process handle {rights:#010x}: {said}"));
        let (status, _, handle) = me.handle("ntdll.dll", "NtOpenProcessToken", &[process, 0x8, out]);
        me.lines.push(format!("nt-process-token by a process handle {rights:#010x}: status={status:#010x}"));
        me.close(handle);
        me.close(process);
    }

    // Handles that are no process's or thread's, and no place for the
    // token.
    for access in [0x8, 0] {
        me.token_line("process-token no handle", access, "OpenProcessToken", &[0, access, out]);
        me.token_line("process-token an event", access, "OpenProcessToken", &[event, access, out]);
        me.nt_token_line("nt-process-token no handle", access, "NtOpenProcessToken", &[0, access, out]);
        me.nt_token_line("nt-process-token an event", access, "NtOpenProcessToken", &[event, access, out]);
        me.token_line("thread-token no handle", access, "OpenThreadToken", &[0, access, 1, out]);
        me.token_line("thread-token an event", access, "OpenThreadToken", &[event, access, 1, out]);
        me.nt_token_line("nt-thread-token no handle", access, "NtOpenThreadToken", &[0, access, 1, out]);
        me.nt_token_line("nt-thread-token an event", access, "NtOpenThreadToken", &[event, access, 1, out]);
    }
    let said = match me.advapi("OpenProcessToken", &[ME, 0x8, 0]) {
        (0, error) => format!("err {error}"),
        _ => "ok".to_string(),
    };
    me.lines.push(format!("process-token no place: {said}"));
    let status = me.nt("NtOpenProcessToken", &[ME, 0x8, 0]);
    me.lines.push(format!("nt-process-token no place: status={status:#010x}"));

    // DuplicateTokenEx asked for bits that are none of a token's, or that
    // its source's handle has not.
    for access in BITS {
        me.token_line("dup-ex", access, "DuplicateTokenEx", &[narrow, access, 0, 2, 2, out]);
    }
    me.lines
}

fn replay(ptr: u32) {
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#')).collect();
    let otw = probe(ptr);
    let wrong: Vec<String> = windows.iter().zip(&otw).filter(|(windows, otw)| windows != otw).map(|(windows, otw)| format!("{otw} (Windows: {windows})")).collect();
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(otw.len(), windows.len());
}

#[test]
fn tokens_opened_in_a_32_bit_process_as_on_windows() {
    replay(4);
}

#[test]
fn tokens_opened_in_a_64_bit_process_as_on_windows() {
    replay(8);
}

#[test]
fn statuses_of_an_open_that_failed() {
    let ctx = ApiContext::default();
    assert_eq!(status(&ctx, 5, 0), STATUS_ACCESS_DENIED);
    assert_eq!(status(&ctx, 1314, 0), STATUS_PRIVILEGE_NOT_HELD);
    assert_eq!(status(&ctx, 1008, 0), STATUS_NO_TOKEN);
    assert_eq!(status(&ctx, 998, 0), STATUS_ACCESS_VIOLATION);
    assert_eq!(status(&ctx, 6, 0), STATUS_INVALID_HANDLE, "no handle");
}
