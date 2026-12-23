//! lpDx where a logical unit is not a whole pixel along the run (#1391):
//! `testdata/cell1391-windows.txt` is scripts/windows-oracle/cell1360.c
//! round 1391 on Windows Server 2025 (run 51151717664; Server 2022 the
//! same): "Hello" with lpDx of {U, U, U, U + K*S, U} (K -1 to 3) and
//! {U, U, U, U, 3U}, TA_LEFT and TA_RIGHT, on MM_LOMETRIC (GM_COMPATIBLE
//! and GM_ADVANCED), MM_LOENGLISH, MM_TWIPS and anisotropic mappings of
//! 3/2, 2/3, 96/254 and those flipping y, for the fonts the main round
//! keeps (`gdi::dx_places`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gdi::{dx_places, DxPlaces};

const WINDOWS_1391: &str = include_str!("testdata/cell1391-windows.txt");

/// Round 1391's modes, lpDx's unit U and step S, and the fonts' logical
/// heights (TrueType, MS Sans Serif).
const DX_MODES: [(CellMode, (i32, i32), (i32, i32)); 10] = [
    // (MM_LOMETRIC, MM_LOENGLISH, MM_TWIPS.)
    (cm("comp+lometric", false, 2, (1, 1), (1, 1), ID), (10, 1), (-16, -11)),
    (cm("adv+lometric", true, 2, (1, 1), (1, 1), ID), (10, 1), (-16, -11)),
    (cm("comp+loenglish", false, 4, (1, 1), (1, 1), ID), (4, 1), (-17, -11)),
    (cm("comp+twips", false, 6, (1, 1), (1, 1), ID), (57, 4), (-240, -165)),
    (cm("comp+x3/2", false, MM_ANISOTROPIC, (2, 2), (3, 3), ID), (3, 1), (-11, -7)),
    (cm("comp+x2/3", false, MM_ANISOTROPIC, (3, 3), (2, 2), ID), (5, 1), (-24, -16)),
    (cm("comp+x96/254", false, MM_ANISOTROPIC, (254, 254), (96, 96), ID), (10, 1), (-16, -11)),
    (cm("comp+x96/-254", false, MM_ANISOTROPIC, (254, 254), (96, -96), ID), (10, 1), (-16, -11)),
    (cm("comp+x3/-2", false, MM_ANISOTROPIC, (2, 2), (3, -3), ID), (3, 1), (-11, -7)),
    (cm("comp+x2/-3", false, MM_ANISOTROPIC, (3, 3), (2, -2), ID), (5, 1), (-24, -16)),
];

/// The lpDx of a line's case ("dxK", "dxb", TA_RIGHT's with an "R"), or
/// none ("L").
fn case_dx(align: &str, (u, s): (i32, i32)) -> Option<Vec<i32>> {
    match align.trim_end_matches('R').strip_prefix("dx")? {
        "b" => Some(vec![u, u, u, u, 3 * u]),
        k => Some(vec![u, u, u, u + k.parse::<i32>().unwrap() * s, u]),
    }
}

/// OTW's line for a round 1391 line's case.
fn ours_dx(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, windows: &CellLine) -> CellLine {
    let (mode, unit, (truetype, raster)) = DX_MODES.iter().find(|m| m.0.name == windows.mode).unwrap();
    let dx = case_dx(&windows.align, *unit);
    let align = if windows.align.ends_with('R') { 2 } else { 0 };
    let height = if windows.font == "mssans" { *raster } else { *truetype };
    let n = utf16(memory, 0x900, "Hello");
    let bytes: Vec<u8> = dx.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(0x9C0, &bytes);
    let draw = |memory: &mut Reads, canvas: &mut Canvas, bk: u32| {
        let dc = cell_dc(ctx, memory, canvas, mode);
        cell_font_at(ctx, memory, dc, &windows.font, Some(height));
        gdi(ctx, memory, "SetTextAlign", &[dc, align]);
        gdi(ctx, memory, "SetBkMode", &[dc, bk]);
        gdi(ctx, memory, "ExtTextOutW", &[dc, 0, 0, 0, 0, 0x900, n, if dx.is_some() { 0x9C0 } else { 0 }]);
        dc
    };
    let dc = draw(memory, canvas, 1);
    let ink = cell_box(canvas, memory, |p| p != GREEN);
    gdi(ctx, memory, "GetTextExtentPoint32W", &[dc, 0x900, n, 0xB00]);
    let ext = ints(memory, 0xB00, 2);
    draw(memory, canvas, 2);
    let cell = cell_box(canvas, memory, |p| p >> 16 != 0);
    CellLine { ext, ink, cell, ..windows.clone() }
}

