//! `ctrl2404.c ntpipe` (#2405) replayed in a 64-bit and a 32-bit process,
//! line for line against what Windows Server 2025 printed
//! (`testdata/ntpipe2405-windows.txt`; Server 2022 and the x86 build the
//! same): NtCreateNamedPipeFile of an instance the pipe has no room for,
//! of one that differs from the pipe's first, and the count of a first
//! instance.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemoryAt;

const WINDOWS: &str = include_str!("../testdata/ntpipe2405-windows.txt");

const OA: u64 = 0x1000;
const NAME: u64 = 0x1100;
const TEXT: u64 = 0x1200;
const IOSB: u64 = 0x1300;
const HANDLE: u64 = 0x1400;
const TIMEOUT: u64 = 0x1500;
const OUTS: u64 = 0x1600;
const WIN32_NAME: u64 = 0x1900;

const RW: u64 = 3;
const INBOUND: u64 = 2;
const OUTBOUND: u64 = 1;
const OPEN: u64 = 1;
const CREATE: u64 = 2;
const OPEN_IF: u64 = 3;
const MINUS_1: u64 = 0xFFFF_FFFF;
const PIPE_ACCESS_DUPLEX: u64 = 3;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    lines: usize,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        m.write_bytes(OA as u32, &[0; 0x30]).unwrap();
        m.write_u32(OA as u32, if x64 { 0x30 } else { 0x18 }).unwrap();
        m.write_u64_at(TIMEOUT, (-500_000i64) as u64).unwrap();
        Self { ctx, m, x64, lines: 0 }
    }

    fn ptr(&self) -> u64 {
        if self.x64 { 8 } else { 4 }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = Args::new(args.to_vec(), self.x64);
        self.ctx.shared.borrow_mut().last_error = 0xDEAD;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// Pipe `number`'s names: OBJECT_ATTRIBUTES' (`\??\pipe\`) and, at
    /// WIN32_NAME, the Win32 one.
    fn pipe(&mut self, number: u32) {
        let tail = format!("otw-ctrl2404-test-{}-{number}", if self.x64 { 64 } else { 32 });
        let native: Vec<u8> = format!("\\??\\pipe\\{tail}").encode_utf16().flat_map(u16::to_le_bytes).collect();
        let win32: Vec<u8> = format!("\\\\.\\pipe\\{tail}\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
        let ptr = self.ptr();
        self.m.write_bytes(TEXT as u32, &native).unwrap();
        self.m.write_bytes(WIN32_NAME as u32, &win32).unwrap();
        // UNICODE_STRING: Length, MaximumLength, Buffer.
        self.m.write_bytes(NAME as u32, &(native.len() as u16).to_le_bytes()).unwrap();
        self.m.write_bytes(NAME as u32 + 2, &(native.len() as u16).to_le_bytes()).unwrap();
        self.m.write_ptr_at(NAME + ptr, TEXT).unwrap();
        // OBJECT_ATTRIBUTES: Length, RootDirectory, ObjectName.
        self.m.write_ptr_at(OA + 2 * ptr, NAME).unwrap();
    }

    /// The line Windows printed for `label`, counted.
    fn windows(&mut self, label: &str) -> &'static str {
        let prefix = format!("ntpipe {label}: ");
        self.lines += 1;
        WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}"))
    }

    /// The probe's `nt`: NtCreateNamedPipeFile of pipe `number`, its line
    /// against Windows'; the handle, if one was made.
    #[allow(clippy::too_many_arguments)]
    fn nt(&mut self, label: &str, number: u32, share: u64, disposition: u64, kind: u64, read_mode: u64, completion: u64, instances: u64) -> Option<u64> {
        self.pipe(number);
        let ptr = self.ptr();
        self.m.write_bytes(IOSB as u32, &[0x5A; 16]).unwrap();
        self.m.write_ptr_at(HANDLE, 0).unwrap();
        let access = 0x10_0000 | if share & INBOUND != 0 { 0x8000_0000 } else { 0 } | if share & OUTBOUND != 0 { 0x4000_0000 } else { 0 };
        let args = [HANDLE, access, OA, IOSB, share, disposition, 0x20, kind, read_mode, completion, instances, 1024, 1024, TIMEOUT];
        let status = self.call("ntdll.dll", "NtCreateNamedPipeFile", &args) as u32;
        let handle = self.m.read_ptr_at(HANDLE).unwrap();
        let information = self.m.read_ptr_at(IOSB + ptr).unwrap();
        let untouched = if self.x64 { 0x5A5A_5A5A_5A5A_5A5A } else { 0x5A5A_5A5A };
        let mut line = format!("status {status:08X} information {}", if information == untouched { "untouched".to_string() } else { information.to_string() });
        let made = (status as i32 >= 0 && handle != 0).then_some(handle);
        if let Some(handle) = made {
            self.m.write_bytes(OUTS as u32, &[0xAA; 12]).unwrap();
            self.call("KERNEL32.dll", "GetNamedPipeInfo", &[handle, OUTS, 0, 0, OUTS + 4]);
            self.call("KERNEL32.dll", "GetNamedPipeHandleStateW", &[handle, 0, OUTS + 8, 0, 0, 0, 0]);
            let u = |m: &mut Sparse, at: u64| m.read_u32_at(at).unwrap();
            line += &format!(" flags {} most {} instances {}", u(&mut self.m, OUTS), u(&mut self.m, OUTS + 4), u(&mut self.m, OUTS + 8));
        }
        assert_eq!(line, self.windows(label), "{label} (x64 {})", self.x64);
        made
    }

    /// The same, closed at once when made.
    #[allow(clippy::too_many_arguments)]
    fn nt_try(&mut self, label: &str, number: u32, share: u64, disposition: u64, kind: u64, read_mode: u64, completion: u64, instances: u64) {
        if let Some(handle) = self.nt(label, number, share, disposition, kind, read_mode, completion, instances) {
            self.close(handle);
        }
    }

    /// CreateNamedPipeW of pipe `number`: the handle (None: refused) and
    /// the last error.
    fn win(&mut self, number: u32, instances: u64) -> (Option<u64>, u32) {
        self.pipe(number);
        let handle = self.call("KERNEL32.dll", "CreateNamedPipeW", &[WIN32_NAME, PIPE_ACCESS_DUPLEX, 0, instances, 1024, 1024, 0, 0]);
        let error = self.ctx.shared.borrow().last_error;
        ((handle as u32 != u32::MAX).then_some(handle), error)
    }

    /// The probe's `win_try`.
    fn win_try(&mut self, label: &str, number: u32, instances: u64) {
        let (handle, error) = self.win(number, instances);
        assert_eq!(format!("{} error {error}", u8::from(handle.is_some())), self.windows(label), "{label}");
        if let Some(handle) = handle {
            self.close(handle);
        }
    }

    fn close(&mut self, handle: u64) {
        assert_eq!(self.call("KERNEL32.dll", "CloseHandle", &[handle]), 1, "CloseHandle {handle:#x}");
    }

    fn close_made(&mut self, handle: Option<u64>) {
        if let Some(handle) = handle {
            self.close(handle);
        }
    }
}

