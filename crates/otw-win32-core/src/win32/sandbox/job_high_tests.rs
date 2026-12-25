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
use crate::win32::{kobj, ApiContext, GuestMemoryAt};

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
