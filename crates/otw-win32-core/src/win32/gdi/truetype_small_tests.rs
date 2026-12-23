//! TrueType fonts of a device pixel or two (#1282):
//! `testdata/hfont1282-windows.txt` is hfont1254.c's round 1282 on
//! Windows Server 2025 (run 51138561804; Server 2022 the same but for
//! GetGlyphOutline's box of 'W' at the 2 pixel em): for the six faces of
//! round 1254, in MM_TEXT at heights of 1 to 5, where a logical unit is a
//! tenth of a pixel (em heights of -1 to -30, cells of 1 to 40, widths at
//! -10, -16 and 16, and at -5 to -9), where it is a hundredth (ems of 1.30
//! to 1.70 pixels, cells of 1.44 to 3, widths at ems of 0.6 to 1), and in
//! MM_HIMETRIC, MM_TWIPS and MM_HIENGLISH with widths, the fields of round
//! 1254's lines.
//!
//! An em under a pixel and a half on the device is the 2 pixel em
//! (`ttfont::small`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS_1282: &str = include_str!("testdata/hfont1282-windows.txt");

/// Round 1282's modes, in its order.
const MODES_1282: [Mode; 6] = [
    mode("text", MM_TEXT, (1, 1), (1, 1), None),
    mode("tenth", MM_ANISOTROPIC, (10, 10), (1, 1), None),
    mode("hundredth", MM_ANISOTROPIC, (100, 100), (1, 1), None),
    mode("himetric", 3, (1, 1), (1, 1), None),
    mode("twips", 6, (1, 1), (1, 1), None),
    mode("hienglish", 5, (1, 1), (1, 1), None),
];

/// (Round 1282's ink lies from device (399, 400) to (442, 406).)
const FRAME_1282: Frame = Frame { width: 120, height: 40, origin: (10, 10) };

#[test]
fn the_measurements_are_all_there() {
    let lines = measured_in(WINDOWS_1282);
    assert_eq!(lines.len(), 6 * 245);
    assert!(lines.iter().all(|l| l.values.iter().zip(FIELDS).all(|(v, (name, n))| v.len() == n || (name == "ink" && (v.is_empty() || v.len() == 5)))));
    assert_eq!(WINDOWS_1282.lines().find(|l| l.starts_with("dpi")), Some("dpi 96 96"));
    assert!(MODES_1282.iter().all(|m| lines.iter().any(|l| l.mode == m.name)));
}

/// OTW's TEXTMETRIC (seven values) and extent of "Hello, World" of a face
/// at a size in one of round 1282's modes, beside Windows'.
fn both(mode: &str, face: &str, weight: i32, height: i32, width: i32) -> ([Vec<i32>; 2], [Vec<i32>; 2]) {
    both_in(WINDOWS_1282, &MODES_1282, mode, face, weight, height, width)
}

#[allow(clippy::too_many_arguments)]
fn both_in(windows: &str, modes: &[Mode], mode: &str, face: &str, weight: i32, height: i32, width: i32) -> ([Vec<i32>; 2], [Vec<i32>; 2]) {
    let (ctx, mut memory) = setup();
    let lines = measured_in(windows);
    let windows = lines.iter().find(|l| l.face == face && l.weight == weight && l.mode == mode && l.height == height && l.width == width).unwrap();
    let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    set_mode(&ctx, &mut memory, hdc, modes.iter().find(|m| m.name == mode).unwrap());
    select_font(&ctx, &mut memory, hdc, face, weight, height, width);
    let got = measure(&ctx, &mut memory, hdc);
    ([got[0].clone(), got[1].clone()], [windows.values[0].clone(), windows.values[1].clone()])
}

