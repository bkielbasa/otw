//! TileWindows' and CascadeWindows' rectangle and window list of a 64-bit
//! program above 4 GiB (Round 18 of #2028): read at their whole
//! addresses, as the same ones below 4 GiB are, the list's handles a
//! pointer apart.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemoryAt};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

fn read(base: u64) -> (Option<(i32, i32, i32, i32)>, Option<Vec<u32>>, High) {
    let mut m = High::new();
    for (i, value) in [10i32, -20, 600, 400].into_iter().enumerate() {
        m.write_u32_at(base + 4 * i as u64, value as u32).unwrap();
    }
    for (i, hwnd) in [0x1_0010u64, 0x1_0020, 0x1_0030].into_iter().enumerate() {
        m.write_u64_at(base + 0x100 + 8 * i as u64, hwnd).unwrap();
    }
    let rect = super::read_rect(&mut m, base).map(|r| (r.left, r.top, r.right, r.bottom));
    let kids = super::read_kids(&mut m, base + 0x100, 3);
    (rect, kids, m)
}

#[test]
fn the_rectangle_and_the_list_are_read_whole() {
    let (low_rect, low_kids, _) = read(LOW);
    let (high_rect, high_kids, m) = read(HEAP);
    assert_eq!((high_rect, &high_kids), (low_rect, &low_kids));
    assert_eq!(low_rect, Some((10, -20, 600, 400)));
    assert_eq!(low_kids, Some(vec![0x1_0010, 0x1_0020, 0x1_0030]));
    assert_eq!(super::read_rect(&mut High::new(), 0), None, "no rectangle");
    // A 64-bit call's whole arguments reach them: no window is in the
    // list (none was made), so none is arranged, and nothing is read or
    // written at the low halves.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = m;
    let whole = [0, 0, HEAP, 3, HEAP + 0x100];
    let narrow: Vec<u32> = whole.iter().map(|&v| v as u32).collect();
    let arranged = crate::win32::x64::as_call(&ctx, &whole, || super::dispatch(&ctx, &mut m, "CascadeWindows", &narrow));
    assert_eq!(arranged, Some(0));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
