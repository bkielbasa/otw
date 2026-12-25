//! A 64-bit program's month calendar (#2028): the SYSTEMTIMEs, ranges,
//! RECTs, MCHITTESTINFO and MCGRIDINFO (and its pszName buffer) it
//! passes in lParam are read and written where the program has them,
//! above 4 GiB as below; nothing lands in the low 64 KiB.
//!
//! x64 layouts relied on: SYSTEMTIME (wYear 0, wMonth 2, wDay 6; 16
//! bytes), MCHITTESTINFO and MCGRIDINFO as `MCHITTESTINFO` and
//! `MCGRIDINFO` lay them out (MCGRIDINFO's pszName at 80, cchName 88).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::commctrl::bars_high_tests::{ints, low_and_high, send, structure, Proc};
use crate::win32::nt6::testing::High;

fn date(m: &mut High, at: u64, (year, month, day): (u64, u64, u64)) -> u64 {
    structure(m, at, 16, &[(0, year, 2), (2, month, 2), (6, day, 2)])
}

/// wYear, wMonth and wDay of the SYSTEMTIME at `at`.
fn ymd(m: &mut High, at: u64) -> [i64; 3] {
    let b = m.read_bytes_at(at, 8).unwrap();
    let w = |i: usize| i64::from(u16::from_le_bytes([b[i], b[i + 1]]));
    [w(0), w(2), w(6)]
}

#[test]
fn a_calendars_dates_ranges_rectangles_and_grid_above_4_gib_are_whole() {
    let mc: Proc = month_cal_proc;
    let answers = low_and_high("SysMonthCal32", 0x5000_0000, (240, 180), |ctx, m, cal, base| {
        let mut out = Vec::new();
        // MCM_SETTODAY, MCM_SETCURSEL, then back.
        date(m, base, (2024, 5, 15));
        out.push(i64::from(send(ctx, m, mc, cal, MCM_SETTODAY, 0, base)));
        date(m, base + 0x20, (2024, 5, 10));
        out.push(i64::from(send(ctx, m, mc, cal, MCM_SETCURSEL, 0, base + 0x20)));
        let got = structure(m, base + 0x40, 16, &[]);
        out.push(i64::from(send(ctx, m, mc, cal, MCM_GETCURSEL, 0, got)));
        out.extend(ymd(m, got));
        let today = structure(m, base + 0x60, 16, &[]);
        out.push(i64::from(send(ctx, m, mc, cal, MCM_GETTODAY, 0, today)));
        out.extend(ymd(m, today));
        // MCM_SETRANGE(GDTR_MIN | GDTR_MAX), MCM_GETRANGE.
        date(m, base + 0x80, (2020, 1, 1));
        date(m, base + 0x90, (2030, 12, 31));
        out.push(i64::from(send(ctx, m, mc, cal, MCM_SETRANGE, u64::from(GDTR_MIN | GDTR_MAX), base + 0x80)));
        let range = structure(m, base + 0xC0, 32, &[]);
        out.push(i64::from(send(ctx, m, mc, cal, MCM_GETRANGE, 0, range)));
        out.extend(ymd(m, range));
        out.extend(ymd(m, range + 16));
        // MCM_GETMINREQRECT, MCM_SIZERECTTOMIN.
        let rect = structure(m, base + 0x100, 16, &[]);
        out.push(i64::from(send(ctx, m, mc, cal, MCM_GETMINREQRECT, 0, rect)));
        out.extend(ints(m, rect, 4).into_iter().map(i64::from));
        let to = structure(m, base + 0x120, 16, &[(8, 500, 4), (12, 400, 4)]);
        send(ctx, m, mc, cal, MCM_SIZERECTTOMIN, 0, to);
        out.extend(ints(m, to, 4).into_iter().map(i64::from));
        // MCM_GETCALENDARGRIDINFO of the cell at row 1, column 2: its
        // dates, rectangle and name, the name into a buffer up there.
        let info = base + 0x200;
        let size = u64::from(MCGRIDINFO.size(true));
        structure(m, info, size as usize, &[(0, size, 4), (4, u64::from(MCGIP_CALENDARCELL), 4), (8, u64::from(MCGIF_DATE | MCGIF_RECT | MCGIF_NAME), 4), (16, 1, 4), (20, 2, 4)]);
        let view = View::new_at(m, &MCGRIDINFO, info);
        let name = structure(m, base + 0x300, 32, &[]);
        view.set_wide(m, 10, name);
        view.set(m, 11, 16);
        out.push(i64::from(send(ctx, m, mc, cal, MCM_GETCALENDARGRIDINFO, 0, info)));
        out.extend(ymd(m, view.at_whole(7)));
        let cell = ints(m, view.at_whole(9), 4);
        out.extend(cell.iter().map(|&v| i64::from(v)));
        out.extend(crate::win32::unicode::read_wstr_at(m, name).into_iter().map(i64::from));
        // MCM_HITTEST in that cell's middle: the same day.
        let (x, y) = ((cell[0] + cell[2]) / 2, (cell[1] + cell[3]) / 2);
        let hit = base + 0x400;
        structure(m, hit, MCHITTESTINFO.size(true) as usize, &[(0, u64::from(MCHITTESTINFO.size(true)), 4), (4, x as u64, 4), (8, y as u64, 4)]);
        out.push(i64::from(send(ctx, m, mc, cal, MCM_HITTEST, 0, hit)));
        let view = View::new_at(m, &MCHITTESTINFO, hit);
        out.extend(ymd(m, view.at_whole(3)));
        out
    });
    // (SETTODAY, SETCURSEL, GETCURSEL and the day, GETTODAY and the day.)
    assert_eq!(answers[2..6], [1, 2024, 5, 10], "MCM_GETCURSEL");
    assert_eq!(answers[7..10], [2024, 5, 15], "MCM_GETTODAY");
    assert_eq!(answers[11..18], [i64::from(GDTR_MIN | GDTR_MAX), 2020, 1, 1, 2030, 12, 31], "MCM_GETRANGE");
    assert_eq!(answers[18], 1, "MCM_GETMINREQRECT");
    assert!(answers[21] > 0 && answers[22] > 0, "a size: {:?}", &answers[18..23]);
    let grid = &answers[27..];
    assert_eq!(grid[0], 1, "MCM_GETCALENDARGRIDINFO");
    let day = grid[3];
    assert!((1..=31).contains(&day));
    assert_eq!(grid[8..8 + day.to_string().len()], day.to_string().bytes().map(i64::from).collect::<Vec<_>>()[..], "the cell's name, its day");
    assert_ne!(answers[answers.len() - 4] as u32 & MCHT_CALENDAR, 0, "MCM_HITTEST: on the calendar, {answers:?}");
    assert_eq!(answers[answers.len() - 3..], grid[1..4], "MCM_HITTEST: the cell's day");
}
