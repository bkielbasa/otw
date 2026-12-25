//! A 64-bit program's date and time picker (#2028): the SYSTEMTIMEs,
//! the range, the picture, the SIZE and the DATETIMEPICKERINFO it passes
//! in lParam are read and written where the program has them, above 4 GiB
//! as below; nothing lands in the low 64 KiB.
//!
//! x64 layouts relied on: SYSTEMTIME (wYear 0, wMonth 2, wDay 6, wHour
//! 8, wMinute 10, wSecond 12; 16 bytes), DATETIMEPICKERINFO as
//! `DATETIMEPICKERINFO` lays it out (rcCheck 4, stateCheck 20, rcButton
//! 24, stateButton 40, the windows from 48; 72 bytes).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::commctrl::bars_high_tests::{ints, low_and_high, send, structure, Proc};
use crate::win32::nt6::testing::High;

/// The first six WORDs and wDay of the SYSTEMTIME at `at`: year, month,
/// day, hour, minute, second.
fn time(m: &mut High, at: u64) -> Vec<i64> {
    let b = m.read_bytes_at(at, 14).unwrap();
    let w = |i: usize| i64::from(u16::from_le_bytes([b[i], b[i + 1]]));
    vec![w(0), w(2), w(6), w(8), w(10), w(12)]
}

fn put(m: &mut High, at: u64, t: [u64; 6]) -> u64 {
    structure(m, at, 16, &[(0, t[0], 2), (2, t[1], 2), (6, t[2], 2), (8, t[3], 2), (10, t[4], 2), (12, t[5], 2)])
}

#[test]
fn a_pickers_times_range_picture_and_parts_above_4_gib_are_whole() {
    let dt: Proc = date_time_proc;
    let answers = low_and_high("SysDateTimePick32", 0x5000_0000, (200, 24), |ctx, m, picker, base| {
        let mut out = Vec::new();
        // DTM_SETSYSTEMTIME(GDT_VALID), DTM_GETSYSTEMTIME.
        put(m, base, [2023, 3, 4, 5, 6, 7]);
        out.push(i64::from(send(ctx, m, dt, picker, DTM_SETSYSTEMTIME, u64::from(GDT_VALID), base)));
        let got = structure(m, base + 0x20, 16, &[]);
        out.push(i64::from(send(ctx, m, dt, picker, DTM_GETSYSTEMTIME, 0, got)));
        out.extend(time(m, got));
        // DTM_SETRANGE(GDTR_MIN | GDTR_MAX), DTM_GETRANGE.
        put(m, base + 0x40, [2000, 1, 1, 0, 0, 0]);
        put(m, base + 0x50, [2099, 12, 31, 23, 59, 59]);
        out.push(i64::from(send(ctx, m, dt, picker, DTM_SETRANGE, 3, base + 0x40)));
        let range = structure(m, base + 0x80, 32, &[]);
        out.push(i64::from(send(ctx, m, dt, picker, DTM_GETRANGE, 0, range)));
        out.extend(time(m, range));
        out.extend(time(m, range + 16));
        // DTM_SETFORMATW: a picture up there; DTM_GETIDEALSIZE for it.
        let picture: Vec<u8> = "yyyy'-'MM".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes_at(base + 0x100, &picture).unwrap();
        out.push(i64::from(send(ctx, m, dt, picker, DTM_SETFORMATW, 0, base + 0x100)));
        let size = structure(m, base + 0x140, 8, &[]);
        out.push(i64::from(send(ctx, m, dt, picker, DTM_GETIDEALSIZE, 0, size)));
        out.extend(ints(m, size, 2).into_iter().map(i64::from));
        // DTM_GETDATETIMEPICKERINFO: its rectangles and states.
        let info = base + 0x180;
        let bytes = DATETIMEPICKERINFO.size(true);
        structure(m, info, bytes as usize, &[(0, u64::from(bytes), 4)]);
        send(ctx, m, dt, picker, DTM_GETDATETIMEPICKERINFO, 0, info);
        let view = View::new_at(m, &DATETIMEPICKERINFO, info);
        for i in [1, 3] {
            out.extend(ints(m, view.at_whole(i), 4).into_iter().map(i64::from));
        }
        out.push(i64::from(view.get32(m, 2)));
        out.push(i64::from(view.get32(m, 4)));
        out
    });
    assert_eq!(answers[..8], [1, i64::from(GDT_VALID), 2023, 3, 4, 5, 6, 7], "DTM_SETSYSTEMTIME, DTM_GETSYSTEMTIME");
    assert_eq!(answers[9..22], [3, 2000, 1, 1, 0, 0, 0, 2099, 12, 31, 23, 59, 59], "DTM_GETRANGE");
    assert_eq!(answers[22], 1, "DTM_SETFORMATW");
    assert!(answers[24] > 0 && answers[25] > 0, "DTM_GETIDEALSIZE: {:?}", &answers[23..26]);
    let button = &answers[30..34];
    assert!(button[2] > button[0], "rcButton: {button:?}");
}
