//! A job's information is read from and written to a 64-bit program's
//! structures whole (#2028): Set/QueryInformationJobObject read the limits
//! and wrote them, the UI restrictions and the length out at the low
//! halves. Every pointer is at 0x8_0000_0000 or above; nothing lands in
//! the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::{call, read_limits, write_limits, Limits, LIMIT_ACTIVE_PROCESS};
use crate::win32::nt6::testing::High;
use crate::win32::{kobj, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn run(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn job_limits_and_restrictions_are_read_and_written_whole() {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = kobj::with(|k| k.new_pid(0, false));
        shared.x64 = true;
    }
    let mut m = High::new();
    let job = run(&ctx, &mut m, "CreateJobObjectW", &[0, 0]);
    assert_ne!(job, 0);
    let limits = Limits { flags: LIMIT_ACTIVE_PROCESS, active_processes: 3, ..Limits::default() };
    // JOBOBJECT_EXTENDED_LIMIT_INFORMATION (9), 144 bytes in a 64-bit
    // process, at the heap's start + 4 GiB: its low half 0.
    let info = HEAP + 0x1_0000_0000;
    write_limits(&mut m, info, &limits, true);
    assert_eq!(run(&ctx, &mut m, "SetInformationJobObject", &[job, 9, info, 144]), 1);
    m.write_u32_at(HEAP + 0x100, 0x20).unwrap(); // UILIMIT_READCLIPBOARD
    assert_eq!(run(&ctx, &mut m, "SetInformationJobObject", &[job, 4, HEAP + 0x100, 4]), 1);
    let (out, returned) = (HEAP + 0x200, HEAP + 0x400);
    assert_eq!(run(&ctx, &mut m, "QueryInformationJobObject", &[job, 9, out, 144, returned]), 1);
    assert_eq!(read_limits(&mut m, out, true), limits);
    assert_eq!(m.read_u32_at(returned), Some(144));
    assert_eq!(run(&ctx, &mut m, "QueryInformationJobObject", &[job, 4, out, 4, returned]), 1);
    assert_eq!(m.read_u32_at(out), Some(0x20));
    assert_eq!(m.read_u32_at(returned), Some(4));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn job_group_information_is_read_and_written_whole() {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = kobj::with(|k| k.new_pid(0, false));
        shared.x64 = true;
        shared.processors = 8;
    }
    let mut m = High::new();
    let job = run(&ctx, &mut m, "CreateJobObjectW", &[0, 0]);
    assert_eq!(run(&ctx, &mut m, "AssignProcessToJobObject", &[job, u64::MAX]), 1);

    // Pointers whose low 32-bit halves are 0: a truncated read/write sees NULL.
    let info = HEAP + 0x1_0000_0000;
    let returned = HEAP + 0x2_0000_0000;

    // Java 25's size probe (NULL job, class 14, NULL buffer, 0 length, &returned > 4 GiB).
    assert_eq!(run(&ctx, &mut m, "QueryInformationJobObject", &[0, 14, 0, 0, returned]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 122);
    assert_eq!(m.read_u32_at(returned), Some(16));

    // Read default GROUP_AFFINITY (8 processors -> mask 0xFF, group 0).
    assert_eq!(run(&ctx, &mut m, "QueryInformationJobObject", &[0, 14, info, 16, returned]), 1);
    assert_eq!(m.read_u64_at(info), Some(0xFF));
    assert_eq!(m.read_bytes_at(info + 8, 8), Some(vec![0; 8]));
    assert_eq!(m.read_u32_at(returned), Some(16));

    // Set GROUP_AFFINITY (class 14) and USHORT group (class 11) above 4 GiB, then read back.
    m.write_u64_at(info, 0x05).unwrap();
    m.write_bytes_at(info + 8, &[0; 8]).unwrap();
    assert_eq!(run(&ctx, &mut m, "SetInformationJobObject", &[job, 14, info, 16]), 1);

    let out = HEAP + 0x3_0000_0000;
    assert_eq!(
        crate::win32::ntdll_more::call(&ctx, &mut m, "NtQueryInformationJobObject", &[0, 14, out, 16, returned]).unwrap().wide,
        Some(0)
    );
    assert_eq!(m.read_u64_at(out), Some(0x05));
    assert_eq!(m.read_u32_at(returned), Some(16));

    assert_eq!(run(&ctx, &mut m, "QueryInformationJobObject", &[job, 11, out, 2, returned]), 1);
    assert_eq!(m.read_u16_at(out), Some(0));
    assert_eq!(m.read_u32_at(returned), Some(2));

    let job2 = run(&ctx, &mut m, "CreateJobObjectW", &[0, 0]);
    m.write_bytes_at(info, &0u16.to_le_bytes()).unwrap();
    assert_eq!(run(&ctx, &mut m, "SetInformationJobObject", &[job2, 11, info, 2]), 1);
    assert_eq!(run(&ctx, &mut m, "QueryInformationJobObject", &[job2, 11, out, 2, returned]), 1);
    assert_eq!(m.read_u16_at(out), Some(0));
    assert_eq!(m.read_u32_at(returned), Some(2));

    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
