//! `kernelbase` against what Windows answered `fib2152.c`
//! (`testdata/fib2152-windows.txt`, Server 2025; Server 2022 the same).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{self, Calls, Sparse};

const WINDOWS: &str = include_str!("testdata/fib2152-windows.txt");

/// Windows' line `bits section case: ...`, after the colon.
fn windows(bits: &str, section: &str, case: &str) -> String {
    let prefix = format!("{bits} {section} {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let at = line.find(&format!("{name} ")).unwrap_or_else(|| panic!("no {name} in {line}")) + name.len() + 1;
    line[at..].split(' ').next().unwrap()
}

fn call(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt6::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

/// A PE image's first bytes: `machine`, a program or a DLL.
fn pe(machine: u16, dll: bool) -> Vec<u8> {
    let mut head = vec![0u8; 0x200];
    head[..2].copy_from_slice(b"MZ");
    head[0x3C] = 0x80;
    head[0x80..0x84].copy_from_slice(b"PE\0\0");
    head[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    let characteristics: u16 = 0x0102 | if dll { 0x2000 } else { 0 };
    head[0x96..0x98].copy_from_slice(&characteristics.to_le_bytes());
    let magic: u16 = if machine == 0x14C { 0x10B } else { 0x20B };
    head[0x98..0x9A].copy_from_slice(&magic.to_le_bytes());
    head
}

/// The probe's MZ header alone, then with `signature` at 0x80.
fn mz(signature: &[u8]) -> Vec<u8> {
    let mut head = vec![0u8; if signature.is_empty() { 128 } else { 256 }];
    head[..2].copy_from_slice(b"MZ");
    head[0x18] = 0x40;
    if !signature.is_empty() {
        head[0x3C] = 0x80;
        head[0x80..0x80 + signature.len()].copy_from_slice(signature);
    }
    head
}

/// GetBinaryType's answer as the probe prints it: "ret 1 type 0x6" or
/// "ret 0 ... err 193".
fn printed(answer: Result<u32, u32>) -> (String, String) {
    match answer {
        Ok(kind) => ("1".into(), format!("{kind:#x}")),
        Err(error) => ("0".into(), error.to_string()),
    }
}

#[test]
fn get_binary_type_reads_the_file_as_windows_does() {
    let text = b"hello there\r\n".to_vec();
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("self", pe(0x8664, false), "exe"),
        ("system-kernel32-dll", pe(0x8664, true), "dll"),
        ("syswow64-cmd", pe(0x14C, false), "exe"),
        ("text-txt", text.clone(), "txt"),
        ("text-exe", text.clone(), "exe"),
        ("text-com", text.clone(), "com"),
        ("text-bat", b"@echo hi\r\n".to_vec(), "bat"),
        ("text-cmd", b"@echo hi\r\n".to_vec(), "cmd"),
        ("text-pif", text, "pif"),
        ("empty-exe", Vec::new(), "exe"),
        ("mz-only", mz(b""), "exe"),
        ("mz-ne", mz(b"NE"), "exe"),
        ("mz-le", mz(b"LE"), "exe"),
        ("mz-lx", mz(b"LX"), "exe"),
        ("mz-pe-broken", mz(b"PE"), "exe"),
        ("mz-com", mz(b""), "com"),
        ("self-as-dat", pe(0x8664, false), "dat"),
        ("self-as-com", pe(0x8664, false), "com"),
    ];
    for (case, head, extension) in cases {
        let line = windows("x64", "bintype", case);
        let (ret, value) = printed(binary_type_of(&head, extension));
        assert_eq!(ret, field(&line, "ret"), "{case}");
        let key = if ret == "1" { "type" } else { "err" };
        assert_eq!(value, field(&line, key), "{case}");
    }
    // A 32-bit process is told the same of the files themselves (its
    // own program is a 32-bit one): "self: ret 1 type 0x0".
    assert_eq!(field(&windows("x86", "bintype", "self"), "type"), "0x0");
    assert_eq!(binary_type_of(&pe(0x14C, false), "exe"), Ok(SCS_32BIT_BINARY));
}

#[test]
fn set_security_descriptor_control_sets_only_the_bits_windows_lets_it() {
    let (ctx, mut m) = testing::x64();
    const SD: u64 = 0x1000;
    let control = |m: &mut Sparse| m.read_u16_at(SD + 2).unwrap();
    for bit in 0..16u64 {
        for (case, bits) in [("set", 1u64 << bit), ("clear", 0)] {
            // An absolute descriptor of revision 1, no bits.
            m.write_bytes(SD as u32, &[1, 0, 0, 0]).unwrap();
            if case == "clear" {
                let _ = call(&ctx, &mut m, "SetSecurityDescriptorControl", &[SD, 1 << bit, 1 << bit]);
            }
            ctx.shared.borrow_mut().last_error = 0;
            let ret = call(&ctx, &mut m, "SetSecurityDescriptorControl", &[SD, 1 << bit, bits]);
            let line = windows("x64", "sdcontrol", &format!("{case}-bit-{bit}"));
            assert_eq!(ret.to_string(), field(&line, "ret"), "{case} {bit}");
            assert_eq!(ctx.shared.borrow().last_error.to_string(), field(&line, "err"), "{case} {bit}");
            assert_eq!(format!("{:#x}", control(&mut m)), field(&line, "control"), "{case} {bit}");
        }
    }
    // Bits outside the mask, or a mask with a bit no program sets.
    m.write_bytes(SD as u32, &[1, 0, 0, 0x10]).unwrap();
    for (case, mask, bits) in [("mask-zero-bits-set", 0, 0x2000), ("mask-with-present", 0x1004, 0x1000), ("all-settable", 0x7F00, 0x7F00)] {
        let ret = call(&ctx, &mut m, "SetSecurityDescriptorControl", &[SD, mask, bits]);
        let line = windows("x64", "sdcontrol", case);
        assert_eq!(ret.to_string(), field(&line, "ret"), "{case}");
        assert_eq!(ctx.shared.borrow().last_error.to_string(), field(&line, "err"), "{case}");
    }
    // The revision is not looked at ("revision-0: ret 1").
    m.write_bytes(SD as u32, &[0, 0, 0, 0]).unwrap();
    assert_eq!(call(&ctx, &mut m, "SetSecurityDescriptorControl", &[SD, 0x1000, 0x1000]).to_string(), field(&windows("x64", "sdcontrol", "revision-0"), "ret"));
    assert_eq!(control(&mut m), 0x1000);
}

#[test]
fn heap_validate_and_compact_answer_for_the_heap_and_its_blocks() {
    let (ctx, mut m) = testing::x64();
    let heap = 0x0080_0000;
    let block = u64::from(ctx.shared.borrow_mut().heap.alloc(64).unwrap());
    let validate = |m: &mut Sparse, at: u64| call(&ctx, m, "HeapValidate", &[heap, 0, at]).to_string();
    ctx.shared.borrow_mut().last_error = 0;
    assert_eq!(validate(&mut m, 0), field(&windows("x64", "heap", "validate-private-whole"), "ret"));
    assert_eq!(validate(&mut m, block), field(&windows("x64", "heap", "validate-block"), "ret"));
    assert_eq!(validate(&mut m, block + 8), field(&windows("x64", "heap", "validate-inside-block"), "ret"));
    ctx.shared.borrow_mut().heap.free(block as u32);
    assert_eq!(validate(&mut m, block), field(&windows("x64", "heap", "validate-freed-block"), "ret"));
    assert_eq!(ctx.shared.borrow().last_error.to_string(), field(&windows("x64", "heap", "validate-freed-block"), "err"));
    // HeapCompact: the largest free block, the last error left alone
    // ("compact-private: zero 0 ... err 48879").
    ctx.shared.borrow_mut().last_error = 0xBEEF;
    let largest = call(&ctx, &mut m, "HeapCompact", &[heap, 0]);
    assert_eq!(field(&windows("x64", "heap", "compact-private"), "zero"), "0");
    assert!(largest > 0);
    assert_eq!(ctx.shared.borrow().last_error.to_string(), field(&windows("x64", "heap", "compact-private"), "err"));
}

#[test]
fn reopen_file_refuses_what_windows_refuses() {
    let (ctx, mut m) = testing::x64();
    for (case, handle, flags) in [("attribute-normal", 0x1230, 0x80), ("security-flags", 0x1230, 0x0011_0000), ("null-handle", 0, 0), ("bogus-handle", 0x1230, 0)] {
        let line = windows("x64", "reopen", case);
        let handle = call(&ctx, &mut m, "ReOpenFile", &[handle, 0x8000_0000, 3, flags]);
        assert_eq!(handle, u64::from(u32::MAX), "{case}: INVALID_HANDLE_VALUE");
        assert_eq!(ctx.shared.borrow().last_error.to_string(), field(&line, "err"), "{case}");
    }
}

#[test]
fn nt_terminate_process_tells_its_handles_apart_as_windows_does() {
    let (ctx, mut m) = testing::x64();
    let status = |line: &str| field(line, "status").to_string();
    let term = |m: &mut Sparse, handle: u64, code: u64| format!("0x{:08x}", call(&ctx, m, "NtTerminateProcess", &[handle, code]));
    assert_eq!(term(&mut m, 0x1230, 3), status(&windows("x64", "ntterm", "bogus-handle")));
    let import = crate::win32::ImportName::ByName("CreateEventW".into());
    let event = crate::win32::dispatch_with_memory(&ctx, &mut m, "KERNEL32.dll", &import, &[0, 1, 0, 0], 0).unwrap().value;
    assert_ne!(event, 0);
    assert_eq!(term(&mut m, u64::from(event), 3), status(&windows("x64", "ntterm", "event-handle")));
    // NULL: the process's other threads end (here none), the caller goes
    // on ("in-child-null: status 0x00000000 other-thread-exit 0x9").
    assert_eq!(term(&mut m, 0, 9), status(&windows("x64", "ntterm", "in-child-null")));
    // The process itself ends with the code ("child-self: exit 0x5").
    let outcome = crate::win32::nt6::call(&ctx, &mut m, "NtTerminateProcess", &[u64::MAX, 5]).unwrap();
    assert_eq!(format!("exit {:#x}", outcome.exit_code.unwrap()), windows("x64", "ntterm", "child-self"));
}

#[test]
fn virtual_alloc2_from_app_gives_no_executable_pages() {
    // KERNELBASE's alone ("exports: fromapp 1 kernel32-fromapp 0").
    assert_eq!(windows("x64", "va2", "exports"), "fromapp 1 kernel32-fromapp 0 ntex 1");
    assert!(crate::win32::kernel32::exports("KERNELBASE.dll", "VirtualAlloc2FromApp"));
    assert!(!crate::win32::kernel32::exports("KERNEL32.dll", "VirtualAlloc2FromApp"));
    let (ctx, mut m) = testing::x64();
    for (case, protect) in [("fromapp-rwx", 0x40), ("fromapp-rx", 0x20), ("fromapp-x", 0x10)] {
        let line = windows("x64", "va2", case);
        assert_eq!(call(&ctx, &mut m, "VirtualAlloc2FromApp", &[0, 0, 0x10000, 0x3000, protect, 0, 0]), 0, "{case}");
        assert_eq!(ctx.shared.borrow().last_error.to_string(), field(&line, "err"), "{case}");
    }
}

#[test]
fn nt_allocate_virtual_memory_ex_answers_with_windows_statuses() {
    let ctx = crate::win32::ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = Calls::new(Sparse::new(8));
    const BASE: u64 = 0x2000;
    const SIZE: u64 = 0x2008;
    let alloc = |m: &mut Calls, process: u64, size: u64, kind: u64, protect: u64, params: u64, count: u64| {
        m.write_u64_at(BASE, 0).unwrap();
        m.write_u64_at(SIZE, size).unwrap();
        format!("0x{:08x}", call(&ctx, m, "NtAllocateVirtualMemoryEx", &[process, BASE, SIZE, kind, protect, params, count]))
    };
    let status = |case: &str| field(&windows("x64", "va2", case), "status").to_string();
    assert_eq!(alloc(&mut m, u64::MAX, 0, 0x3000, 4, 0, 0), status("ntex-size-0"));
    assert_eq!(alloc(&mut m, u64::MAX, 0x10000, 0x3000, 0, 0, 0), status("ntex-protect-0"));
    assert_eq!(alloc(&mut m, u64::MAX, 0x10000, 0x3000, 4, 0x3000, 0), status("ntex-params-count-0"));
    assert_eq!(alloc(&mut m, u64::MAX, 0x10000, 0x3000, 4, 0, 1), status("ntex-null-params-count-1"));
    assert_eq!(alloc(&mut m, u64::MAX, 0x10000, 0x8000_2000, 4, 0, 0), status("ntex-bad-type"));
    assert_eq!(alloc(&mut m, 0x1230, 0x10000, 0x3000, 4, 0, 0), status("ntex-bogus-process"));
    // A region: its base and its size in whole pages ("ntex-rw: status
    // 0x00000000 size 0x2000" for 0x1234 asked).
    assert_eq!(alloc(&mut m, u64::MAX, 0x1234, 0x3000, 4, 0, 0), status("ntex-rw"));
    assert_ne!(m.read_u64_at(BASE), Some(0));
    assert_eq!(format!("{:#x}", m.read_u64_at(SIZE).unwrap()), field(&windows("x64", "va2", "ntex-rw"), "size"));
}

#[test]
fn rtl_dll_shutdown_is_not_in_progress_and_the_peb_lock_is_made_once() {
    let (ctx, mut m) = testing::x64();
    assert_eq!(call(&ctx, &mut m, "RtlDllShutdownInProgress", &[]).to_string(), windows("x64", "rtl", "shutdown"));
    // The thread's TEB, whose PEB is at 0x5000.
    let teb = u64::from(m.current_tib());
    m.write_u64_at(teb + 0x60, 0x5000).unwrap();
    let lock = peb_lock(&ctx, &mut m).expect("the lock");
    assert_eq!(m.read_u64_at(0x5000 + 0x38), Some(u64::from(lock)));
    // Unowned, as Windows' is before it is taken ("before: lockcount -1
    // recursion 0 ... owner-null 1").
    assert_eq!(m.read_u32(lock + 8), Some(u32::MAX));
    assert_eq!(peb_lock(&ctx, &mut m), Some(lock), "the one lock");
}