/// An em under a pixel and a half is the 2 pixel em, its cell, leading,
/// widths and advances: lfHeight -1, 1 and -2 in MM_TEXT are one font;
/// -14 where a logical unit is a tenth of a pixel is, -15 (1.5 pixels) is
/// not; a cell whose em is 1.46 pixels is (DejaVu Sans' 17 tenths), 1.55
/// is not (18).
#[test]
fn an_em_under_a_pixel_and_a_half_is_the_2_pixel_em() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ours_tm, windows) = both("text", "DejaVu Sans", 400, -1, 0);
    assert_eq!(windows[0], [2, 2, 0, 0, 0, 1, 6]);
    assert_eq!(ours_tm, windows);
    for height in [1, -2, 2] {
        let (ours_tm, windows) = both("text", "DejaVu Sans", 400, height, 0);
        assert_eq!(ours_tm, windows, "MM_TEXT {height}");
    }
    for (height, tm) in [(-14, [20, 20, 0, 0, 0, 10, 56]), (-15, [10, 10, 0, -5, 0, 8, 42]), (17, [20, 20, 0, 0, 0, 10, 56]), (18, [10, 10, 0, -5, 0, 8, 43])] {
        let (ours_tm, windows) = both("tenth", "DejaVu Sans", 400, height, 0);
        assert_eq!(windows[0], tm);
        assert_eq!(ours_tm, windows, "a tenth of a pixel: {height}");
    }
    // A face of another shape: Carlito's 2 pixel em is 3 high.
    let (ours_tm, windows) = both("hundredth", "Carlito", 400, -148, 0);
    assert_eq!(windows[0], [300, 200, 100, 100, 0, 102, 327]);
    assert_eq!(ours_tm, windows);
}

/// The metric modes' explicit heights (hfont1228.c's and hfont1254.c's
/// lines, #1254): DejaVu Sans of -16 in MM_HIMETRIC (0.6 pixels) and
/// MM_TWIPS (1.07) is the 2 pixel em, -7 and cells of 16 and 24 too;
/// MM_HIENGLISH's -40 and 40 (4.2 pixels) are made as asked.
#[test]
fn the_metric_modes_explicit_heights_are_windows() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let lines = measured();
    for (mode, tm, ext) in [("himetric", [53, 53, 0, 0, 0, 27, 149], [370, 53]), ("twips", [30, 30, 0, 0, 0, 15, 84], [210, 30])] {
        let windows = windows_line(&lines, "DejaVu Sans", mode, -16, 0);
        assert_eq!((&windows.values[0][..], &windows.values[1][..]), (&tm[..], &ext[..]), "{mode}");
        for height in [-7, -16, 16, 24] {
            let windows = windows_line(&lines, "DejaVu Sans", mode, height, 0);
            assert_eq!(ours_at(&ctx, &mut memory, mode, "DejaVu Sans", height, 0)[..2], windows.values[..2], "{mode} {height}");
        }
    }
    for height in [-40, 40] {
        let (ours_tm, windows) = both("hienglish", "DejaVu Sans", 400, height, 0);
        assert_eq!(ours_tm, windows, "MM_HIENGLISH {height}");
    }
}

/// A width given grows with the em, its 16.16 scale by the ems' (DejaVu
/// Sans of -16 and 5 in MM_TWIPS: 21 to 40, an average width of 10 twips
/// and a greatest of 53), but where the em asked for has an average width
/// under half a pixel, which leaves it out (MM_HIMETRIC's -16 with 50:
/// the square 2 pixel em; DejaVu Sans leaves it out at an em of 0.95
/// pixels and keeps it at 1, Liberation Sans, wider, keeps it at 0.9).
#[test]
fn a_width_grows_with_the_em_unless_the_average_is_under_half_a_pixel() {
    if !ours("DejaVu Sans") {
        return;
    }
    for (mode, face, height, width) in [("twips", "DejaVu Sans", -16, 5), ("twips", "DejaVu Sans", -16, 50), ("himetric", "DejaVu Sans", -16, 50), ("text", "DejaVu Sans", -1, 1), ("tenth", "DejaVu Sans", -10, 4), ("tenth", "DejaVu Sans", 16, 10), ("hundredth", "DejaVu Sans", -95, 100), ("hundredth", "DejaVu Sans", -100, 100), ("hundredth", "Liberation Sans", -90, 100), ("hundredth", "Liberation Sans", -85, 100)] {
        let (ours_tm, windows) = both(mode, face, 400, height, width);
        assert_eq!(ours_tm[0], windows[0], "{face} {mode} {height} {width}");
    }
    let (_, windows) = both("twips", "DejaVu Sans", 400, -16, 5);
    assert_eq!(windows[0][5..], [10, 53]);
}

