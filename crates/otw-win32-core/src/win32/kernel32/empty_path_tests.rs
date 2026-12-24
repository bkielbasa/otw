//! Empty and NULL path names (#1915): `empty1915.c`'s calls, made by a
//! 32-bit and a 64-bit process of the test's own, print what the program
//! printed on Windows Server 2025 and 2022 (x64 and x86 alike). VS Code's
//! Chromium opened "" for its ICU data; OTW opened the current folder and
//! let it be mapped.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;
use ::std::fmt::Write;

/// `scripts/windows-oracle/empty1915.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("../testdata/empty1915-windows.txt");

const GENERIC_READ: u64 = 0x8000_0000;
const GENERIC_WRITE: u64 = 0x4000_0000;
const FILE_APPEND_DATA: u64 = 4;
const OPEN_EXISTING: u64 = 3;
const OPEN_ALWAYS: u64 = 4;
const CREATE_ALWAYS: u64 = 2;
const BACKUP: u64 = 0x0200_0000;

/// Where things are in the process's memory: "" in both widths, ".",
/// the probe's folder, buffers.
const EMPTY: u64 = 0x1000;
const DOT_W: u64 = 0x1010;
const DIR: u64 = 0x1020;
const OUT: u64 = 0x2000;
const BUF: u64 = 0x3000;

struct Process {
    ctx: crate::win32::ApiContext,
    m: crate::win32::nt6::testing::Sparse,
    x64: bool,
    out: String,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 });
        m.write_bytes(EMPTY as u32, &[0; 4]).unwrap();
        m.write_bytes(DOT_W as u32, &[b'.', 0, 0, 0]).unwrap();
        m.write_bytes(DIR as u32, b"C:\\empty1915\0").unwrap();
        Self { ctx, m, x64, out: String::new() }
    }

    /// KERNEL32's `name` after SetLastError(0xdead): its whole value (as
    /// the program's register holds it) and last error.
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        // (A 64-bit thread's is in its TEB.)
        if self.x64 {
            let teb = self.m.current_tib();
            self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0xdead).unwrap();
        }
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let whole = if self.x64 { outcome.wide.unwrap_or_else(|| crate::kernel::syscall::widen(outcome.value)) } else { u64::from(outcome.value) };
        (whole, self.ctx.shared.borrow().last_error)
    }

    /// `empty1915.c`'s handle(): valid unless INVALID_HANDLE_VALUE or NULL
    /// as a HANDLE of the process's width; a valid one closed.
    fn handle(&mut self, label: &str, name: &str, args: &[u64]) -> u64 {
        let (h, e) = self.call(name, args);
        let invalid = if self.x64 { u64::MAX } else { u64::from(u32::MAX) };
        let ok = h != invalid && h != 0;
        writeln!(self.out, "{label} ok={} gle={e}", u32::from(ok)).unwrap();
        if ok {
            self.call("CloseHandle", &[h]);
        }
        h
    }

    /// `empty1915.c`'s value(): a DWORD.
    fn value(&mut self, label: &str, name: &str, args: &[u64]) {
        let (v, e) = self.call(name, args);
        writeln!(self.out, "{label} ret={} gle={e}", v as u32).unwrap();
    }
}

