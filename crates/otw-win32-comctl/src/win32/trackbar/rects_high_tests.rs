//! A 64-bit program's trackbar (#2028): TBM_GETCHANNELRECT and
//! TBM_GETTHUMBRECT write their RECT where the program has it, above
//! 4 GiB as below; nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::commctrl::bars_high_tests::{ints, low_and_high, send, structure, Proc};

#[test]
fn a_trackbars_channel_and_thumb_rectangles_above_4_gib_are_whole() {
    let tb: Proc = trackbar_proc;
    let answers = low_and_high("msctls_trackbar32", 0x5000_0000, (200, 30), |ctx, m, bar, base| {
        let mut out = Vec::new();
        for (k, msg) in [TBM_GETCHANNELRECT, TBM_GETTHUMBRECT].into_iter().enumerate() {
            let rect = structure(m, base + 0x20 * k as u64, 16, &[]);
            send(ctx, m, tb, bar, msg, 0, rect);
            out.extend(ints(m, rect, 4).into_iter().map(i64::from));
        }
        out
    });
    assert!(answers[2] > answers[0] && answers[6] > answers[4], "two rectangles: {answers:?}");
}
