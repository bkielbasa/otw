//! A 64-bit program's up-down control (#2028): the UDACCEL arrays,
//! UDM_GETRANGE32's two outs (wParam and lParam) and UDM_GETPOS32's
//! error out are read and written where the program has them, above
//! 4 GiB as below; nothing lands in the low 64 KiB. (UDACCEL: nSec and
//! nInc, 4 bytes each, on x64 too.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::commctrl::bars_high_tests::{ints, low_and_high, send, structure, Proc};

#[test]
fn an_up_downs_range_position_and_accelerators_above_4_gib_are_whole() {
    let ud: Proc = updown_proc;
    let answers = low_and_high("msctls_updown32", 0x5000_0000, (16, 24), |ctx, m, updown, base| {
        let mut out = Vec::new();
        send(ctx, m, ud, updown, UDM_SETRANGE32, (-5i32) as u32 as u64, 50);
        let (min, max) = (structure(m, base, 4, &[(0, 0xEE, 4)]), structure(m, base + 8, 4, &[(0, 0xEE, 4)]));
        send(ctx, m, ud, updown, UDM_GETRANGE32, min, max);
        out.extend([ints(m, min, 1)[0], ints(m, max, 1)[0]].map(i64::from));
        send(ctx, m, ud, updown, UDM_SETPOS32, 0, 7);
        let err = structure(m, base + 0x10, 4, &[(0, 0xEE, 4)]);
        out.push(i64::from(send(ctx, m, ud, updown, UDM_GETPOS32, 0, err)));
        out.push(i64::from(ints(m, err, 1)[0]));
        let accel = structure(m, base + 0x20, 16, &[(0, 1, 4), (4, 1, 4), (8, 3, 4), (12, 5, 4)]);
        out.push(i64::from(send(ctx, m, ud, updown, UDM_SETACCEL, 2, accel)));
        let back = structure(m, base + 0x40, 16, &[]);
        out.push(i64::from(send(ctx, m, ud, updown, UDM_GETACCEL, 2, back)));
        out.extend(ints(m, back, 4).into_iter().map(i64::from));
        out
    });
    // (UDM_GETPOS32's error TRUE: no buddy to read the value from.)
    assert_eq!(answers, [-5, 50, 7, 1, 1, 2, 1, 1, 3, 5]);
}
