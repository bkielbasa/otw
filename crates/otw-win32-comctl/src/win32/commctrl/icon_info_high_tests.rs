//! GetIconInfo and GetIconInfoEx of a 64-bit program whose ICONINFO is
//! above 4 GiB (#2106): written at its whole address, nothing in the low
//! 64 KiB; and GetIconInfo of an icon with planes gives them back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, user::icon_planes, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn get_icon_info_and_ex_write_an_iconinfo_above_4_gib_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    // A CreateCursor-like 16 x 16 monochrome cursor, hot spot 3, 5.
    let icon = ctx.shared.borrow_mut().alloc_user_handle();
    let planes = icon_planes::IconPlanes::of_bits(16, 16, &[0xFF; 32], &[0; 32]).unwrap();
    icon_planes::remember_icon_planes(&ctx, icon, icon_planes::IconPlanes { hot: Some((3, 5)), ..planes });
    for (name, out, start) in [("GetIconInfo", HEAP + 0x1000, 0), ("GetIconInfoExW", HEAP + 0x2000, 4)] {
        m.write_bytes_at(out, &[0xAA; 1080]).unwrap();
        let answer = crate::win32::x64::with_whole(&ctx, &[u64::from(icon), out], || super::dispatch(&ctx, &mut m, name, &[icon, out as u32]).unwrap().value);
        assert_eq!(answer, 1, "{name}");
        assert_eq!([m.read_u32_at(out + start), m.read_u32_at(out + start + 4), m.read_u32_at(out + start + 8)], [Some(0), Some(3), Some(5)], "{name}: a cursor's");
        let mask = m.read_u64_at(out + 16).unwrap() as u32;
        let mask = crate::win32::gdi::bitmap_argb(&ctx, &mut m, mask).unwrap();
        assert_eq!((mask.width, mask.height, mask.bits_per_pixel), (16, 32, 1), "{name}: monochrome, AND above XOR");
        assert_eq!(m.read_u64_at(out + 24), Some(0), "{name}: no colour bitmap");
    }
    nothing_low(&m);
}
