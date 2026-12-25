//! ExtCreatePen with a pattern brush whose bitmap is no bitmap (#2229):
//! the pen is not made and the last error says why, as for the other
//! brushes it cannot use; OTW itself used to stop there (its state was
//! still borrowed when the error was set).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemory;

const PS_GEOMETRIC: u32 = 0x0001_0000;
const LOGBRUSH: u32 = 0x1000;

#[test]
fn a_pattern_pen_of_no_bitmap_fails_with_invalid_parameter() {
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    for brush_style in [3u32, 7] {
        let _ = m.write_u32(LOGBRUSH, brush_style);
        let _ = m.write_u32(LOGBRUSH + 4, 0);
        let _ = m.write_u32(LOGBRUSH + 8, 0x1234);
        ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(ext_create_pen(&ctx, &mut m, &[PS_GEOMETRIC, 1, LOGBRUSH, 0, 0]), 0, "brush style {brush_style}");
        assert_eq!(ctx.shared.borrow().last_error, 87);
    }
}
