//! A file handle keeps the access it was granted (#1400), replayed against
//! what Windows printed for `faccess1400.c` (`testdata/faccess1400-windows.txt`,
//! the same on Server 2025 and 2022, 64-bit and 32-bit): CreateFile grants
//! the rights asked for, generic ones mapped, with SYNCHRONIZE and
//! FILE_READ_ATTRIBUTES (MAXIMUM_ALLOWED: every right), FILE_FLAG_OVERLAPPED
//! or not; ReadFile needs FILE_READ_DATA and WriteFile FILE_WRITE_DATA or
//! FILE_APPEND_DATA (else ERROR_ACCESS_DENIED); a DuplicateHandle copy
//! gets what was asked (nothing for 0 and MAXIMUM_ALLOWED) and fails with
//! ERROR_ACCESS_DENIED for any right its source has not, even one the file
//! was opened with.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::{kobj, ApiContext, LaunchOptions};

const WINDOWS: &str = include_str!("../testdata/faccess1400-windows.txt");
const OUT: u32 = 0x2000;
const INFO: u32 = 0x2400;
const SCRATCH: u32 = 0x2600;
const NAME: u32 = 0x2800;

/// Lines OTW answers otherwise, and why: (the line's start, Windows' part,
/// OTW's). A MAXIMUM_ALLOWED open is granted every right, but OTW opens
/// the host's file only to read for it (`kernel32::file_access`), so its
/// write fails there.
const DIFFERENCES: &[(&str, &str, &str)] = &[("open 0x02000000: ", "write ok", "write err 6")];

struct Proc {
    ctx: ApiContext,
    m: Views,
    wide: bool,
}

