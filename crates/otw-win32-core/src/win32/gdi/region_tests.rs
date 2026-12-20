//! Tests of FrameRgn, round and elliptic regions, GetRegionData and ExtCreateRegion.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{RED, Reads, WHITE, colour_dc, gdi, row, setup, words};

#[test]
fn frame_rgn_fills_the_band_width_by_height_inside_the_region() {
    let (ctx, mut memory) = setup();
    let dst = colour_dc(&ctx, &mut memory, 9, 7, WHITE);
    let rgn = gdi(&ctx, &mut memory, "CreateRectRgn", &[1, 1, 8, 6]);
    let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[RED]);
    assert_eq!(gdi(&ctx, &mut memory, "FrameRgn", &[dst, rgn, brush, 2, 1]), 1);
    let (r, w) = (RED, WHITE);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 9), [w; 9]);
    assert_eq!(row(&ctx, &mut memory, dst, 1, 9), [w, r, r, r, r, r, r, r, w]);
    assert_eq!(row(&ctx, &mut memory, dst, 3, 9), [w, r, r, w, w, w, r, r, w]);
    assert_eq!(row(&ctx, &mut memory, dst, 5, 9), [w, r, r, r, r, r, r, r, w]);
    assert_eq!(row(&ctx, &mut memory, dst, 6, 9), [w; 9]);
}

#[test]
fn round_and_elliptic_regions_leave_out_the_right_column_and_bottom_row() {
    let (ctx, mut memory) = setup();
    let bounds = |memory: &mut Reads, rgn: u32| {
        gdi(&ctx, memory, "GetRgnBox", &[rgn, 0x2000]);
        let b = memory.read_bytes(0x2000, 16).unwrap();
        [0, 4, 8, 12].map(|i| i32::from_le_bytes(b[i..i + 4].try_into().unwrap()))
    };
    let ellipse = gdi(&ctx, &mut memory, "CreateEllipticRgn", &[0, 0, 10, 10]);
    assert_eq!(bounds(&mut memory, ellipse), [0, 0, 9, 9]);
    let inside = |memory: &mut Reads, rgn: u32, x: u32, y: u32| gdi(&ctx, memory, "PtInRegion", &[rgn, x, y]);
    assert_eq!(inside(&mut memory, ellipse, 4, 4), 1);
    assert_eq!(inside(&mut memory, ellipse, 0, 0), 0, "a corner");
    assert_eq!(inside(&mut memory, ellipse, 3, 0), 1, "the top");
    let indirect = {
        let rect: Vec<u8> = [0i32, 0, 10, 10].iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x2100, &rect);
        gdi(&ctx, &mut memory, "CreateEllipticRgnIndirect", &[0x2100])
    };
    assert_eq!(bounds(&mut memory, indirect), [0, 0, 9, 9]);
    let round = gdi(&ctx, &mut memory, "CreateRoundRectRgn", &[0, 0, 20, 12, 8, 6]);
    assert_eq!(bounds(&mut memory, round), [0, 0, 19, 11]);
    assert_eq!(inside(&mut memory, round, 0, 0), 0, "a rounded corner");
    assert_eq!(inside(&mut memory, round, 0, 5), 1, "the straight side");
    // Corners under 2: a rectangle, one smaller than CreateRectRgn's.
    let square = gdi(&ctx, &mut memory, "CreateRoundRectRgn", &[0, 0, 10, 10, 1, 1]);
    assert_eq!(bounds(&mut memory, square), [0, 0, 9, 9]);
    assert_eq!(inside(&mut memory, square, 0, 0), 1);
    // RectInRegion: any part of the rectangle in the region (WPF, #58).
    let overlaps = |memory: &mut Reads, rgn: u32, rect: [i32; 4]| {
        let bytes: Vec<u8> = rect.iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x2200, &bytes);
        gdi(&ctx, memory, "RectInRegion", &[rgn, 0x2200])
    };
    assert_eq!(overlaps(&mut memory, square, [5, 5, 30, 30]), 1);
    assert_eq!(overlaps(&mut memory, square, [12, 0, 30, 30]), 0);
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[dc, 1]), 0, "the old layout: left to right");
    assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[0x10, 1]), u32::MAX, "no DC: GDI_ERROR (#805)");
    assert_eq!(gdi(&ctx, &mut memory, "GdiEntry13", &[]), 1, "the display mode's uniqueness");
}

/// A region of two overlapping squares, (0, 0)-(10, 10) and (5, 5)-(15, 15).
fn two_squares(ctx: &ApiContext, memory: &mut Reads) -> u32 {
    let a = gdi(ctx, memory, "CreateRectRgn", &[5, 5, 15, 15]);
    let b = gdi(ctx, memory, "CreateRectRgn", &[0, 0, 10, 10]);
    assert_eq!(gdi(ctx, memory, "CombineRgn", &[a, a, b, 2]), 3, "COMPLEXREGION");
    a
}

