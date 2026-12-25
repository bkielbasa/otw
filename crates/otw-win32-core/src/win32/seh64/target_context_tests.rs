//! RtlUnwindEx resumes with what the target frame's language handler
//! wrote into its context, as Windows does (#2196):
//! scripts/windows-oracle/tunwind2196.c, run 51834760550 (Server 2025
//! and 2022 alike), kept as `testdata/tunwind2196-windows.txt` and
//! replayed here. Its F's handler sets nothing (mode 0), Rdx (1), Rdx and
//! Rax (2) or Rbx (3) at EXCEPTION_TARGET_UNWIND, in an unwind to F's
//! label with ReturnValue 0x1234; F returns Rbx if set, else Rdx.
//!
//! llvm-mingw's libunwind hands a C++ catch its selector in Rdx this way;
//! lost, GIMP 3's catch in gexiv2 went round in `_Unwind_Resume` for good.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::collided_tests::{x64_image_with, Nested};
use super::test_support::*;
use super::*;

const ORACLE: &str = include_str!("../testdata/tunwind2196-windows.txt");

/// CONTEXT's Rax, Rdx and Rbx.
const RAX: u32 = 0x78;
const RDX: u32 = 0x88;
const RBX: u32 = 0x90;
const RAW: u64 = BASE + 0x8800;
const RECORD: u64 = 0x0070_0000;
const LABEL: u64 = BASE + 0x1050;

/// What Windows printed for `mode`: what F returned, Rax at the label,
/// the handler's calls and the record flags of each.
fn measured(mode: u32) -> (u64, u64, usize, Vec<u32>) {
    let start = format!("mode {mode}: ");
    let line = ORACLE.lines().find_map(|l| l.strip_prefix(start.as_str())).expect("the mode's line");
    let hex = |text: &str| u64::from_str_radix(text.trim().trim_end_matches(',').trim_start_matches("0x"), 16).expect("a hex number");
    let after = |key: &str| line.split(key).nth(1).expect("the key").split(',').next().unwrap();
    let flags: Vec<u32> = line.split("flags").nth(1).unwrap().split_whitespace().map(|f| hex(f) as u32).collect();
    (hex(after("F returned ")), hex(after("rax at L ")), after("handler calls ").trim().parse().unwrap(), flags)
}

/// F (RVAs 0x1000-0x1100, `sub rsp, 0x28`, its own language handler)
/// calls RtlUnwindEx from 0x1015 to its own frame and LABEL, ReturnValue
/// 0x1234; its handler writes `writes` at EXCEPTION_TARGET_UNWIND. What F
/// resumes with, and each handler call's record flags.
fn unwind_to_f(writes: &[(u32, u64)]) -> (FullRegisters, Vec<u32>) {
    let mut ctx = ApiContext::default();
    ctx.image_base = BASE as u32;
    let mut memory = Nested { raw: RAW, raw_target_writes: writes.to_vec(), ..Nested::default() };
    x64_image_with(&mut memory, &[(0x1000, 0x1100, RAW, &[])]);
    let frame = 0x0080_0000u64;
    memory.write_u64(frame as u32 + 0x28, 0).unwrap();
    memory.write_u64(frame as u32 - 8, BASE + 0x1015).unwrap();
    memory.regs.gpr[4] = frame - 8;
    memory.regs.gpr[3] = 0;
    memory.regs.gpr[2] = 0xDEAD;
    memory.write_u32(RECORD as u32, 0xE000_2196).unwrap();
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let outcome = call(&ctx, &mut memory, "RtlUnwindEx", &[frame, LABEL, RECORD, 0x1234, 0, 0]);
    SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
    assert!(outcome.is_some());
    let flags = memory.log.iter().map(|&(_, _, flags)| flags).collect();
    (memory.resumed.expect("resumes at the label"), flags)
}

#[test]
fn the_target_resumes_with_the_rdx_its_handler_set_and_the_unwinds_value_in_rax() {
    // mode 1: F returned 0x5e1ec7, rax at L 0x1234, handler calls 1, flags 0x22
    let (returned, rax, calls, seen) = measured(1);
    let (resumed, flags) = unwind_to_f(&[(RDX, 0x5E1EC7)]);
    assert_eq!((resumed.rip, resumed.gpr[2], resumed.gpr[0]), (LABEL, returned, rax));
    // One call, EXCEPTION_UNWINDING | EXCEPTION_TARGET_UNWIND.
    assert_eq!((flags.len(), flags.clone()), (calls, seen));
    assert_eq!(flags, vec![EH_UNWINDING | EH_TARGET_UNWIND]);
    // mode 2: the handler's Rax is not kept, the unwind's value is.
    let (returned, rax, _, _) = measured(2);
    let (resumed, _) = unwind_to_f(&[(RDX, 0x5E1EC7), (RAX, 0xABCD)]);
    assert_eq!((resumed.gpr[2], resumed.gpr[0]), (returned, rax));
    assert_eq!(rax, 0x1234);
}

#[test]
fn the_target_resumes_with_a_nonvolatile_register_its_handler_set() {
    // mode 3: F returned 0xb0b
    let (returned, rax, _, _) = measured(3);
    let (resumed, _) = unwind_to_f(&[(RBX, 0xB0B)]);
    assert_eq!((resumed.rip, resumed.gpr[3], resumed.gpr[0]), (LABEL, returned, rax));
    // mode 0, a handler that writes nothing: the frame's own registers,
    // the unwind's value in Rax, the handler still called once.
    let (_, rax, calls, seen) = measured(0);
    let (resumed, flags) = unwind_to_f(&[]);
    assert_eq!((resumed.gpr[3], resumed.gpr[4], resumed.gpr[0]), (0, 0x0080_0000, rax));
    assert_eq!((flags.len(), flags), (calls, seen));
}