/// The probe's `section_ntpipe`, call for call.
fn replay(x64: bool) {
    let mut p = Probe::new(x64);
    // A pipe of one instance.
    let a = p.nt("one of 1", 1, RW, OPEN_IF, 0, 0, 0, 1);
    p.nt_try("two of 1, open if", 1, RW, OPEN_IF, 0, 0, 0, 1);
    p.nt_try("two of 1, open", 1, RW, OPEN, 0, 0, 0, 1);
    p.nt_try("two of 1, create", 1, RW, CREATE, 0, 0, 0, 1);
    p.nt_try("two of 1 asking for 2", 1, RW, OPEN_IF, 0, 0, 0, 2);
    p.nt_try("two of 1, inbound", 1, INBOUND, OPEN_IF, 0, 0, 0, 1);
    p.nt_try("two of 1, message type", 1, RW, OPEN_IF, 1, 0, 0, 1);
    p.win_try("two of 1, CreateNamedPipeW", 1, 1);
    p.pipe(1);
    let client = p.call("KERNEL32.dll", "CreateFileW", &[WIN32_NAME, 0xC000_0000, 0, 0, 3, 0, 0]);
    assert_eq!(format!("{}", u8::from(client as u32 != u32::MAX)), p.windows("one of 1 client"));
    p.nt_try("two of 1, the first connected", 1, RW, OPEN_IF, 0, 0, 0, 1);
    p.close(client);
    p.close_made(a);
    p.nt_try("one of 1 again", 1, RW, OPEN_IF, 0, 0, 0, 1);

    // A pipe of two.
    let a = p.nt("one of 2", 2, RW, OPEN_IF, 0, 0, 0, 2);
    let b = p.nt("two of 2", 2, RW, OPEN_IF, 0, 0, 0, 2);
    p.nt_try("three of 2, open if", 2, RW, OPEN_IF, 0, 0, 0, 2);
    p.nt_try("three of 2, open", 2, RW, OPEN, 0, 0, 0, 2);
    p.nt_try("three of 2 asking for 3", 2, RW, OPEN_IF, 0, 0, 0, 3);
    p.nt_try("three of 2, inbound", 2, INBOUND, OPEN_IF, 0, 0, 0, 2);
    p.close_made(b);
    let b = p.nt("two of 2 again, one closed", 2, RW, OPEN_IF, 0, 0, 0, 2);
    p.nt_try("three of 2 again", 2, RW, OPEN_IF, 0, 0, 0, 2);
    p.close_made(b);
    p.close_made(a);

    // A second instance that differs from the first.
    let a = p.nt("first, duplex bytes of 4", 3, RW, OPEN_IF, 0, 0, 0, 4);
    p.nt_try("second the same", 3, RW, OPEN_IF, 0, 0, 0, 4);
    p.nt_try("second, open", 3, RW, OPEN, 0, 0, 0, 4);
    p.nt_try("second, create", 3, RW, CREATE, 0, 0, 0, 4);
    p.nt_try("second inbound of duplex", 3, INBOUND, OPEN_IF, 0, 0, 0, 4);
    p.nt_try("second outbound of duplex", 3, OUTBOUND, OPEN_IF, 0, 0, 0, 4);
    p.nt_try("second message type of byte", 3, RW, OPEN_IF, 1, 0, 0, 4);
    p.nt_try("second message type and read mode of byte", 3, RW, OPEN_IF, 1, 1, 0, 4);
    p.nt_try("second no wait", 3, RW, OPEN_IF, 0, 0, 1, 4);
    p.nt_try("second asking for 1", 3, RW, OPEN_IF, 0, 0, 0, 1);
    p.nt_try("second asking for 2", 3, RW, OPEN_IF, 0, 0, 0, 2);
    p.nt_try("second asking for 255", 3, RW, OPEN_IF, 0, 0, 0, 255);
    p.nt_try("second asking for -1", 3, RW, OPEN_IF, 0, 0, 0, MINUS_1);
    p.nt_try("second asking for 0", 3, RW, OPEN_IF, 0, 0, 0, 0);
    p.close_made(a);

    let a = p.nt("first, duplex messages of 4", 4, RW, OPEN_IF, 1, 1, 0, 4);
    p.nt_try("second byte type of message", 4, RW, OPEN_IF, 0, 0, 0, 4);
    p.nt_try("second byte read mode of message", 4, RW, OPEN_IF, 1, 0, 0, 4);
    p.close_made(a);

    let a = p.nt("first, inbound of 4", 5, INBOUND, OPEN_IF, 0, 0, 0, 4);
    p.nt_try("second duplex of inbound", 5, RW, OPEN_IF, 0, 0, 0, 4);
    p.nt_try("second outbound of inbound", 5, OUTBOUND, OPEN_IF, 0, 0, 0, 4);
    p.nt_try("second inbound of inbound", 5, INBOUND, OPEN_IF, 0, 0, 0, 4);
    p.close_made(a);

    // The count of a first instance.
    p.nt_try("first asking for 0", 6, RW, OPEN_IF, 0, 0, 0, 0);
    p.nt_try("first asking for 255", 7, RW, OPEN_IF, 0, 0, 0, 255);
    p.nt_try("first asking for 256", 8, RW, OPEN_IF, 0, 0, 0, 256);
    p.nt_try("first asking for 1000", 9, RW, OPEN_IF, 0, 0, 0, 1000);
    p.nt_try("first asking for -2", 10, RW, OPEN_IF, 0, 0, 0, 0xFFFF_FFFE);
    let a = p.nt("first asking for -1", 11, RW, OPEN_IF, 0, 0, 0, MINUS_1);
    let b = p.nt("second of -1", 11, RW, OPEN_IF, 0, 0, 0, MINUS_1);
    p.nt_try("third of -1 asking for 1", 11, RW, OPEN_IF, 0, 0, 0, 1);
    p.win_try("fourth of -1, CreateNamedPipeW of 1", 11, 1);
    p.close_made(b);
    p.close_made(a);

    // A pipe CreateNamedPipeW made, of one.
    let (a, _) = p.win(12, 1);
    assert_eq!(format!("{}", u8::from(a.is_some())), p.windows("CreateNamedPipeW's one of 1"));
    p.nt_try("two of CreateNamedPipeW's 1", 12, RW, OPEN_IF, 0, 0, 0, 1);
    p.nt_try("two of CreateNamedPipeW's 1, inbound", 12, INBOUND, OPEN_IF, 0, 0, 0, 1);
    p.close_made(a);

    // Every line Windows printed.
    assert_eq!(p.lines, WINDOWS.lines().filter(|line| line.starts_with("ntpipe ")).count());
}

#[test]
fn a_64_bit_programs_instances_past_the_count_and_unlike_the_first_are_answered_as_windows_answers() {
    replay(true);
}

#[test]
fn a_32_bit_programs_instances_past_the_count_and_unlike_the_first_are_answered_as_windows_answers() {
    replay(false);
}

#[test]
fn a_count_over_255_is_unlimited() {
    for instances in [256, 1000, u32::MAX - 1, u32::MAX] {
        assert_eq!(request(3, 3, 0x20, 0, 0, 0, instances, 0, 0, Some(-1)).unwrap().instances, 255);
    }
}