#[test]
fn get_region_data_writes_the_header_and_the_rectangles_in_bands() {
    let (ctx, mut memory) = setup();
    let rgn = two_squares(&ctx, &mut memory);
    // No buffer: the size it needs; too small: 0; else the size given.
    assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[rgn, 0, 0]), 32 + 3 * 16);
    assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[rgn, 79, 0x4000]), 0);
    assert_eq!(words(&mut memory, 0x4000, 1), [0], "nothing written");
    assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[rgn, 100, 0x4000]), 100);
    #[rustfmt::skip]
    let want = [
        32, 1, 3, 48,   // dwSize, RDH_RECTANGLES, nCount, nRgnSize
        0, 0, 15, 15,   // rcBound
        0, 0, 10, 5,
        0, 5, 15, 10,
        5, 10, 15, 15,
    ];
    assert_eq!(words(&mut memory, 0x4000, 20), want);
    // Two halves of a rectangle are one rectangle, a simple region.
    let left = gdi(&ctx, &mut memory, "CreateRectRgn", &[0, 0, 5, 10]);
    let right = gdi(&ctx, &mut memory, "CreateRectRgn", &[5, 0, 10, 10]);
    assert_eq!(gdi(&ctx, &mut memory, "CombineRgn", &[left, left, right, 2]), 2, "SIMPLEREGION");
    assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[left, 0, 0]), 48);
    // An empty region: the header alone, its box empty.
    let empty = gdi(&ctx, &mut memory, "CreateRectRgn", &[0, 0, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[empty, 32, 0x5000]), 32);
    assert_eq!(words(&mut memory, 0x5000, 8), [32, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[0x1234, 0, 0]), 0, "not a region");
}

/// Write an RGNDATA of `rects` with header dwSize `size`, at `at`.
fn rgndata(memory: &mut Reads, at: u32, size: u32, rects: &[[i32; 4]]) {
    let mut data: Vec<u32> = vec![size, 1, rects.len() as u32, 16 * rects.len() as u32, 0, 0, 0, 0];
    data.extend(rects.iter().flatten().map(|v| *v as u32));
    let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(at, &bytes);
}

fn rgn_box(ctx: &ApiContext, memory: &mut Reads, rgn: u32) -> [u32; 4] {
    gdi(ctx, memory, "GetRgnBox", &[rgn, 0x7000]);
    words(memory, 0x7000, 4).try_into().unwrap()
}

#[test]
fn ext_create_region_builds_the_region_of_region_data() {
    let (ctx, mut memory) = setup();
    // Back from GetRegionData: the same rectangles.
    let rgn = two_squares(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "GetRegionData", &[rgn, 80, 0x4000]);
    let copy = gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 80, 0x4000]);
    assert_ne!(copy, 0);
    gdi(&ctx, &mut memory, "GetRegionData", &[copy, 80, 0x5000]);
    assert_eq!(words(&mut memory, 0x5000, 20), words(&mut memory, 0x4000, 20));
    // Out of order, overlapping and empty rectangles: their union.
    rgndata(&mut memory, 0x6000, 32, &[[5, 0, 10, 10], [0, 0, 5, 10], [3, 3, 3, 9], [8, 8, 2, 2]]);
    let joined = gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 96, 0x6000]);
    assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[joined, 0, 0]), 48, "one rectangle");
    assert_eq!(rgn_box(&ctx, &mut memory, joined), [0, 0, 10, 10]);
    // Wine's test of Windows: half as wide, moved by (20, 40).
    rgndata(&mut memory, 0x6000, 32, &[[0, 0, 10, 10]]);
    let xform: Vec<u8> = [0.5f32, 0.0, 0.0, 1.0, 20.0, 40.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(0x6800, &xform);
    let moved = gdi(&ctx, &mut memory, "ExtCreateRegion", &[0x6800, 48, 0x6000]);
    assert_eq!(rgn_box(&ctx, &mut memory, moved), [20, 40, 25, 50]);
    assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[moved, 0, 0]), 48);
    // nCount is not checked against the size, only the header's.
    assert_ne!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 47, 0x6000]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 31, 0x6000]), 0);
    // No data, or a header's dwSize under 32: no region.
    assert_eq!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 48, 0]), 0);
    rgndata(&mut memory, 0x6000, 31, &[[0, 0, 10, 10]]);
    assert_eq!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 48, 0x6000]), 0);
    rgndata(&mut memory, 0x6000, 0, &[[0, 0, 10, 10]]);
    assert_eq!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 48, 0x6000]), 0);
}

#[test]
fn round_and_elliptic_regions_start_where_windows_starts_them() {
    let (ctx, mut memory) = setup();
    let ellipse = gdi(&ctx, &mut memory, "CreateEllipticRgn", &[0, 0, 10, 10]);
    let top: Vec<u32> = (0..4).map(|x| gdi(&ctx, &mut memory, "PtInRegion", &[ellipse, x, 0])).collect();
    assert_eq!(top, [0, 0, 0, 1], "the ellipse's top row starts at x 3");
    let round = gdi(&ctx, &mut memory, "CreateRoundRectRgn", &[0, 0, 20, 12, 8, 6]);
    let top: Vec<u32> = (0..3).map(|x| gdi(&ctx, &mut memory, "PtInRegion", &[round, x, 0])).collect();
    assert_eq!(top, [0, 0, 1], "the rounded corner's top row starts at x 2");
}
