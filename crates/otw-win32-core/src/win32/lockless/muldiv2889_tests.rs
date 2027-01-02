//! `MulDiv` across every measured edge of `muldiv2889.c` (#2889):
//! overflow past `[-0x7FFFFFFF, +0x7FFFFFFF]` (including `-0x80000000`,
//! `+0x80000000`, `+0x7FFFFFFF.5` and `-0x7FFFFFFF.5`), `INT_MIN` as
//! each argument on x64 and x86, divisor `0`, all sign combinations,
//! `KERNELBASE.dll` and API-set forwarding, and `GetLastError` left
//! untouched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::lockless::{Answer, Memory as KernelMemory};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{widen, Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86};
use crate::win32::{lockless, GuestMemory};

const TABLE: &str = include_str!("../testdata/muldiv2889-windows.txt");

struct NoKernelMemory;

impl KernelMemory for NoKernelMemory {
    fn read(&mut self, _va: u64, _len: usize) -> Option<Vec<u8>> {
        None
    }

    fn write(&mut self, _va: u64, _bytes: &[u8]) -> Option<()> {
        None
    }
}

struct NoStackMemory;

impl lockless::Memory for NoStackMemory {
    fn read(&mut self, _va: u64, _len: usize) -> Option<Vec<u8>> {
        None
    }

    fn write(&mut self, _va: u64, _bytes: &[u8]) -> Option<()> {
        None
    }
}

/// Each `(a, b, c, want64, want32)` line of `muldiv2889-windows.txt`.
fn measured() -> Vec<(i32, i32, i32, i32, i32)> {
    let mut rows = Vec::new();
    for line in TABLE.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (lhs, rhs) = line.split_once(" -> ").unwrap_or_else(|| panic!("bad line: {line}"));
        let mut args = lhs.split_whitespace().map(|s| s.parse::<i32>().unwrap());
        let (a, b, c) = (args.next().unwrap(), args.next().unwrap(), args.next().unwrap());
        assert!(args.next().is_none(), "extra arg: {line}");
        let wants: Vec<i32> = rhs.split_whitespace().map(|s| s.parse::<i32>().unwrap()).collect();
        let (want64, want32) = match wants.as_slice() {
            &[same] => (same, same),
            &[w64, w32] => (w64, w32),
            _ => panic!("bad rhs: {line}"),
        };
        rows.push((a, b, c, want64, want32));
    }
    assert_eq!(rows.len(), 500, "all 500 measured triples");
    rows
}

