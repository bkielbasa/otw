//! DeviceIoControl of a file and a folder that are no reparse points,
//! opened as Git for Windows' readlink opens them, replayed in a 32-bit
//! and a 64-bit process against what Windows Server 2025 printed
//! (`scripts/windows-oracle/dioctl1926.c`, run 51616182374, x64 and x86
//! the same; `testdata/dioctl1926-windows.txt`). OTW answered FALSE with
//! no last error, and `git init` stopped on "BUG: err_win_to_posix()
//! called without an error!" (#1926).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::win32::nt6::testing::{Sparse, guest_string};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/dioctl1926-windows.txt");
const NAME: u32 = 0x0001_0000;
const BUFFER: u32 = 0x0002_0000;
const GOT: u32 = 0x0003_0000;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Process {
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0).unwrap();
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    /// CreateFileW of `path` as Git's readlink opens it.
    fn open(&mut self, path: &str) -> u64 {
        self.m.write_bytes(NAME, &guest_string("W", path)).unwrap();
        let (handle, _) = self.call("CreateFileW", &[u64::from(NAME), 0, 7, 0, 3, 0x0220_0000, 0]);
        handle
    }

    fn ask(&mut self, out: &mut String, what: &str, handle: u64, code: u32, size: u32, null_out: bool) {
        self.m.write_u32(GOT, 0xCDCD_CDCD).unwrap();
        let buffer = if null_out { 0 } else { u64::from(BUFFER) };
        let (ok, error) = self.call("DeviceIoControl", &[handle, u64::from(code), 0, 0, buffer, u64::from(size), u64::from(GOT), 0]);
        let got = self.m.read_u32(GOT).unwrap();
        writeln!(out, "{what} code={code:08x} size={size} ok={ok} err={error} got={got:08x}").unwrap();
    }
}

fn round(x64: bool) {
    let drive = crate::win32::crt::TestDir::drive(if x64 { "dioctl1926w" } else { "dioctl1926n" });
    std::fs::create_dir_all(drive.join("dioctl1926")).unwrap();
    std::fs::write(drive.join("dioctl1926/config"), b"").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let mut p = Process { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 };
    let invalid = if x64 { u64::MAX } else { u64::from(u32::MAX) };
    let file = p.open("C:\\dioctl1926\\config");
    let folder = p.open("C:\\dioctl1926");
    let mut out = format!("open file={} folder={}\n", u8::from(file != invalid), u8::from(folder != invalid));
    p.ask(&mut out, "file", file, 0x900A8, 16384, false);
    p.ask(&mut out, "file", file, 0x900A8, 4, false);
    p.ask(&mut out, "file", file, 0x900A8, 0, true);
    p.ask(&mut out, "folder", folder, 0x900A8, 16384, false);
    p.ask(&mut out, "folder", folder, 0x900A8, 0, true);
    p.ask(&mut out, "file-unknown", file, 0x90FFC, 16384, false);
    for handle in [file, folder] {
        p.call("CloseHandle", &[handle]);
    }
    assert_eq!(out, WINDOWS, "x64 {x64}");
}

#[test]
fn device_io_control_of_no_reparse_point_fails_as_on_windows_32() {
    round(false);
}

#[test]
fn device_io_control_of_no_reparse_point_fails_as_on_windows_64() {
    round(true);
}
