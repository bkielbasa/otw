//! A 64-bit program's outs above 4 GiB reach the process, processor and
//! clock queries whole (#1963): Chromium asks GetCurrentThreadStackLimits,
//! GetProcessMemoryInfo, GetLogicalProcessorInformation and
//! QueryInterruptTime with buffers on its stacks and heaps above 4 GiB,
//! the MinGW, Rust and Qt runtimes the NUMA and volume calls. Cut, the
//! answers went to the low half and a buffer whose low half is 0 was
//! taken for NULL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const CURRENT_PROCESS: u64 = 0xFFFF_FFFF_FFFF_FFFF;
const FILL: u64 = 0xAAAA_AAAA_AAAA_AAAA;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn kernel32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, "KERNEL32.dll", name, args)
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    at
}

#[test]
fn process_processor_and_clock_outs_above_4_gib_are_written_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let _ = m.write_bytes_at(HEAP, &[0xAA; 0x1000]);
    // GetCurrentThreadStackLimits(&low, &high), QueryInterruptTime(&time).
    kernel32(&ctx, &mut m, "GetCurrentThreadStackLimits", &[HEAP, HEAP + 8]);
    assert_ne!(m.read_u64_at(HEAP), Some(FILL), "the low limit written");
    assert_ne!(m.read_u64_at(HEAP + 8), Some(FILL), "the high limit written");
    kernel32(&ctx, &mut m, "QueryInterruptTime", &[HEAP + 0x10]);
    assert_ne!(m.read_u64_at(HEAP + 0x10), Some(FILL), "the time written");
    // The NUMA and clock adjustment outs.
    assert_eq!(kernel32(&ctx, &mut m, "GetNumaHighestNodeNumber", &[HEAP + 0x20]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x20), Some(0));
    assert_eq!(kernel32(&ctx, &mut m, "GetNumaNodeProcessorMask", &[0, HEAP + 0x28]), 1);
    assert!(m.read_u64_at(HEAP + 0x28).is_some_and(|mask| mask != FILL && mask != 0));
    assert_eq!(kernel32(&ctx, &mut m, "GetNumaProcessorNode", &[0, HEAP + 0x30]), 1);
    assert_eq!(m.read_bytes_at(HEAP + 0x30, 2).unwrap(), [0, 0xAA]);
    assert_eq!(kernel32(&ctx, &mut m, "GetSystemTimeAdjustment", &[HEAP + 0x40, HEAP + 0x44, HEAP + 0x48]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0x40), m.read_u32_at(HEAP + 0x44), m.read_u32_at(HEAP + 0x48)), (Some(156_250), Some(156_250), Some(1)));
    // K32GetProcessMemoryInfo(process, &counters, size): the counters
    // start with their size.
    assert_eq!(kernel32(&ctx, &mut m, "K32GetProcessMemoryInfo", &[CURRENT_PROCESS, HEAP + 0x100, 72]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x100), Some(72));
    // GetLogicalProcessorInformation(buffer, &length).
    m.write_u32_at(HEAP + 0x1F0, 0x400).unwrap();
    assert_eq!(kernel32(&ctx, &mut m, "GetLogicalProcessorInformation", &[HEAP + 0x200, HEAP + 0x1F0]), 1);
    let length = m.read_u32_at(HEAP + 0x1F0).unwrap();
    assert!(length > 0 && length < 0x400, "{length:#x}");
    assert_ne!(m.read_u64_at(HEAP + 0x200), Some(FILL), "the entries written");
    // GetVolumePathNameW(path, buffer, length).
    let path = put(&mut m, HEAP + 0x800, "C:\\Windows\\System32");
    assert_eq!(kernel32(&ctx, &mut m, "GetVolumePathNameW", &[path, HEAP + 0x900, 260]), 1);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, HEAP + 0x900)), "C:\\");
    // ApiSetQueryApiSetPresence(&name, &present): a UNICODE_STRING and
    // its buffer above 4 GiB.
    let name = "api-ms-win-core-path-l1-1-0";
    let buffer = put(&mut m, HEAP + 0xA40, name);
    let length = 2 * name.len() as u16;
    m.write_bytes_at(HEAP + 0xA00, &[length.to_le_bytes(), length.to_le_bytes(), [0, 0], [0, 0]].concat()).unwrap();
    m.write_u64_at(HEAP + 0xA08, buffer).unwrap();
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "ApiSetQueryApiSetPresence", &[HEAP + 0xA00, HEAP + 0xA80]), 0);
    assert_eq!(m.read_bytes_at(HEAP + 0xA80, 2).unwrap(), [1, 0xAA], "present");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
