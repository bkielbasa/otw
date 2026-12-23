//! Halves where both scales are alike, and the System font's widths
//! (#1487, #1488): `testdata/half1487-windows.txt` is what
//! scripts/windows-oracle/ext1454.c round 1487 printed on Windows Server
//! 2025 and 2022, 64- and 32-bit alike (run 51212136297; its Arial lines
//! left out, OTW has no Arial).
//!
//! - `tm1487` lines: DejaVu Serif and DejaVu Sans at device ems and cells
//!   of 1 to 24 pixels, MS Sans Serif and Courier at cells of 8 to 20 and
//!   the stock System font where a logical unit is V/W of a pixel both
//!   ways (`aniso`), along the page only (`along`) and under a world
//!   transform of (float)V / W (`world`), for V/W of 1/10, 1/5, 1/3, 2/3,
//!   3/10, 7/10, 1/7, 4/7, 2/5, 2/7, 6/7, 4/9 and 1/100: TEXTMETRIC, the
//!   extent of "X" and GetCharWidth32 of 'X'.
//! - `x1488` lines: the stock System font and MS Sans Serif -13 where a
//!   unit is VX/WX of a pixel along the page and VY/WY up it: the extents
//!   of one to six "X"s, GetCharWidth32, GetCharWidthFloat, GetCharABCWidths
//!   and TEXTMETRIC's average and greatest width.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS_1487: &str = include_str!("testdata/half1487-windows.txt");

/// A `tm1487` case's DC: the mapping, or the world transform.
fn set_up_1487(ctx: &ApiContext, memory: &mut Reads, case: &str) -> u32 {
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    let (kind, ratio) = case.split_at(case.find(|c: char| c.is_ascii_digit()).unwrap());
    let (v, w) = ratio.split_once('/').unwrap();
    let (v, w): (i32, i32) = (v.parse().unwrap(), w.parse().unwrap());
    match kind {
        "world" => {
            gdi(ctx, memory, "SetGraphicsMode", &[hdc, 2]);
            let s = v as f32 / w as f32;
            let xform: Vec<u8> = [s, 0.0, 0.0, s, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
            memory.write_bytes(0x600, &xform);
            gdi(ctx, memory, "SetWorldTransform", &[hdc, 0x600]);
        }
        _ => {
            let up = if kind == "aniso" { (w, v) } else { (1, 1) };
            gdi(ctx, memory, "SetMapMode", &[hdc, MM_ANISOTROPIC]);
            gdi(ctx, memory, "SetWindowExtEx", &[hdc, w as u32, up.0 as u32, 0]);
            gdi(ctx, memory, "SetViewportExtEx", &[hdc, v as u32, up.1 as u32, 0]);
        }
    }
    hdc
}

/// OTW's TEXTMETRIC (seven values), "X"'s extent and 'X''s width.
fn ours_1487(ctx: &ApiContext, memory: &mut Reads, hdc: u32, face: &str, height: i32) -> Vec<i32> {
    if face == "System" {
        let stock = gdi(ctx, memory, "GetStockObject", &[13]);
        gdi(ctx, memory, "SelectObject", &[hdc, stock]);
    } else {
        select_font(ctx, memory, hdc, face, 400, height, 0);
    }
    gdi(ctx, memory, "GetTextMetricsW", &[hdc, 0x900]);
    let mut got = ints(memory, 0x900, 7);
    memory.write_bytes(0x1000, &[b'X', 0]);
    gdi(ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x1000, 1, 0xA00]);
    got.extend(ints(memory, 0xA00, 2));
    gdi(ctx, memory, "GetCharWidth32W", &[hdc, 'X' as u32, 'X' as u32, 0xA10]);
    got.extend(ints(memory, 0xA10, 1));
    got
}

/// Round 1487's lines where OTW is not Windows: per face's kind (the two
/// TrueType faces, the raster faces, the System font) and per value
/// (TEXTMETRIC's seven, the extent's two, the width), how many lines.
fn differences_1487() -> [[usize; 10]; 3] {
    let mut out = [[0usize; 10]; 3];
    for line in WINDOWS_1487.lines().filter(|l| l.starts_with("tm1487 ")) {
        let (head, tail) = line.split_once(": ").unwrap();
        let words: Vec<&str> = head.split(' ').collect();
        let case = words[1];
        let height: i32 = words[words.len() - 1].parse().unwrap();
        let face = words[2..words.len() - 1].join(" ");
        let windows: Vec<i32> = tail.split(' ').filter_map(|w| w.parse().ok()).collect();
        let (ctx, mut memory) = setup();
        let hdc = set_up_1487(&ctx, &mut memory, case);
        let got = ours_1487(&ctx, &mut memory, hdc, &face, height);
        let kind = match face.as_str() {
            "DejaVu Serif" | "DejaVu Sans" => 0,
            "System" => 2,
            _ => 1,
        };
        for (k, (a, b)) in got.iter().zip(&windows).enumerate() {
            if a != b {
                out[kind][k] += 1;
            }
        }
        if got != windows && std::env::var_os("OTW_SHOW_1487").is_some() {
            eprintln!("{case} {face} {height}: ours {got:?} windows {windows:?}");
        }
    }
    out
}