/// Round 1282's lines (by mode: MM_TEXT 78, a tenth 732, a hundredth
/// 354, the metric modes 102 each) where OTW is not Windows, by field as
/// `a_truetype_font_on_a_scaled_dc_is_windows_but_in_these_lines` (the ink
/// of DejaVu Sans and Liberation Sans). Widths of about a tenth of a pixel
/// have their own cell since #1440 (the tenth was [15, 18, ..., 211],
/// MM_TWIPS [6, 0, ..., 27], MM_HIENGLISH [10, 11, ..., 23]); their
/// extents' parts, ABC widths, glyph boxes and outline boxes are left
/// (the parts and ABC widths not 0 on Windows where the advances are).
/// Left: values that come to a half
/// logical unit exactly, which Windows takes down where the inverse
/// is under the exact scale (DejaVu Serif's greatest width at the 2 pixel
/// em, 5.75 pixels, is 57 tenths; a cell of 32 tenths, the em of 2.75
/// pixels, leaves an internal leading of 13: a TrueType font's design
/// measures go back by the inverse where the scales are alike too, #1487;
/// the tenth's TEXTMETRIC 65 before); MM_TWIPS has one line fewer since #1441; MM_HIMETRIC's 12 pixels, 317, were the scale's, #1454); MM_TEXT's own
/// differences (ABC widths, glyph boxes, outline metrics, the ink a
/// column narrower at the left, which Windows smooths with ClearType).
#[test]
fn a_small_truetype_font_is_windows_but_in_these_lines() {
    if !ours("DejaVu Sans") {
        return;
    }
    let expected: [(&str, [usize; 9]); 6] = [
        // (#1775: the ink's differing pixels, the last count, fell in
        // every line drawn upright in the default quality, ClearType now
        // as on the runner.)
        ("text", [0, 0, 0, 3, 0, 21, 24, 26, 5]),
        ("tenth", [0, 7, 25, 26, 0, 199, 194, 69, 46]),
        ("hundredth", [0, 0, 0, 4, 0, 64, 59, 0, 9]),
        // (At the screen's extents since #1454: MM_HIMETRIC 27093 to 1024
        // across, so 12 pixels are 317.496, Windows' 317; at 2540 to 96,
        // 317.5 and 318: [0, 0, 50, 3, ...], MM_HIENGLISH [11, 11, 13, 4,
        // ...].)
        ("himetric", [0, 0, 0, 1, 0, 18, 16, 0, 0]),
        ("twips", [0, 0, 8, 2, 0, 35, 35, 0, 8]),
        ("hienglish", [0, 1, 13, 3, 1, 47, 44, 28, 11]),
    ];
    assert_eq!(differences_in(WINDOWS_1282, &MODES_1282, &FRAME_1282), expected);
}

/// `testdata/hfont1440-windows.txt` is hfont1254.c's round 1440 on
/// Windows Server 2025 (run 51237115782; Server 2022 the same but for
/// GetGlyphOutline's box of 'W' at the 2 pixel em): DejaVu Sans,
/// Liberation Sans, Carlito and Selawik where a logical unit is a
/// hundredth of a pixel, at ems of 1, 1.6, 3, 10 and 30 pixels and a cell
/// of 1.6, with widths of 0.05 to 0.40 pixels (#1440).
const WINDOWS_1440: &str = include_str!("testdata/hfont1440-windows.txt");

