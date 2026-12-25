//! Windows 8 and 10's KERNEL32 calls take a 64-bit program's pointers
//! whole (#2028): Get/SetProcessInformation read and wrote the
//! information at its low half, and a
//! pointer whose low half is 0 (GetCurrentPackageId's length,
//! GetCurrentPackageInfo's, PrefetchVirtualMemory's ranges) was taken for
//! NULL. Every pointer is at 0x8_0000_0000 or above; nothing lands in the
//! low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;
const CURRENT: u64 = u64::MAX;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn run(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = crate::win32::nt6::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn outs_whose_low_half_is_0_are_no_null() {
    let (ctx, mut m) = x64();
    for name in ["GetCurrentPackageId", "GetCurrentPackageFamilyName", "GetCurrentPackagePath"] {
        assert_eq!(run(&ctx, &mut m, name, &[HEAP, 0]), APPMODEL_ERROR_NO_PACKAGE, "{name}");
    }
    assert_eq!(run(&ctx, &mut m, "GetCurrentPackageInfo", &[0, HEAP, 0, HEAP + 8]), APPMODEL_ERROR_NO_PACKAGE);
    // (process, count, ranges, flags): ranges at the heap's start.
    assert_eq!(run(&ctx, &mut m, "PrefetchVirtualMemory", &[CURRENT, 1, HEAP, 0]), 1);
    low_half_untouched(&m);
}

#[test]
fn process_information_is_written_and_read_whole() {
    let (ctx, mut m) = x64();
    // A process of its own: the settings are kept by process id.
    ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
    // MEMORY_PRIORITY_INFORMATION: set to 2, read back.
    let info = HEAP + 0x100;
    m.write_u32_at(info, 2).unwrap();
    assert_eq!(run(&ctx, &mut m, "SetProcessInformation", &[CURRENT, u64::from(MEMORY_PRIORITY), info, 4]), 1);
    let back = HEAP + 0x200;
    assert_eq!(run(&ctx, &mut m, "GetProcessInformation", &[CURRENT, u64::from(MEMORY_PRIORITY), back, 4]), 1);
    assert_eq!(m.read_u32_at(back), Some(2));
    // PROCESS_MACHINE_INFORMATION: AMD64, user and kernel enabled.
    assert_eq!(run(&ctx, &mut m, "GetProcessInformation", &[CURRENT, u64::from(MACHINE_TYPE), back, 8]), 1);
    assert_eq!((m.read_u32_at(back), m.read_u32_at(back + 4)), (Some(0x8664), Some(3)));
    super::forget(ctx.shared.borrow().pid);
    low_half_untouched(&m);
}

/// GetProcessDEPPolicy of a 64-bit program (Round 18 of #2028): FALSE
/// (ERROR_NOT_SUPPORTED) wherever its outs are, and nothing written, the
/// same above 4 GiB as below.
#[test]
fn a_64_bit_programs_dep_policy_is_refused_wherever_its_outs_are() {
    let mut answers = Vec::new();
    for base in [0x0010_0000, HEAP] {
        let (ctx, mut m) = x64();
        m.write_u32_at(base, 0xEEEE).unwrap();
        m.write_u32_at(base + 8, 0xEEEE).unwrap();
        let answer = run(&ctx, &mut m, "GetProcessDEPPolicy", &[CURRENT, base, base + 8]);
        answers.push((answer, m.read_u32_at(base), m.read_u32_at(base + 8)));
        if base == HEAP {
            low_half_untouched(&m);
        }
    }
    assert_eq!(answers[1], answers[0]);
    assert_eq!(answers[0], (0, Some(0xEEEE), Some(0xEEEE)));
}