fn empty1915(p: &mut Process) -> String {
    p.call("CreateDirectoryA", &[DIR, 0]);
    p.call("SetCurrentDirectoryA", &[DIR]);
    p.handle("cf-w-empty-open", "CreateFileW", &[EMPTY, GENERIC_READ, 7, 0, OPEN_EXISTING, 0, 0]);
    p.handle("cf-w-empty-openalways", "CreateFileW", &[EMPTY, FILE_APPEND_DATA, 7, 0, OPEN_ALWAYS, 0, 0]);
    p.handle("cf-w-empty-create", "CreateFileW", &[EMPTY, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0]);
    p.handle("cf-w-empty-backup", "CreateFileW", &[EMPTY, GENERIC_READ, 7, 0, OPEN_EXISTING, BACKUP, 0]);
    p.handle("cf-w-null-open", "CreateFileW", &[0, GENERIC_READ, 7, 0, OPEN_EXISTING, 0, 0]);
    p.handle("cf-a-empty-open", "CreateFileA", &[EMPTY, GENERIC_READ, 7, 0, OPEN_EXISTING, 0, 0]);
    p.handle("cf-a-empty-create", "CreateFileA", &[EMPTY, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0]);
    p.handle("cf-a-null-open", "CreateFileA", &[0, GENERIC_READ, 7, 0, OPEN_EXISTING, 0, 0]);
    p.handle("cf-w-dot-open", "CreateFileW", &[DOT_W, GENERIC_READ, 7, 0, OPEN_EXISTING, 0, 0]);
    p.handle("cf-w-dot-backup", "CreateFileW", &[DOT_W, GENERIC_READ, 7, 0, OPEN_EXISTING, BACKUP, 0]);
    let (folder, _) = p.call("CreateFileW", &[DOT_W, GENERIC_READ, 7, 0, OPEN_EXISTING, BACKUP, 0]);
    p.handle("map-folder", "CreateFileMappingW", &[folder, 0, 2, 0, 0, 0]);
    p.handle("map-folder-size", "CreateFileMappingW", &[folder, 0, 2, 0, 4096, 0]);
    p.call("CloseHandle", &[folder]);
    p.value("attr-w-empty", "GetFileAttributesW", &[EMPTY]);
    p.value("attr-w-null", "GetFileAttributesW", &[0]);
    p.value("attr-a-empty", "GetFileAttributesA", &[EMPTY]);
    p.value("attr-a-null", "GetFileAttributesA", &[0]);
    p.value("attrex-w-empty", "GetFileAttributesExW", &[EMPTY, 0, BUF]);
    p.handle("find-w-empty", "FindFirstFileW", &[EMPTY, BUF]);
    p.handle("find-w-null", "FindFirstFileW", &[0, BUF]);
    p.handle("find-a-empty", "FindFirstFileA", &[EMPTY, BUF]);
    p.handle("findex-w-empty", "FindFirstFileExW", &[EMPTY, 1, BUF, 0, 0, 0]);
    p.value("full-w-empty", "GetFullPathNameW", &[EMPTY, 260, BUF, 0]);
    p.value("full-w-null", "GetFullPathNameW", &[0, 260, BUF, 0]);
    p.value("full-a-empty", "GetFullPathNameA", &[EMPTY, 260, BUF, 0]);
    p.value("long-w-empty", "GetLongPathNameW", &[EMPTY, BUF, 260]);
    p.m.write_bytes(OUT as u32, &[1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    p.value("mod-handleex-empty", "GetModuleHandleExW", &[2, EMPTY, OUT]);
    let module = if p.x64 { p.m.read_bytes(OUT as u32, 8).unwrap().iter().any(|&b| b != 0) } else { p.m.read_u32(OUT as u32).unwrap() != 0 };
    writeln!(p.out, "mod-handleex-empty-out nonzero={}", u32::from(module)).unwrap();
    p.handle("mod-load-empty", "LoadLibraryExW", &[EMPTY, 0, 0x800]);
    p.handle("mod-load-empty-plain", "LoadLibraryW", &[EMPTY]);
    p.value("dir-create-empty", "CreateDirectoryW", &[EMPTY, 0]);
    p.value("dir-remove-empty", "RemoveDirectoryW", &[EMPTY]);
    p.value("dir-delete-empty", "DeleteFileW", &[EMPTY]);
    p.value("dir-setcwd-empty", "SetCurrentDirectoryW", &[EMPTY]);
    core::mem::take(&mut p.out)
}

/// `empty1915.c`'s run in a process of `x64`, against Windows' output,
/// line by line (the first that differs named).
fn replay(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "empty1915-64" } else { "empty1915-32" });
    let mut me = Process::new(x64);
    let out = empty1915(&mut me);
    let differ: Vec<String> = out.lines().zip(WINDOWS.lines()).filter(|(o, w)| o != w).map(|(o, w)| format!("OTW {o} / Windows {w}")).collect();
    assert!(differ.is_empty(), "{}", differ.join("\n"));
    assert_eq!(out.lines().count(), WINDOWS.lines().count());
}

#[test]
fn empty_and_null_paths_in_a_32_bit_process_as_on_windows() {
    replay(false);
}

#[test]
fn empty_and_null_paths_in_a_64_bit_process_as_on_windows() {
    replay(true);
}