/// The TrueType faces' TEXTMETRIC is Windows' but in four lines: their
/// design measures (the em the internal leading is the cell less, the
/// average and greatest width) go back by DPtoLP's inverse even where the
/// scales are alike, their cell and ascent by the reciprocal there
/// (DejaVu Serif's box of 23 pixels at two thirds is 34, not 35; 46 at
/// 4/7 is 81, not 80; before, 24 internal leadings and 50 greatest
/// widths were off). Left (#1487): a cell of 2400 where a unit is a
/// hundredth of a pixel, whose em of 20.625 pixels Windows takes to 2062
/// (internal leading 338) where the inverse, 100, gives 2063. The raster
/// faces' lines are off as much before as after (MS Sans Serif's
/// strikes at these scales, not the rounding; Courier's fewer since its
/// strikes are Windows', #1455); the System font's are Windows'.
#[test]
fn round_1487_is_windows_but_in_these_lines() {
    let lines = WINDOWS_1487.lines().filter(|l| l.starts_with("tm1487 ")).count();
    assert_eq!(lines, 13 * 3 * (2 * 48 + 2 * 5 + 1));
    let expected = [[0, 0, 0, 4, 0, 0, 0, 0, 0, 0], [73, 48, 69, 157, 10, 72, 134, 45, 73, 45], [0; 10]];
    assert_eq!(differences_1487(), expected);
}

/// A `x1488` line: the DC's extents, the face, Windows' extents of one to
/// six "X"s and GetCharWidth32 of 'X'.
fn x1488_lines() -> Vec<((i32, i32, i32, i32), String, Vec<i32>, i32)> {
    WINDOWS_1487
        .lines()
        .filter_map(|l| l.strip_prefix("x1488 "))
        .map(|l| {
            let (head, tail) = l.split_once(": ").unwrap();
            let h: Vec<&str> = head.split(' ').collect();
            let n = |i: usize| -> i32 { h[i].parse().unwrap() };
            let t: Vec<&str> = tail.split(' ').collect();
            let ext = t[1..7].iter().map(|w| w.parse().unwrap()).collect();
            ((n(0), n(1), n(2), n(3)), h[4].to_string(), ext, t[8].parse().unwrap())
        })
        .collect()
}

/// The extents of one to six "X"s and the width of 'X' are Windows' for
/// MS Sans Serif in all 600 lines (by the reciprocal of the scale along
/// the page), for the System font in all but 21 (by TEXTMETRIC's
/// arithmetic: each scale the other over the determinant, the reciprocal
/// where they are alike; its GetCharWidthFloat of 9 pixels at 2/3 along
/// and 1/3 up the page is 13.499999 units, 13.5 at 2/3 by 2/3; before,
/// 40 extents and 8 widths were off). Left (#1488): where a unit is 7/10,
/// 7/18, 7/30, 7/36, 3/10 or 10/36 of a pixel along the page Windows
/// takes the System font's exact halves down (one "X" at 18/7 is 3, its
/// width 4, its float 3.5; three are 10) where the single precision
/// arithmetic gives the half or more.
#[test]
fn round_1488_is_windows_but_in_these_lines() {
    let lines = x1488_lines();
    assert_eq!(lines.len(), 1200);
    let mut wrong = [[0usize; 2]; 2];
    for ((wx, vx, wy, vy), face, ext, cw) in &lines {
        let (ctx, mut memory) = setup();
        let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        gdi(&ctx, &mut memory, "SetMapMode", &[hdc, MM_ANISOTROPIC]);
        gdi(&ctx, &mut memory, "SetWindowExtEx", &[hdc, *wx as u32, *wy as u32, 0]);
        gdi(&ctx, &mut memory, "SetViewportExtEx", &[hdc, *vx as u32, *vy as u32, 0]);
        let kind = usize::from(face == "mssans13");
        if kind == 0 {
            let stock = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
            gdi(&ctx, &mut memory, "SelectObject", &[hdc, stock]);
        } else {
            select_font(&ctx, &mut memory, hdc, "MS Sans Serif", 400, -13, 0);
        }
        memory.write_bytes(0x1000, b"XXXXXX\0");
        let got: Vec<i32> = (1..=6)
            .map(|n| {
                gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[hdc, 0x1000, n, 0xA00]);
                ints(&mut memory, 0xA00, 1)[0]
            })
            .collect();
        gdi(&ctx, &mut memory, "GetCharWidth32W", &[hdc, 'X' as u32, 'X' as u32, 0xA10]);
        let got_cw = ints(&mut memory, 0xA10, 1)[0];
        if got != *ext {
            wrong[kind][0] += 1;
        }
        if got_cw != *cw {
            wrong[kind][1] += 1;
        }
        if (got != *ext || got_cw != *cw) && std::env::var_os("OTW_SHOW_1488").is_some() {
            eprintln!("{wx} {vx} {wy} {vy} {face}: ours {got:?} {got_cw} windows {ext:?} {cw}");
        }
    }
    assert_eq!(wrong, [[21, 0], [0, 0]]);
}
