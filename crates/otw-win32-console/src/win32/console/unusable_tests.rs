//! Reads of the console's input into memory that is not there, and the
//! size of a console handle, against what Windows answered
//! scripts/windows-oracle/hang2300.c (testdata/hang2300-windows.txt,
//! `con` and `conread`, #2300). A read of 0xFFFFFF80 bytes waited for
//! input nobody typed, where Windows refuses it at once.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use otw_win32_core::kernel::pe::ImportName;
use otw_win32_core::kernel::syscall::{Args, SystemCalls};
use crate::win32::console::{with, STD_HANDLES};
use otw_win32_core::win32::nt6::testing::{x64, x86, Sparse};
use otw_win32_core::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/hang2300-windows.txt");
const HUGE: u64 = 0xFFFF_FF80;

/// What Windows answered for a case (the whole line).
fn windows(case: &str) -> String {
    let start = format!("{case}: ");
    let line = WINDOWS.lines().find(|line| line.starts_with(start.as_str())).unwrap_or_else(|| panic!("no line for {case}"));
    line.to_string()
}

/// A process attached to a new console of its own: a page for its
/// buffer, and slots after it.
struct Process {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
    console: u32,
    buffer: u64,
    count: u64,
}

impl Process {
    fn new(wide: bool) -> Self {
        let (ctx, m) = if wide { x64() } else { x86() };
        let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        let console = with(|s| {
            let id = s.create("unusable");
            s.attach(pid, id);
            id
        });
        Process { ctx, m, wide, console, buffer: 0x2_0000, count: 0x2_0800 }
    }

    fn sys(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.wide), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        let value = outcome.wide.unwrap_or(u64::from(outcome.value));
        if self.wide { value } else { value & 0xFFFF_FFFF }
    }

    /// `name`: its value and the last error (57005 when it set none), the
    /// count's slot 0xAAAA before it.
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u64) {
        self.m.write_u32_at(self.count, 0xAAAA).unwrap();
        self.sys("SetLastError", &[0xDEAD]);
        let value = self.sys(name, args);
        (value, self.sys("GetLastError", &[]))
    }

    fn count(&mut self) -> u32 {
        self.m.read_u32_at(self.count).unwrap()
    }

    fn input(&self) -> u64 {
        u64::from(STD_HANDLES[0])
    }

    fn output(&self) -> u64 {
        u64::from(STD_HANDLES[1])
    }
}

fn reads(wide: bool) {
    let mut p = Process::new(wide);
    let (input, buffer, count) = (p.input(), p.buffer, p.count);
    // More bytes than the buffer's memory has: refused, nothing waited for.
    let (ok, error) = p.call("ReadFile", &[input, buffer, HUGE, count, 0]);
    assert_eq!(format!("conread ReadFile huge: {ok} error {error} count {:X}", p.count()), windows("conread ReadFile huge"));
    let (ok, error) = p.call("ReadConsoleA", &[input, buffer, HUGE, count, 0]);
    assert_eq!(format!("conread ReadConsoleA huge: {ok} error {error} count {:X}", p.count()), windows("conread ReadConsoleA huge"));
    let (ok, error) = p.call("ReadFile", &[input, 0, 16, count, 0]);
    assert_eq!(format!("conread ReadFile no buffer: {ok} error {error} count {:X}", p.count()), windows("conread ReadFile no buffer"));
    let (ok, error) = p.call("ReadFile", &[input, buffer, 0, count, 0]);
    assert_eq!(format!("conread ReadFile no bytes: {ok} error {error} count {:X}", p.count()), windows("conread ReadFile no bytes"));
    // The other way round: no handle for it, the count 0.
    let output = p.output();
    let (ok, error) = p.call("ReadFile", &[output, buffer, 16, count, 0]);
    assert_eq!(format!("conread ReadFile from output: {ok} error {error} count {:X}", p.count()), windows("conread ReadFile from output"));
    let (ok, error) = p.call("WriteFile", &[input, buffer, 3, count, 0]);
    assert_eq!(format!("conread WriteFile to input: {ok} error {error} count {:X}", p.count()), windows("conread WriteFile to input"));
}

/// #2350: what a file has and the console does not.
#[test]
fn a_console_handle_has_no_end_no_locks_and_no_information() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for (which, handle) in [("in", p.input()), ("out", p.output())] {
            for name in ["SetEndOfFile", "GetFileInformationByHandle", "LockFile"] {
                let args: &[u64] = match name {
                    "SetEndOfFile" => &[handle],
                    "LockFile" => &[handle, 0, 0, 16, 0],
                    _ => &[handle, p.buffer],
                };
                let (ok, error) = p.call(name, args);
                assert_eq!(format!("con {name} {which}: {ok} error {error}"), windows(&format!("con {name} {which}")));
            }
        }
    }
}

#[test]
fn a_64_bit_read_of_the_console_into_memory_that_is_not_there_is_refused_at_once() {
    reads(true);
}

#[test]
fn a_32_bit_read_of_the_console_into_memory_that_is_not_there_is_refused_at_once() {
    reads(false);
}

#[test]
fn a_line_typed_is_still_read() {
    let mut p = Process::new(true);
    let (input, buffer, count, console) = (p.input(), p.buffer, p.count, p.console);
    let units: Vec<u16> = "dir\r".encode_utf16().collect();
    with(|s| s.consoles.get_mut(&console).unwrap().type_text(&units));
    assert_eq!(p.call("ReadFile", &[input, buffer, 16, count, 0]), (1, 0xDEAD));
    assert_eq!(p.count(), 5);
    assert_eq!(p.m.read_bytes_at(buffer, 5).unwrap(), b"dir\r\n");
    // (A megabyte or more of committed memory is read into as well:
    // `nt::own_memory`'s tests of `committed`.)
}

#[test]
fn the_size_of_a_console_handle_is_no_function_of_it() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        let (buffer, high) = (p.buffer, p.buffer + 0x100);
        for (which, handle) in [("in", p.input()), ("out", p.output())] {
            let (low, error) = p.call("GetFileSize", &[handle, 0]);
            assert_eq!(format!("con GetFileSize {which}: {:X} error {error}", low as u32), windows(&format!("con GetFileSize {which}")));
            p.m.write_u32_at(high, 0xAAAA).unwrap();
            let (low, error) = p.call("GetFileSize", &[handle, high]);
            let kept = p.m.read_u32_at(high).unwrap();
            assert_eq!(format!("con GetFileSize high {which}: {:X} high {kept:X} error {error}", low as u32), windows(&format!("con GetFileSize high {which}")));
            p.m.write_bytes_at(buffer, &0x5555u64.to_le_bytes()).unwrap();
            let (ok, error) = p.call("GetFileSizeEx", &[handle, buffer]);
            let size = u64::from_le_bytes(p.m.read_bytes_at(buffer, 8).unwrap().try_into().unwrap());
            assert_eq!(format!("con GetFileSizeEx {which}: {ok} size {size:X} error {error}"), windows(&format!("con GetFileSizeEx {which}")));
        }
    }
}
