//! FreeAddrInfoExW and FreeAddrInfoEx of a 64-bit program, through the
//! real dispatch (#2028): a list OTW built (below 4 GiB) is freed, a
//! pointer above 4 GiB is none of OTW's and frees nothing, where its low
//! half names one of OTW's blocks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::nt6::testing::High;
use crate::win32::ApiContext;

const H: u64 = 0x8_0000_0000;

fn ws2(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let outcome = crate::win32::x64::call(ctx, m, "ws2_32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    outcome.unwrap_or_else(|| panic!("{name} not handled")).value
}

#[test]
fn a_pointer_above_4_gib_frees_none_of_otws_blocks() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    for name in ["FreeAddrInfoExW", "FreeAddrInfoEx"] {
        // A block of OTW's whose next pointer (ai_next, 8 bytes at 56) is
        // NULL, as a list OTW built ends.
        let block = ctx.shared.borrow().heap.alloc(64).unwrap();
        let _ = crate::win32::GuestMemory::write_bytes(&mut m, block, &[0; 64]);
        assert_eq!(ws2(&ctx, &mut m, name, &[H | u64::from(block)]), 0);
        assert!(ctx.shared.borrow().heap.size_of(block).is_some(), "{name}: the low half's block kept");
        assert_eq!(ws2(&ctx, &mut m, name, &[u64::from(block)]), 0);
        assert!(ctx.shared.borrow().heap.size_of(block).is_none(), "{name}: OTW's list freed");
    }
}
