//! #2152's functions take a 64-bit program's pointers whole: each reads
//! and writes its structures above 4 GiB (the MSYS2 runtime's heap is at
//! 0x8_0000_0000, #1919), nothing at their low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.write_bytes_at(HEAP, &[0; 0x1000]).unwrap();
    (ctx, m)
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt6::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

#[test]
fn set_security_descriptor_control_takes_its_descriptor_whole() {
    let (ctx, mut m) = x64();
    m.write_bytes_at(HEAP, &[1, 0, 0, 0]).unwrap();
    assert_eq!(call(&ctx, &mut m, "SetSecurityDescriptorControl", &[HEAP, 0x1000, 0x1000]), 1);
    assert_eq!(m.read_u16_at(HEAP + 2), Some(0x1000));
    low_half_untouched(&m);
}

#[test]
fn nt_allocate_virtual_memory_ex_takes_its_base_and_size_whole() {
    let (ctx, mut m) = x64();
    m.write_u64_at(HEAP + 8, 0x1234).unwrap();
    assert_eq!(call(&ctx, &mut m, "NtAllocateVirtualMemoryEx", &[u64::MAX, HEAP, HEAP + 8, 0x3000, 4, 0, 0]), 0);
    assert_ne!(m.read_u64_at(HEAP), Some(0));
    assert_eq!(m.read_u64_at(HEAP + 8), Some(0x2000));
    // Its extended parameters too: a NULL list with a count refused.
    assert_eq!(call(&ctx, &mut m, "NtAllocateVirtualMemoryEx", &[u64::MAX, HEAP, HEAP + 8, 0x3000, 4, 0, 1]), 0xC000_000D);
    low_half_untouched(&m);
}

#[test]
fn event_tracing_takes_its_log_and_handles_whole() {
    let (ctx, mut m) = x64();
    let name = HEAP + 0x200;
    m.write_bytes_at(name, &wide("NoSuchSession2152")).unwrap();
    m.write_u64_at(HEAP + 8, name).unwrap();
    m.write_u32_at(HEAP + 0x1C, 0x1000_0100).unwrap();
    let trace = call(&ctx, &mut m, "OpenTraceW", &[HEAP]);
    assert_ne!(trace, u64::MAX, "a real-time session's name read whole");
    m.write_u64_at(HEAP + 0x300, trace).unwrap();
    assert_eq!(call(&ctx, &mut m, "ProcessTrace", &[HEAP + 0x300, 1, 0, 0]), 4201);
    assert_eq!(call(&ctx, &mut m, "CloseTrace", &[trace]), 0);
    // TdhGetEventInformation's event and size.
    m.write_u32_at(HEAP + 0x400, 0x1234).unwrap();
    assert_eq!(call(&ctx, &mut m, "TdhGetEventInformation", &[HEAP + 0x500, 0, 0, 0, HEAP + 0x400]), 87, "a size read whole");
    m.write_u32_at(HEAP + 0x400, 0).unwrap();
    assert_eq!(call(&ctx, &mut m, "TdhGetEventInformation", &[HEAP + 0x500, 0, 0, 0, HEAP + 0x400]), 1168);
    low_half_untouched(&m);
}

#[test]
fn process_snapshots_write_their_handles_whole() {
    let (ctx, mut m) = x64();
    assert_eq!(call(&ctx, &mut m, "PssCaptureSnapshot", &[u64::MAX, 0, 0, HEAP]), 0);
    assert_eq!(call(&ctx, &mut m, "PssWalkMarkerCreate", &[0, HEAP + 8]), 0);
    let (snap, marker) = (m.read_u64_at(HEAP).unwrap(), m.read_u64_at(HEAP + 8).unwrap());
    assert!(snap != 0 && marker != 0);
    assert_eq!(call(&ctx, &mut m, "PssWalkSnapshot", &[snap, 3, marker, HEAP + 0x100, 0x78]), 1168);
    assert_eq!(call(&ctx, &mut m, "PssWalkMarkerFree", &[marker]), 0);
    assert_eq!(call(&ctx, &mut m, "PssFreeSnapshot", &[u64::MAX, snap]), 0);
}

#[test]
fn nt_create_named_pipe_file_takes_its_attributes_and_outs_whole() {
    let (ctx, mut m) = x64();
    // OBJECT_ATTRIBUTES at HEAP, its UNICODE_STRING at +0x40 naming
    // +0x80; the handle out at +0x200, the I/O status block at +0x210,
    // the timeout at +0x220.
    let text: Vec<u8> = "\\??\\pipe\\otw2152-high".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(HEAP + 0x80, &text).unwrap();
    m.write_bytes_at(HEAP + 0x40, &(text.len() as u16).to_le_bytes()).unwrap();
    m.write_bytes_at(HEAP + 0x42, &(text.len() as u16).to_le_bytes()).unwrap();
    m.write_u64_at(HEAP + 0x48, HEAP + 0x80).unwrap();
    m.write_u32_at(HEAP, 0x30).unwrap();
    m.write_u64_at(HEAP + 0x10, HEAP + 0x40).unwrap();
    m.write_u64_at(HEAP + 0x220, (-500_000i64) as u64).unwrap();
    let args = [HEAP + 0x200, 0x8010_0000, HEAP, HEAP + 0x210, 3, 2, 0x20, 0, 0, 0, 1, 4096, 4096, HEAP + 0x220];
    assert_eq!(call(&ctx, &mut m, "NtCreateNamedPipeFile", &args), 0);
    let handle = m.read_u64_at(HEAP + 0x200).unwrap();
    assert_ne!(handle, 0);
    assert_eq!((m.read_u32_at(HEAP + 0x210), m.read_u64_at(HEAP + 0x218)), (Some(0), Some(2)), "STATUS_SUCCESS, FILE_CREATED");
}
