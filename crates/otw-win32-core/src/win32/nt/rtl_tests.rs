//! Tests of the run-time library's bitmaps and interlocked lists.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

#[test]
fn rtl_bitmaps_find_clear_runs_and_set_them() {
    use super::call;
    // wpfgfx's handle tables: RtlInitializeBitMap over a buffer, then
    // RtlFindClearBitsAndSet for free slots, RtlClearBits to free (#58).
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let (header, buffer) = (0x5000u64, 0x6000u64);
    memory.write_bytes(buffer as u32, &[0; 8]).unwrap();
    let c = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, a: &[u64]| call(&ctx, memory, name, a).unwrap().wide.unwrap();
    c(&mut memory, "RtlInitializeBitMap", &[header, buffer, 64]);
    assert_eq!(memory.read_u32(header as u32), Some(64));
    assert_eq!(memory.read_u64(header as u32 + 8), Some(buffer));
    assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 3, 0]), 0);
    assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 2, 0]), 3);
    assert_eq!(memory.read_bytes(buffer as u32, 1), Some(vec![0x1F]));
    c(&mut memory, "RtlClearBits", &[header, 1, 1]);
    assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 1, 0]), 1, "the freed slot");
    assert_eq!(c(&mut memory, "RtlFindClearBits", &[header, 4, 62]), 5, "from the hint, then from the start");
    assert_eq!(c(&mut memory, "RtlNumberOfSetBits", &[header]), 5);
    assert_eq!(c(&mut memory, "RtlAreBitsSet", &[header, 0, 5]), 1);
    assert_eq!(c(&mut memory, "RtlAreBitsClear", &[header, 5, 59]), 1);
    c(&mut memory, "RtlSetBits", &[header, 5, 59]);
    assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 1, 0]), u32::MAX as u64, "full");
}

#[test]
fn rtl_slist_names_are_the_kernel32_functions() {
    use super::call;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let (head, entry) = (0x5000u64, 0x6010u64);
    memory.write_bytes(head as u32, &[0; 16]).unwrap();
    call(&ctx, &mut memory, "RtlInterlockedPushEntrySList", &[head, entry]).unwrap();
    assert_eq!(call(&ctx, &mut memory, "RtlQueryDepthSList", &[head]).unwrap().wide, Some(1));
    assert_eq!(call(&ctx, &mut memory, "RtlInterlockedFlushSList", &[head]).unwrap().wide, Some(entry));
    assert_eq!(call(&ctx, &mut memory, "RtlQueryDepthSList", &[head]).unwrap().wide, Some(0));
}
