//! CreateIconIndirect of a 64-bit program whose ICONINFO is above 4 GiB
//! (#2106): read at its whole address, not at its low half.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn create_icon_indirect_reads_an_iconinfo_above_4_gib_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    // A 16 x 32 monochrome mask (all 0: AND 0 / XOR 0, black) and a
    // cursor's ICONINFO { FALSE, 3, 5, mask, NULL } at 0x8_0000_1000; a
    // decoy at its low half.
    let mask = call(&ctx, &mut m, "GDI32.dll", "CreateBitmap", &[16, 32, 1, 1, 0]);
    assert_ne!(mask, 0);
    let info = HEAP + 0x1000;
    let mut bytes: Vec<u8> = [0u32, 3, 5, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
    bytes.extend(mask.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    m.write_bytes_at(info, &bytes).unwrap();
    let icon = call(&ctx, &mut m, "USER32.dll", "CreateIconIndirect", &[info]) as u32;
    let planes = super::icon_planes::icon_planes(&ctx, icon).expect("its planes, from the ICONINFO above 4 GiB");
    assert_eq!((planes.width, planes.height, planes.mono, planes.hot), (16, 16, true, Some((3, 5))));
    assert!(planes.and.iter().all(|&set| !set) && planes.image.iter().all(|&p| p == 0));
}
