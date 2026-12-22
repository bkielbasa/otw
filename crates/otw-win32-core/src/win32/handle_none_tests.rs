//! What the handle functions answer for a value that is no handle
//! (`handle1223.c`, #1223), against what Windows did
//! (`testdata/handle1223-windows.txt`, the same on Server 2025 and 2022,
//! 64-bit and 32-bit): a handle already closed, a value never handed out
//! and NULL fail every call with ERROR_INVALID_HANDLE; the pseudo
//! handles, a file and an event beside them. (The standard values are
//! not replayed here: on the runner they were pipes. `std_close_tests`
//! replays them, #1231.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/handle1223-windows.txt");
const FILE: &str = "C:\\Handle1223Dir\\handle1223.data";
const OUT: u32 = 0x2C00;

/// Windows' line for `name`.
fn windows(name: &str) -> String {
    let line = WINDOWS.lines().find(|l| l.starts_with(&format!("{name}:"))).unwrap_or_else(|| panic!("no `{name}`"));
    line.to_string()
}

pub(super) struct Process {
    pub(super) ctx: ApiContext,
    pub(super) m: Sparse,
    pub(super) x64: bool,
}

impl Process {
    pub(super) fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    /// KERNEL32's `name` with `strings` first (each written out), then
    /// `rest`: its value and last error (cleared before).
    pub(super) fn call(&mut self, name: &str, strings: &[&str], rest: &[u64]) -> (u64, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        let mut args = Vec::new();
        for (i, text) in strings.iter().enumerate() {
            let at = 0x0001_0000 + 0x4000 * i as u32;
            self.m.write_bytes(at, &crate::win32::nt6::testing::guest_string(name, text)).unwrap();
            args.push(u64::from(at));
        }
        args.extend_from_slice(rest);
        self.ctx.shared.borrow_mut().last_error = 0;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0).unwrap();
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(&args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    /// A handle value as the program passes it (-1 is all ones).
    pub(super) fn value(&self, handle: i64) -> u64 {
        if self.x64 { handle as u64 } else { u64::from(handle as u32) }
    }

    fn err_or(&mut self, out: &mut String, what: &str, name: &str, args: &[u64]) -> bool {
        match self.call(name, &[], args) {
            (0, code) => write!(out, ", {what} err {code}").unwrap(),
            _ => write!(out, ", {what} ok").unwrap(),
        }
        out.ends_with(" ok")
    }

    /// `handle1223.c`'s describe.
    fn describe(&mut self, name: &str, handle: i64, close: bool) -> String {
        let h = self.value(handle);
        let mut out = format!("{name}:");
        let (kind, code) = self.call("GetFileType", &[], &[h]);
        let kind = ["unknown", "disk", "char", "pipe"].get(kind as usize).copied().unwrap_or("unknown");
        write!(out, " type {kind}").unwrap();
        if code != 0 {
            write!(out, " (err {code})").unwrap();
        }
        self.m.write_u32(OUT, 0xDEAD).unwrap();
        match self.call("GetHandleInformation", &[], &[h, u64::from(OUT)]) {
            (0, code) => write!(out, ", information err {code}").unwrap(),
            _ => write!(out, ", information {}", self.m.read_u32(OUT).unwrap()).unwrap(),
        }
        self.err_or(&mut out, "set information", "SetHandleInformation", &[h, 1, 0]);
        self.err_or(&mut out, "size", "GetFileSizeEx", &[h, u64::from(OUT)]);
        self.err_or(&mut out, "flush", "FlushFileBuffers", &[h]);
        let me = self.value(-1);
        if self.err_or(&mut out, "duplicate", "DuplicateHandle", &[me, h, me, u64::from(OUT), 0, 0, 2]) {
            let copy = if self.x64 { self.m.read_u64(OUT).unwrap() } else { u64::from(self.m.read_u32(OUT).unwrap()) };
            assert_eq!(self.call("CloseHandle", &[], &[copy]).0, 1, "{name}: its copy");
        }
        if close {
            self.err_or(&mut out, "close", "CloseHandle", &[h]);
        }
        out
    }
}

fn drive() -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive("handle1223");
    std::fs::create_dir_all(drive.join("Handle1223Dir")).unwrap();
    drive
}

fn each_bitness(test: impl Fn(&mut Process)) {
    let _drive = drive();
    for x64 in [false, true] {
        test(&mut Process::new(x64));
    }
}

#[test]
fn a_closed_handle_is_no_handle_to_any_call_as_on_windows() {
    each_bitness(|p| {
        let file = p.call("CreateFileA", &[FILE], &[0xC000_0000, 0, 0, 2, 0, 0]).0;
        assert_eq!(p.call("CloseHandle", &[], &[file]).0, 1);
        assert_eq!(p.describe("closed", file as i64, true), windows("closed"), "x64 {}", p.x64);
        // A pipe's end, closed.
        let (read, write) = (OUT + 0x100, OUT + 0x108);
        assert_eq!(p.call("CreatePipe", &[], &[u64::from(read), u64::from(write), 0, 0]).0, 1);
        let end = u64::from(p.m.read_u32(read).unwrap());
        let other = u64::from(p.m.read_u32(write).unwrap());
        assert_eq!(p.call("CloseHandle", &[], &[end]).0, 1);
        assert_eq!(p.describe("closed", end as i64, true), windows("closed"), "a pipe's end, x64 {}", p.x64);
        assert_eq!(p.call("CloseHandle", &[], &[other]).0, 1);
    });
}

#[test]
fn a_value_never_handed_out_is_no_handle_as_on_windows() {
    // One far above the process's own handles (its files and finds
    // among them, #1464), one where its kernel objects are (`kobj`).
    each_bitness(|p| {
        for value in [0x0070_FFF0_i64, i64::from(crate::win32::kobj::FIRST_HANDLE + 0x00F0_0000)] {
            assert_eq!(p.describe("never handed out", value, true), windows("never handed out"), "{value:#x}, x64 {}", p.x64);
        }
    });
}

#[test]
fn null_is_no_handle_as_on_windows() {
    each_bitness(|p| assert_eq!(p.describe("null", 0, true), windows("null"), "x64 {}", p.x64));
}

#[test]
fn the_pseudo_handles_stay_handles_as_on_windows() {
    each_bitness(|p| {
        assert_eq!(p.describe("-1", -1, true), windows("-1"), "x64 {}", p.x64);
        assert_eq!(p.describe("-2", -2, true), windows("-2"), "x64 {}", p.x64);
    });
}

#[test]
fn a_file_and_an_event_stay_handles_as_on_windows() {
    each_bitness(|p| {
        let file = p.call("CreateFileA", &[FILE], &[0xC000_0000, 0, 0, 2, 0, 0]).0;
        assert_eq!(p.describe("file", file as i64, true), windows("file"), "x64 {}", p.x64);
        let event = p.call("CreateEventW", &[], &[0, 1, 0, 0]).0;
        assert_eq!(p.describe("event", event as i64, true), windows("event"), "x64 {}", p.x64);
    });
}
