//! Tests of the processors' records, random bytes and the memory status.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::x64;
use crate::win32::GuestMemory;

/// The logical processors std::thread::hardware_concurrency counts
/// (msvcp140's _Thrd_hardware_concurrency): the bits of each package
/// record's group masks.
fn hardware_concurrency(records: &[u8], wide: bool) -> u32 {
    let mut count = 0;
    let mut at = 0;
    while at < records.len() {
        let word = |o: usize| u32::from_le_bytes(records[at + o..at + o + 4].try_into().unwrap());
        let (kind, size) = (word(0), word(4) as usize);
        if kind == 3 {
            let groups = u16::from_le_bytes([records[at + 30], records[at + 31]]) as usize;
            for g in 0..groups {
                let mask_at = at + 32 + g * if wide { 16 } else { 12 };
                let mask = if wide {
                    u64::from_le_bytes(records[mask_at..mask_at + 8].try_into().unwrap())
                } else {
                    u64::from(u32::from_le_bytes(records[mask_at..mask_at + 4].try_into().unwrap()))
                };
                count += mask.count_ones();
            }
        }
        at += size;
    }
    count
}

#[test]
fn logical_processors_are_the_one_get_system_info_reports() {
    // The sizes of the SDK's structures, for both layouts.
    for (wide, package, group) in [(true, 48, 80), (false, 44, 76)] {
        let records = super::processor_information(3, wide, 1);
        assert_eq!(records.len(), package);
        assert_eq!(hardware_concurrency(&records, wide), 1);
        assert_eq!(super::processor_information(4, wide, 1).len(), group);
        let all = super::processor_information(0xFFFF, wide, 1);
        assert_eq!(hardware_concurrency(&all, wide), 1);
        // Each record's size leads to the next, and they fill the buffer.
        let mut at = 0;
        let mut kinds = Vec::new();
        while at < all.len() {
            kinds.push(u32::from_le_bytes(all[at..at + 4].try_into().unwrap()));
            at += u32::from_le_bytes(all[at + 4..at + 8].try_into().unwrap()) as usize;
        }
        assert_eq!((at, kinds), (all.len(), vec![0, 1, 2, 3, 4]));
    }
    // Too small a buffer: the size it needs, and ERROR_INSUFFICIENT_BUFFER.
    let (ctx, mut memory) = x64();
    let _ = memory.write_u32(0x2000, 0);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, args: &[u64]| {
        super::call(&ctx, memory, "GetLogicalProcessorInformationEx", args).unwrap().wide.unwrap()
    };
    assert_eq!(call(&mut memory, &[3, 0, 0x2000]), 0);
    assert_eq!(memory.read_u32(0x2000), Some(48));
    assert_eq!(ctx.shared.borrow().last_error, 122);
    assert_eq!(call(&mut memory, &[3, 0x3000, 0x2000]), 1);
    assert_eq!(memory.read_u32(0x3000 + 32), Some(1));
}

#[test]
fn fills_and_random_bytes_of_gigabytes_make_no_buffer_that_big() {
    // memset, RtlGenRandom, ProcessPrng, BCryptGenRandom with a length
    // the program got wrong (#348): what memory there is is written,
    // a piece at a time; no block of OTW's that size is asked for.
    use crate::kernel::memory::{TestWindow, FILL_PIECE};
    let ctx = crate::win32::ApiContext::default();
    let mut memory = TestWindow::new(0x1_0000, 0x2_0000);
    let _ = super::call(&ctx, &mut memory, "memset", &[0x1_0000, 0x5A, 0xFFFF_FFFF_FFFF]);
    assert!(memory.bytes.iter().all(|&b| b == 0x5A));
    assert_eq!(memory.largest, FILL_PIECE);
    for (name, args) in [
        ("SystemFunction036", [0x1_0000u64, 0xFFFF_FFFF, 0]),
        ("ProcessPrng", [0x1_0000, 0xFFFF_FFFF_FFFF, 0]),
        ("BCryptGenRandom", [0, 0x1_0000, 0xFFFF_FFFF]),
    ] {
        let mut memory = TestWindow::new(0x1_0000, 0x2_0000);
        let _ = super::call(&ctx, &mut memory, name, &args);
        assert!(memory.largest <= 4096, "{name}: {}", memory.largest);
        assert!(memory.bytes[0x1_F000..].iter().any(|&b| b != 0), "{name} wrote to the end");
    }
    // InitializeProcThreadAttributeList for 4 billion attributes:
    // ERROR_INVALID_PARAMETER, not a list of 96 GiB.
    let mut memory = TestWindow::new(0x1_0000, 0x2_0000);
    let made = super::call(&ctx, &mut memory, "InitializeProcThreadAttributeList", &[0x1_0000, 0xFFFF_FFFF, 0, 0x1_1000]);
    assert_eq!(made.map(|o| o.value), Some(0));
    assert_eq!(ctx.shared.borrow().last_error, 87);
}

#[test]
fn global_memory_status_ex_tells_of_the_machine_s_memory() {
    // A 3 GiB machine (the test VM), half of it in use.
    let status = super::memory_status_ex(3 << 30, 3 << 29);
    let field = |at: usize| u64::from_le_bytes(status[at..at + 8].try_into().unwrap());
    assert_eq!(status.len(), 64);
    assert_eq!(u32::from_le_bytes(status[4..8].try_into().unwrap()), 50);
    // More than 2 GiB: Firefox's stub installer picks 64-bit Firefox.
    assert_eq!((field(8), field(16)), (3 << 30, 3 << 29));
    assert!(field(8) > 0x8000_0000);
    assert_eq!((field(24), field(32)), (5 << 30, (3 << 29) + (2 << 30)));
    assert_eq!(super::memory_status_ex(0, 0)[4..8], [0, 0, 0, 0]);
}
