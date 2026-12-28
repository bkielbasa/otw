//! Handles compared as the probe compared them, against what Windows
//! printed for `kern2260 cmp` (`testdata/kern2260-windows.txt`, #2260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{both, put, Sparse};
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/kern2260-windows.txt");
const NAME: u32 = 0x1_0000;
const OUT: u32 = 0x2000;
/// GetCurrentProcess, GetCurrentThread.
const PROCESS: u32 = u32::MAX;
const THREAD: u32 = u32::MAX - 1;

/// The program's call, by its import's way in.
fn call(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    let args = if m.1 == 8 { Args::new(args.iter().map(|&a| a as i32 as i64 as u64).collect(), true) } else { Args::narrow(args) };
    SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// Both calls of two handles, as the probe prints them.
fn compared(ctx: &ApiContext, m: &mut Sparse, first: u32, second: u32) -> String {
    let wide = m.1 == 8;
    ctx.set_thread_error(m, wide, 0xBEEF);
    let same = call(ctx, m, "KERNELBASE.dll", "CompareObjectHandles", &[first, second]);
    let error = ctx.shared.borrow().last_error;
    let status = call(ctx, m, "ntdll.dll", "NtCompareObjects", &[first, second]);
    format!("{same} error {error} status {status:08X}")
}

fn windows(case: &str) -> &'static str {
    let start = format!("cmp {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(start.as_str())).unwrap_or_else(|| panic!("{case}"))
}

#[test]
fn handles_are_of_one_object_or_of_two_as_on_windows() {
    for (ctx, mut m) in both() {
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        let drive = crate::win32::crt::TestDir::drive("compare2260");
        std::fs::write(drive.join("k.bin"), b"k").unwrap();
        let k32 = |m: &mut Sparse, name: &str, args: &[u32]| call(&ctx, m, "KERNEL32.dll", name, args);
        let duplicate = |m: &mut Sparse, handle: u32| {
            assert_eq!(call(&ctx, m, "KERNEL32.dll", "DuplicateHandle", &[PROCESS, handle, PROCESS, OUT, 0, 0, 2]), 1);
            m.read_u32(OUT).unwrap()
        };
        let event = k32(&mut m, "CreateEventW", &[0, 1, 0, 0]);
        let other = k32(&mut m, "CreateEventW", &[0, 1, 0, 0]);
        let mutex = k32(&mut m, "CreateMutexW", &[0, 0, 0]);
        put(&mut m, NAME, "C:\\k.bin", true);
        let open = |m: &mut Sparse| k32(m, "CreateFileW", &[NAME, 0x8000_0000, 7, 0, 3, 0, 0]);
        let (file, again) = (open(&mut m), open(&mut m));
        assert_ne!(file, u32::MAX, "error {}", ctx.shared.borrow().last_error);
        let file_copy = duplicate(&mut m, file);
        let (process, thread) = (duplicate(&mut m, PROCESS), duplicate(&mut m, THREAD));
        let copy = duplicate(&mut m, event);
        put(&mut m, NAME, "kern2260-compared", true);
        let named = k32(&mut m, "CreateEventW", &[0, 1, 0, NAME]);
        let reopened = k32(&mut m, "OpenEventW", &[0x10_0000, 0, NAME]);
        for (case, first, second) in [
            ("same", event, event),
            ("duplicate", event, copy),
            ("two events", event, other),
            ("event and mutex", event, mutex),
            ("two opens of a file", file, again),
            ("a file's duplicate", file, file_copy),
            ("process", PROCESS, process),
            ("thread", THREAD, thread),
            ("process and thread", PROCESS, THREAD),
            ("null", 0, 0),
            ("event and null", event, 0),
            ("null and event", 0, event),
            ("bad", event, 0x1234),
            ("bad twice", 0x1234, 0x1234),
            ("named event", named, reopened),
        ] {
            assert_eq!(compared(&ctx, &mut m, first, second), windows(case), "{case}, {} bytes", m.1);
        }
        assert_eq!(k32(&mut m, "CloseHandle", &[event]), 1);
        assert_eq!(compared(&ctx, &mut m, event, copy), windows("bad"), "one closed");
    }
}

#[test]
fn a_mappings_duplicate_is_the_mapping() {
    for (ctx, mut m) in both() {
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        let section = call(&ctx, &mut m, "KERNEL32.dll", "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 0x1000, 0]);
        let other = call(&ctx, &mut m, "KERNEL32.dll", "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 0x1000, 0]);
        assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "DuplicateHandle", &[PROCESS, section, PROCESS, OUT, 0, 0, 2]), 1);
        let copy = m.read_u32(OUT).unwrap();
        assert_eq!(compared(&ctx, &mut m, section, copy), windows("duplicate"));
        assert_eq!(compared(&ctx, &mut m, section, other), windows("two events"));
    }
}

#[test]
fn only_kernelbase_has_it() {
    assert!(crate::win32::kernel32::exports("KERNELBASE.dll", "CompareObjectHandles"));
    assert!(!crate::win32::kernel32::exports("KERNEL32.dll", "CompareObjectHandles"));
}