impl Proc {
    fn new(wide: bool) -> Proc {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.pid = pid;
        }
        Proc { ctx, m: Views::new(if wide { 8 } else { 4 }), wide }
    }

    fn child(&self) -> Proc {
        let mut started = crate::win32::spawn::prepare(&self.ctx, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", LaunchOptions::default(), true);
        let ctx = ApiContext { shared: started.state(), ..Default::default() };
        ctx.shared.borrow_mut().x64 = self.wide;
        Proc { ctx, m: Views::new(if self.wide { 8 } else { 4 }), wide: self.wide }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn k(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("kernel32.dll", name, args)
    }

    fn me(&self) -> u64 {
        if self.wide { u64::MAX } else { u64::from(u32::MAX) }
    }

    /// CreateFileA of the probe's file: the handle, or the error.
    fn open(&mut self, access: u32, flags: u32) -> Result<u64, u32> {
        self.m.write_bytes(NAME, b"C:\\faccess1400.bin\0").unwrap();
        let (file, error) = self.k("CreateFileA", &[u64::from(NAME), u64::from(access), 7, 0, 3, u64::from(0x80 | flags), 0]);
        if file as u32 == u32::MAX { Err(error) } else { Ok(file) }
    }

    /// DuplicateHandle within this process with `access` (no options).
    fn dup(&mut self, handle: u64, access: u32) -> Result<u64, u32> {
        let me = self.me();
        self.dup_into(handle, me, access, 0)
    }

    fn dup_into(&mut self, handle: u64, process: u64, access: u32, options: u32) -> Result<u64, u32> {
        let me = self.me();
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let (done, error) = self.k("DuplicateHandle", &[me, handle, process, u64::from(OUT), u64::from(access), 0, u64::from(options)]);
        if done == 0 {
            return Err(error);
        }
        Ok(if self.wide { self.m.read_u64(OUT).unwrap() } else { u64::from(self.m.read_u32(OUT).unwrap()) })
    }

    /// The probe's `granted`: NtQueryObject's GrantedAccess.
    fn granted(&mut self, handle: u64) -> String {
        self.m.write_bytes(INFO, &[0; 56]).unwrap();
        let (status, _) = self.call("ntdll.dll", "NtQueryObject", &[handle, 0, u64::from(INFO), 56, u64::from(SCRATCH + 0x40)]);
        let granted = self.m.read_u32(INFO + 4).unwrap();
        if status as u32 == 0 { format!("granted 0x{granted:08X}") } else { format!("granted ? 0x{:08X}", status as u32) }
    }

    /// The probe's `actions`: ReadFile and WriteFile of a byte at the start.
    fn actions(&mut self, handle: u64) -> String {
        let mut out = String::new();
        for (name, call) in [("read", "ReadFile"), ("write", "WriteFile")] {
            self.k("SetFilePointer", &[handle, 0, 0, 0]);
            out += &match self.k(call, &[handle, u64::from(SCRATCH), 1, u64::from(SCRATCH + 8), 0]) {
                (0, error) => format!("; {name} err {error}"),
                _ => format!("; {name} ok"),
            };
        }
        out
    }

    fn close(&mut self, handle: u64) {
        self.k("CloseHandle", &[handle]);
    }
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

/// OTW's line for the case Windows' `line` is of.
fn ours(p: &mut Proc, line: &str) -> String {
    let (head, _) = line.split_once(": ").unwrap();
    let words: Vec<&str> = head.split(' ').collect();
    let mut out = format!("{head}: ");
    if words[0] == "open" {
        let overlapped = words.len() > 2;
        match p.open(hex(words[1]), if overlapped { 0x4000_0000 } else { 0 }) {
            Err(error) => out += &format!("err {error}"),
            Ok(h) => {
                out += &p.granted(h);
                if !overlapped {
                    out += &p.actions(h);
                }
                p.close(h);
            }
        }
        return out;
    }
    // dup A [as B] ask C
    let opened = p.open(hex(words[1]), 0).unwrap();
    let source = if words[2] == "as" {
        let source = p.dup(opened, hex(words[3])).unwrap();
        p.close(opened);
        source
    } else {
        opened
    };
    match p.dup(source, hex(words[words.len() - 1])) {
        Err(error) => out += &format!("err {error}"),
        Ok(copy) => {
            out += &p.granted(copy);
            out += &p.actions(copy);
            p.close(copy);
        }
    }
    p.close(source);
    out
}

fn replay(wide: bool) {
    let drive = crate::win32::crt::TestDir::drive(&format!("faccess1400-{wide}"));
    ::std::fs::write(drive.join("faccess1400.bin"), [0u8; 16]).unwrap();
    let mut p = Proc::new(wide);
    let mut differ = Vec::new();
    for line in WINDOWS.lines() {
        let expected = DIFFERENCES.iter().find(|(start, _, _)| line.starts_with(start)).map_or_else(|| line.to_string(), |(_, windows, otw)| line.replace(windows, otw));
        let got = ours(&mut p, line);
        if got != expected {
            differ.push(format!("\n ours: {got}\n Windows: {line}"));
        }
    }
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
}

#[test]
fn a_64_bit_programs_file_handles_keep_their_access_as_on_windows() {
    replay(true);
}

#[test]
fn a_32_bit_programs_file_handles_keep_their_access_as_on_windows() {
    replay(false);
}

#[test]
fn create_file_and_duplicate_handle_grant_what_windows_grants() {
    use super::access::{on_duplicate_file, on_open_file};
    assert_eq!(on_open_file(0), 0x0010_0080, "nothing asked: SYNCHRONIZE and FILE_READ_ATTRIBUTES");
    assert_eq!(on_open_file(0xC000_0000), 0x0012_019F);
    assert_eq!(on_open_file(0x4000_0000), 0x0012_0196, "GENERIC_WRITE with FILE_READ_ATTRIBUTES");
    assert_eq!(on_open_file(0x0200_0000), 0x001F_01FF, "MAXIMUM_ALLOWED");
    assert_eq!(on_duplicate_file(0x0012_019F, 0x001F_01FF, 0), Err(5), "more than the source");
    assert_eq!(on_duplicate_file(0x0012_0089, 2, 0), Err(5), "FILE_WRITE_DATA of a read copy of a read/write open");
    assert_eq!(on_duplicate_file(0x0012_019F, 0x8000_0000, 0), Ok(0x0012_0089));
    assert_eq!(on_duplicate_file(0x0012_019F, 0x0200_0000, 0), Ok(0), "MAXIMUM_ALLOWED: nothing");
    assert_eq!(on_duplicate_file(0x0012_0089, 0x001F_01FF, 2), Ok(0x0012_0089), "DUPLICATE_SAME_ACCESS");
}

/// The bug of #1400: a file a parent opened to read and write, put into a
/// child read-only, wrote there.
#[test]
fn a_file_put_read_only_into_a_child_does_not_write_there() {
    let drive = crate::win32::crt::TestDir::drive("faccess1400-child");
    ::std::fs::write(drive.join("faccess1400.bin"), b"0123").unwrap();
    let mut parent = Proc::new(true);
    let mut child = parent.child();
    let full = parent.open(0xC000_0000, 0).unwrap();
    let process = parent.k("OpenProcess", &[0x001F_FFFF, 0, u64::from(child.pid())]).0;
    let theirs = parent.dup_into(full, process, 0x8000_0000, 0).unwrap();
    assert_eq!(child.granted(theirs), "granted 0x00120089");
    assert_eq!(child.actions(theirs), "; read ok; write err 5");
    assert_eq!(::std::fs::read(drive.join("faccess1400.bin")).unwrap(), b"0123", "untouched");
    // Nor can the child give itself the right.
    assert_eq!(child.dup(theirs, 0x4000_0000), Err(5));
    // A copy asking for more than the parent's handle has fails there too.
    let reduced = parent.dup(full, 0x0012_0089).unwrap();
    assert_eq!(parent.dup_into(reduced, process, 0x001F_01FF, 0), Err(5));
    kobj::with(|k| k.close_all(child.pid()));
}

/// A file OTW opened for itself, with no access noted (the C runtime's
/// `_open`, the standard handles): every right, as before #1400.
#[test]
fn a_file_handle_with_no_access_noted_reads_and_writes() {
    let drive = crate::win32::crt::TestDir::drive("faccess1400-none");
    ::std::fs::write(drive.join("faccess1400.bin"), b"0123").unwrap();
    let mut p = Proc::new(true);
    let h = p.open(0xC000_0000, 0).unwrap();
    super::access::set_file(&p.ctx, h as u32, None);
    assert_eq!(p.actions(h), "; read ok; write ok");
    assert_eq!(p.dup(h, 0x001F_01FF).map(|_| ()), Ok(()), "no mask: no refusal");
}