const MODES_1440: [Mode; 1] = [mode("hundredth", MM_ANISOTROPIC, (100, 100), (1, 1), None)];

/// (The ink of the 30 pixel em lies 41 pixels down from device 400.)
const FRAME_1440: Frame = Frame { width: 60, height: 60, origin: (10, 10) };

/// A width whose 16.16 scale, grown with the em, is 16 or less makes a
/// cell of its own, its Windows ascent and descent in 64ths of a pixel
/// at the em asked for, a 64th of the em more, rounded up: DejaVu Sans of
/// a 30 pixel em 29 and 8 at a width of 0.26 pixels (16.4), its own 28
/// and 7 at 0.27 (17.05); Carlito 30 and 9; the em of a pixel, grown to
/// 2, at 0.13 (8 grown to 16), not at 0.14 (18); a cell of 1.6 pixels at
/// 0.18 (11 grown to 16) and not 0.19; MM_TWIPS' em of 1.0625 pixels 1
/// and 1 (round 1282). The widths are any width's.
#[test]
fn a_width_of_a_quarter_of_a_pixel_makes_a_cell_of_its_own() {
    if !ours("DejaVu Sans") {
        return;
    }
    let cases: [(&str, i32, i32, [i32; 4]); 10] = [
        ("DejaVu Sans", -3000, 26, [3700, 2900, 800, 700]),
        ("DejaVu Sans", -3000, 27, [3500, 2800, 700, 500]),
        ("Carlito", -3000, 26, [3900, 3000, 900, 900]),
        ("Selawik", -3000, 27, [4100, 3300, 800, 1100]),
        ("DejaVu Sans", -1000, 5, [1300, 1000, 300, 300]),
        ("DejaVu Sans", -100, 13, [200, 100, 100, 0]),
        ("DejaVu Sans", -100, 14, [200, 200, 0, 0]),
        ("DejaVu Sans", 160, 18, [300, 200, 100, 100]),
        ("DejaVu Sans", 160, 19, [200, 200, 0, 0]),
        ("Liberation Sans", -160, 29, [300, 200, 100, 141]),
    ];
    for (face, height, width, cell) in cases {
        let (ours_tm, windows) = both_in(WINDOWS_1440, &MODES_1440, "hundredth", face, 400, height, width);
        assert_eq!(windows[0][..4], cell, "{face} {height} {width}");
        assert_eq!(ours_tm, windows, "{face} {height} {width}");
    }
    let (ours_tm, windows) = both("twips", "DejaVu Sans", 400, -16, 1);
    assert_eq!(windows[0][..3], [30, 15, 15]);
    assert_eq!(ours_tm, windows);
}

/// Round 1440's lines where OTW is not Windows, by field as
/// `a_small_truetype_font_is_windows_but_in_these_lines` (864 lines;
/// before #1440 [313, 314, 444, 24, 16, 494, 550, 466, 429]). Left: an
/// advance a pixel off at widths of 0.3 to 0.4 pixels; GetTextExtentExPoint's
/// parts, ABC widths, glyph boxes and outline font boxes at such widths
/// (Windows' parts and ABC widths are not 0 where its advances are, and
/// GetGlyphOutline answers nothing for a cell of its own); the ink a
/// column narrower, as in MM_TEXT.
#[test]
fn round_1440_is_windows_but_in_these_lines() {
    if !ours("DejaVu Sans") {
        return;
    }
    let lines = measured_in(WINDOWS_1440);
    assert_eq!(lines.len(), 4 * 6 * 36);
    let expected: [(&str, [usize; 9]); 1] = [("hundredth", [0, 20, 444, 20, 12, 494, 550, 466, 191])];
    assert_eq!(differences_in(WINDOWS_1440, &MODES_1440, &FRAME_1440), expected);
}