/// Every line where OTW draws the text as Windows does (its extent and
/// its ink's box Windows') fills Windows' background: TrueType and the
/// raster MS Sans Serif, TA_LEFT and TA_RIGHT, the mappings that flip y
/// (from the fraction) and those that do not (from the rounded start).
/// The lines whose ink differs: ClearType's colour fringe (OTW smooths in
/// grey), and MS Sans Serif where OTW's face is not Windows'.
#[test]
fn lpdx_where_a_unit_is_a_fraction_of_a_pixel_is_placed_as_windows() {
    let dejavu = ours("DejaVu Sans");
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let lines = cells_in(WINDOWS_1391);
    assert_eq!(lines.len(), 650);
    let (mut same_text, mut cells_same, mut wrong) = (0, 0, Vec::new());
    for line in lines.iter().filter(|l| dejavu || l.font == "mssans") {
        let ours = ours_dx(&ctx, &mut memory, &mut canvas, line);
        cells_same += usize::from(ours.cell == line.cell);
        if ours.ext != line.ext || ours.ink != line.ink {
            continue;
        }
        same_text += 1;
        if ours.cell != line.cell {
            wrong.push(format!("{} {} {}: windows {:?}, ours {:?}", line.mode, line.font, line.align, line.cell, ours.cell));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    if dejavu {
        // (MS Sans Serif's 130 lines are left out: OTW's face is not
        // Windows', its ink differs; yet 65 more of all backgrounds are
        // Windows' since its lpDx is placed so: 533 before; all 650 since
        // #1425 and #1454; 442 lines' ink Windows' before ClearType's
        // lines were drawn by subpixels, #1775.)
        assert_eq!((same_text, cells_same), (520, 650));
    }
}

/// The rule (`gdi::dx_places`) on the lines' own numbers: MM_LOMETRIC's
/// 10s (3.78 pixels each, as OTW's 96 to 254), 3 by 2's and 2 by 3's.
#[test]
fn dx_places_are_the_running_sums_in_sixteenths() {
    let lometric = 96.0 / 254.0;
    // TA_LEFT: 0, 3.78, 7.56, 11.34, 15.12 to the pixel; the 'o' at 15
    // for 15.12 counts its box from 16, the end 18.9 from 19.
    let left = dx_places(&[10; 5], lometric, false, true);
    assert_eq!(left, DxPlaces { start: 0, glyphs: vec![0, 4, 8, 11, 15], lifts: vec![0, 0, 0, 1, 1], end: 19 });
    // TA_RIGHT of 9, 10, 10, 10, 10 (49 = 18.52 pixels, 18.5 in
    // sixteenths): flipping, the start at -18.5 is -18, the 'o' at
    // -18.5 + 14.75 = -3.75 is -4 and counts from -18 + 15 = -3.
    let right = dx_places(&[10, 10, 10, 9, 10], lometric, true, true);
    assert_eq!((right.start, right.glyphs[4], right.lifts[4], right.end), (-18, -4, 1, 1));
    // Not flipping, the start is -19 (halves up), the 'o' -19 + 15.
    let right = dx_places(&[10, 10, 10, 9, 10], lometric, true, false);
    assert_eq!((right.start, right.glyphs[4], right.lifts[4], right.end), (-19, -4, 0, 0));
    // 3 by 2: 15 logical are 22.5 pixels, the start -23 not flipping,
    // -22 flipping; 2 by 3: 25 are 16.67, the 'o' 13.33 after a start of
    // -17 (-3.67 from the point is -4), -16.67 + 13.33 = -3.33 (-3)
    // flipping.
    assert_eq!(dx_places(&[3; 5], 1.5, true, false).start, -23);
    assert_eq!(dx_places(&[3; 5], 1.5, true, true).start, -22);
    assert_eq!(dx_places(&[5; 5], 2.0 / 3.0, true, false).glyphs[4], -4);
    assert_eq!(dx_places(&[5; 5], 2.0 / 3.0, true, true).glyphs[4], -3);
    // A whole number of pixels a unit: lpDx's own sums.
    assert_eq!(dx_places(&[5, 4, 2], 2.0, true, false), DxPlaces { start: -22, glyphs: vec![-22, -12, -4], lifts: vec![0; 3], end: 0 });
}
