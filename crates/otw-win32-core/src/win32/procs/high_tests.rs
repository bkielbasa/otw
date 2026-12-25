//! NtQuerySystemInformation with a 64-bit program's buffer above 4 GiB
//! (#2173): VS Code asks for SystemProcessorPerformanceInformation in its
//! PartitionAlloc heap (0x12d4_0244_18c0), and the 48 bytes per processor
//! were written at the buffer's low half, inside Code.exe's image. The
//! same calls run with the buffer below 4 GiB and above it must give the
//! same answers, and the run above writes nothing at a low half.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::api;
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    api::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
}

/// SYSTEM_PROCESS_INFORMATION's entries (a 64-bit program's layout) at
/// `at`: (process id, threads, name, where the name is from `at`).
fn walk(m: &mut High, at: u64) -> Vec<(u64, u32, String, u64)> {
    let mut out = Vec::new();
    let mut entry = at;
    for _ in 0..64 {
        let next = m.read_u32_at(entry).unwrap();
        let threads = m.read_u32_at(entry + 4).unwrap();
        let length = m.read_bytes_at(entry + 56, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap();
        let buffer = m.read_u64_at(entry + 64).unwrap();
        let pid = m.read_u64_at(entry + 80).unwrap();
        let name = if buffer == 0 {
            String::new()
        } else {
            let bytes = m.read_bytes_at(buffer, length as usize).unwrap();
            let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        };
        out.push((pid, threads, name, if buffer == 0 { 0 } else { buffer - at }));
        if next == 0 {
            break;
        }
        entry += u64::from(next);
    }
    out
}

/// The calls a program makes, with its buffer at `buffer` and the
/// length's out at `returned`: what each answered.
fn run(ctx: &ApiContext, m: &mut High, buffer: u64, returned: u64) -> Vec<String> {
    let mut lines = Vec::new();
    // SystemBasicInformation: 64 bytes, the page size at 8.
    let status = call(ctx, m, "NtQuerySystemInformation", &[0, buffer, 64, returned]);
    lines.push(format!("basic {status:x} {:?} page {:?}", m.read_u32_at(returned), m.read_u32_at(buffer + 8)));
    let status = call(ctx, m, "ZwQuerySystemInformation", &[0, buffer, 16, returned]);
    lines.push(format!("basic short {status:x} {:?}", m.read_u32_at(returned)));
    // SystemProcessorPerformanceInformation: 48 bytes a processor.
    let cpus = crate::platform::load::cpu_count() as u64;
    m.write_bytes_at(buffer, &vec![0xAA; 48 * cpus as usize]).unwrap();
    let status = call(ctx, m, "NtQuerySystemInformation", &[8, buffer, 48 * cpus, returned]);
    let reserved = m.read_bytes_at(buffer + 40, 8).unwrap();
    lines.push(format!("processors {status:x} {:?} reserved {reserved:?}", m.read_u32_at(returned).map(|n| u64::from(n) / 48 == cpus)));
    // SystemTimeOfDayInformation: 48 bytes, the boot before now.
    let status = call(ctx, m, "RtlGetNativeSystemInformation", &[3, buffer, 48, returned]);
    let (boot, now) = (m.read_u64_at(buffer).unwrap(), m.read_u64_at(buffer + 8).unwrap());
    lines.push(format!("time of day {status:x} {:?} {}", m.read_u32_at(returned), boot <= now && now != 0));
    // SystemProcessInformation: the names' pointers into the buffer.
    let status = call(ctx, m, "NtQuerySystemInformation", &[5, buffer, 16, returned]);
    let needed = u64::from(m.read_u32_at(returned).unwrap());
    lines.push(format!("processes short {status:x}"));
    let status = call(ctx, m, "NtQuerySystemInformation", &[5, buffer, needed, returned]);
    lines.push(format!("processes {status:x} {}", m.read_u32_at(returned) == Some(needed as u32)));
    for (pid, threads, name, offset) in walk(m, buffer) {
        lines.push(format!("  {pid} {threads} {name:?} {}", offset < needed));
    }
    lines
}

#[test]
fn nt_query_system_information_writes_a_buffer_above_4_gib_whole() {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.pid = pid;
        shared.program_path = b"C:\\Code.exe".to_vec();
    }
    let mut low = High::new();
    let below = run(&ctx, &mut low, 0x10_0000, 0x2000);
    let mut high = High::new();
    let (buffer, returned) = (0x12d4_0010_0000u64, 0x12d4_0000_2000u64);
    let above = run(&ctx, &mut high, buffer, returned);
    crate::win32::kobj::with(|k| k.end(pid, 0));
    super::forget(pid);
    assert_eq!(above, below, "the same answers above 4 GiB");
    assert!(below.iter().any(|l| l.contains("\"System\"")) && below.iter().any(|l| l.contains("\"Code.exe\"")), "the process list: {below:?}");
    assert!(below[2].contains("Some(true) reserved [0, 0, 0, 0, 0, 0, 0, 0]"), "{below:?}");
    // Nothing at the low halves (the buffer's at 0x10_0000, the out's at
    // 0x2000).
    let written: Vec<u32> = (0..0x20_0000u32).filter(|a| high.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
