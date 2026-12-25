//! The geographical calls write into a 64-bit program's buffers whole
//! (#2028): GetUserDefaultGeoName and GetGeoInfo wrote at the buffer's
//! low half, and GetGeoInfo took a buffer whose low half is 0 for none.
//! Every pointer is at 0x8_0000_0000 or above; nothing lands in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::High;
use crate::win32::{unicode, ApiContext, GuestMemory};

const HEAP: u64 = 0x8_0000_0000;

fn run(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = crate::win32::nt6::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn geo_names_and_information_are_written_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    assert_eq!(run(&ctx, &mut m, "GetUserDefaultGeoName", &[HEAP, 3]), 3);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, HEAP)), "US");
    // GEO_FRIENDLYNAME into a buffer at the heap's start + 4 GiB, its low
    // half 0.
    let buffer = HEAP + 0x1_0000_0000;
    assert_eq!(run(&ctx, &mut m, "GetGeoInfoW", &[244, 8, buffer, 32, 0]), 14);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, buffer)), "United States");
    assert_eq!(run(&ctx, &mut m, "GetGeoInfoA", &[244, 5, HEAP + 0x100, 10, 0]), 4);
    assert_eq!(m.read_bytes_at(HEAP + 0x100, 4).unwrap(), b"USA\0");
    low_half_untouched(&m);
}