#[test]
fn mul_div_replays_every_measured_windows_x64_edge_with_and_without_the_lock() {
    let (ctx, mut memory) = x64();
    // Ensure the 64-bit TEB's LastErrorValue slot is mapped and writable.
    let teb = memory.current_tib();
    memory.write_u32(teb as u32 + crate::win32::native::TEB_LAST_ERROR, 0).unwrap();

    let lockless_calls = ctx.lockless_calls().expect("hosted lockless answerer");
    let set_err = ImportName::ByName("SetLastError".into());
    let get_err = ImportName::ByName("GetLastError".into());
    let mul_div = ImportName::ByName("MulDiv".into());

    for dll in ["KERNEL32.dll", "KERNELBASE.dll", "api-ms-win-core-kernel32-legacy-l1-1-0.dll"] {
        let code = ctx.lockless_code(dll, &mul_div);
        assert_eq!(lockless_calls.name(code), Some("MulDiv"), "{dll}!MulDiv lockless code");

        for (index, (a, b, c, want, _)) in measured().into_iter().enumerate() {
            let expected = widen(want as u32);
            // Dirty upper 32 bits in RCX, RDX, R8, as `muldiv2889.c` tested on x64.
            let raw = [
                0xAAAA_5555_0000_0000 | u64::from(a as u32),
                0xBBBB_6666_0000_0000 | u64::from(b as u32),
                0xCCCC_7777_0000_0000 | u64::from(c as u32),
            ];

            let sentinel = if index % 2 == 0 { 0x1357_9BDFu32 } else { 0 };
            SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &set_err, &Args::new(vec![u64::from(sentinel)], true), 0).unwrap();

            let locked = SystemCalls::call(&ctx, &mut memory, dll, &mul_div, &Args::new(raw.to_vec(), true), 0)
                .unwrap_or_else(|| panic!("{dll}!MulDiv({a}, {b}, {c}) not answered"));
            let locked_val = locked.wide.unwrap_or_else(|| widen(locked.value));
            assert_eq!(locked_val as u32 as i32, want, "locked x64 {dll}!MulDiv({a}, {b}, {c})");
            assert_eq!(locked_val, expected, "locked x64 RAX {dll}!MulDiv({a}, {b}, {c})");

            let err_after = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &get_err, &Args::new(vec![], true), 0).unwrap().value;
            assert_eq!(err_after, sentinel, "GetLastError changed on x64 {dll}!MulDiv({a}, {b}, {c})");

            let hosted = lockless_calls
                .answer(code, true, &raw, &mut NoKernelMemory)
                .unwrap_or_else(|| panic!("hosted lockless x64 {dll}!MulDiv({a}, {b}, {c})"));
            assert_eq!(hosted, Answer { value: expected, wide: false }, "hosted lockless x64 {dll}!MulDiv({a}, {b}, {c})");

            if dll == "KERNEL32.dll" {
                let bare = lockless::call("MulDiv", &raw, &mut NoStackMemory)
                    .unwrap_or_else(|| panic!("baremetal lockless x64 MulDiv({a}, {b}, {c})"));
                assert_eq!(bare, expected, "baremetal lockless x64 MulDiv({a}, {b}, {c})");
            }
        }
    }
}

#[test]
fn mul_div_replays_every_measured_windows_x86_edge_with_and_without_the_lock() {
    let (ctx, mut memory) = x86();
    let lockless_calls = ctx.lockless_calls().expect("hosted lockless answerer");
    let set_err = ImportName::ByName("SetLastError".into());
    let get_err = ImportName::ByName("GetLastError".into());
    let mul_div = ImportName::ByName("MulDiv".into());

    for dll in ["KERNEL32.dll", "KERNELBASE.dll", "api-ms-win-core-kernel32-legacy-l1-1-0.dll"] {
        let code = ctx.lockless_code(dll, &mul_div);
        assert_eq!(lockless_calls.name(code), Some("MulDiv"), "{dll}!MulDiv lockless code");
        assert_eq!(lockless_calls.arg_count(code, false), Some(3), "{dll}!MulDiv stdcall args");

        for (index, (a, b, c, _, want)) in measured().into_iter().enumerate() {
            let narrow = [a as u32, b as u32, c as u32];
            let raw = narrow.map(u64::from);

            let sentinel = if index % 2 == 0 { 0x1357_9BDFu32 } else { 0 };
            SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &set_err, &Args::narrow(&[sentinel]), 0).unwrap();

            let locked = SystemCalls::call(&ctx, &mut memory, dll, &mul_div, &Args::narrow(&narrow), 0)
                .unwrap_or_else(|| panic!("{dll}!MulDiv({a}, {b}, {c}) not answered"));
            assert_eq!(locked.arg_count, 3, "stdcall pop count for {dll}!MulDiv");
            assert_eq!(locked.value as i32, want, "locked x86 {dll}!MulDiv({a}, {b}, {c})");

            let err_after = SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &get_err, &Args::narrow(&[]), 0).unwrap().value;
            assert_eq!(err_after, sentinel, "GetLastError changed on x86 {dll}!MulDiv({a}, {b}, {c})");

            let hosted = lockless_calls
                .answer(code, false, &raw, &mut NoKernelMemory)
                .unwrap_or_else(|| panic!("hosted lockless x86 {dll}!MulDiv({a}, {b}, {c})"));
            assert_eq!(hosted, Answer { value: u64::from(want as u32), wide: false }, "hosted lockless x86 {dll}!MulDiv({a}, {b}, {c})");
        }
    }
}
