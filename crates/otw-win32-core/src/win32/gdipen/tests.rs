//! Pens through GDI32 (#303, #304), each pixel worked out by hand from
//! the geometry Windows uses (see the module's comment), and what
//! Wine's dlls/gdi32/tests/pen.c says of the pen objects themselves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WHITE: u32 = 0x00FF_FFFF;
const BLACK: u32 = 0;
const RED: u32 = 0x0000_00FF;
const BLUE: u32 = 0x00FF_0000;
const LOGBRUSH: u32 = 0x4000;
const ENTRIES: u32 = 0x4100;
const POINTS: u32 = 0x5000;
const OUT: u32 = 0x6000;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "GDI32.dll", name, args)
}

fn words(memory: &mut Sparse, va: u32, values: &[u32]) {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(va, &bytes);
}

fn points(memory: &mut Sparse, pts: &[(i32, i32)]) {
    let flat: Vec<u32> = pts.iter().flat_map(|&(x, y)| [x as u32, y as u32]).collect();
    words(memory, POINTS, &flat);
}

/// A 40x40 32-bit DIB section on a memory DC, white.
fn canvas(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    let mut bmi: Vec<u8> = [40u32, 40, (-40i32) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    bmi.extend(1u16.to_le_bytes());
    bmi.extend(32u16.to_le_bytes());
    bmi.extend([0u8; 24]);
    memory.write_bytes(0x00F0_0000, &bmi);
    let bitmap = gdi(ctx, memory, "CreateDIBSection", &[dc, 0x00F0_0000, 0, 0x00F0_0100, 0, 0]);
    gdi(ctx, memory, "SelectObject", &[dc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[dc, 0, 0, 40, 40, 0x00FF_0062]);
    dc
}

fn px(ctx: &ApiContext, memory: &mut Sparse, dc: u32, x: i32, y: i32) -> u32 {
    gdi(ctx, memory, "GetPixel", &[dc, x as u32, y as u32])
}

/// The pixels of row `y` from `x0` to `x1` (inclusive) that are `color`.
fn row(ctx: &ApiContext, memory: &mut Sparse, dc: u32, y: i32, x0: i32, x1: i32, color: u32) -> String {
    (x0..=x1).map(|x| if px(ctx, memory, dc, x, y) == color { '#' } else { '.' }).collect()
}

fn ext_pen(ctx: &ApiContext, memory: &mut Sparse, style: u32, width: u32, brush: [u32; 3], entries: &[u32]) -> u32 {
    words(memory, LOGBRUSH, &brush);
    words(memory, ENTRIES, entries);
    let va = if entries.is_empty() { 0 } else { ENTRIES };
    gdi(ctx, memory, "ExtCreatePen", &[style, width, LOGBRUSH, entries.len() as u32, va])
}

fn line(ctx: &ApiContext, memory: &mut Sparse, dc: u32, from: (i32, i32), to: (i32, i32)) {
    gdi(ctx, memory, "MoveToEx", &[dc, from.0 as u32, from.1 as u32, 0]);
    gdi(ctx, memory, "LineTo", &[dc, to.0 as u32, to.1 as u32]);
}

const FLAT: u32 = PS_GEOMETRIC | PS_ENDCAP_FLAT;

#[test]
fn a_wide_line_is_a_band_its_caps_flat_square_or_round() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    // Width 5 from (10,10) to (20,10): rows 8 to 12 (10 - 5/2 on), x 10
    // to 19 (the end left out, as with any line).
    for (style, expect) in [
        (FLAT, ".........##########......"),
        // Square: half the width (2.5) more at each end, x 7.5 to 22.5;
        // a pixel is in by its top left corner (Windows, #1032).
        (PS_GEOMETRIC | PS_ENDCAP_SQUARE, ".......###############..."),
        // Round: the elliptic region of the pen's size at each end point
        // (x 8 to 12 round 10, 18 to 22 round 20).
        (PS_GEOMETRIC | PS_ENDCAP_ROUND, ".......###############..."),
    ] {
        let dc = canvas(&ctx, &mut m);
        let pen = ext_pen(&ctx, &mut m, style, 5, [0, RED, 0], &[]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        line(&ctx, &mut m, dc, (10, 10), (20, 10));
        assert_eq!(row(&ctx, &mut m, dc, 10, 1, 25, RED), expect, "style {style:#x}");
        for y in [8, 12] {
            assert_eq!(px(&ctx, &mut m, dc, 15, y), RED, "row {y}");
        }
        for y in [7, 13] {
            assert_eq!(px(&ctx, &mut m, dc, 15, y), WHITE, "row {y}");
        }
    }
}

#[test]
fn a_corner_is_mitred_bevelled_or_round_and_the_mitre_has_a_limit() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    points(&mut m, &[(10, 10), (30, 10), (30, 30)]);
    // Width 6: the bands are rows 7..12 (x 10..29) and columns 27..32
    // (y 10..29). The mitre meets at (33, 7): the corner's square,
    // x 29..32 of row 7. A bevel cuts from (29,7) to (33,10): of row 7
    // only x 29.
    for (join, limit, corner) in [
        (PS_JOIN_MITER, None, "####"),
        (PS_JOIN_BEVEL, None, "#..."),
        // The mitre is 3√2 from the corner: over a limit of 1 (a half
        // width), so it is bevelled.
        (PS_JOIN_MITER, Some(1.0f32), "#..."),
    ] {
        let dc = canvas(&ctx, &mut m);
        let pen = ext_pen(&ctx, &mut m, FLAT | join, 6, [0, RED, 0], &[]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        if let Some(limit) = limit {
            assert_eq!(gdi(&ctx, &mut m, "SetMiterLimit", &[dc, limit.to_bits(), OUT]), 1);
            assert_eq!(f32::from_bits(m.read_u32(OUT).unwrap()), 10.0, "the default");
            assert_eq!(gdi(&ctx, &mut m, "GetMiterLimit", &[dc, OUT]), 1);
            assert_eq!(f32::from_bits(m.read_u32(OUT).unwrap()), limit);
        }
        gdi(&ctx, &mut m, "Polyline", &[dc, POINTS, 3]);
        assert_eq!(row(&ctx, &mut m, dc, 7, 29, 32, RED), corner, "join {join:#x} limit {limit:?}");
        assert_eq!(px(&ctx, &mut m, dc, 33, 7), WHITE);
        // Flat caps: the ends stop at the points.
        assert_eq!(row(&ctx, &mut m, dc, 10, 8, 11, RED), "..##");
        assert_eq!(px(&ctx, &mut m, dc, 30, 29), RED);
        assert_eq!(px(&ctx, &mut m, dc, 30, 30), WHITE);
    }
}

#[test]
fn a_wide_pen_covers_each_pixel_once_so_xor_draws_its_overlaps_once() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let dc = canvas(&ctx, &mut m);
    points(&mut m, &[(10, 10), (30, 10), (30, 30)]);
    let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 6, WHITE]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    gdi(&ctx, &mut m, "SetROP2", &[dc, 7]); // R2_XORPEN
    gdi(&ctx, &mut m, "Polyline", &[dc, POINTS, 3]);
    // Under both bands and the round join: white XOR white, once.
    assert_eq!(px(&ctx, &mut m, dc, 29, 11), BLACK);
    assert_eq!(px(&ctx, &mut m, dc, 20, 10), BLACK);
}

#[test]
fn a_rectangle_with_a_wide_pen_has_mitred_corners_unless_round_joined() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    // CreatePen's pen, round-joined in other shapes, mitres a Rectangle's
    // corners (#1196, caps1196); an extended round-joined pen does not.
    for (pen_style, corner) in [(None, RED), (Some(FLAT | PS_JOIN_MITER), RED), (Some(FLAT), WHITE)] {
        let dc = canvas(&ctx, &mut m);
        let pen = match pen_style {
            None => gdi(&ctx, &mut m, "CreatePen", &[0, 5, RED]),
            Some(style) => ext_pen(&ctx, &mut m, style, 5, [0, RED, 0], &[]),
        };
        let brush = gdi(&ctx, &mut m, "CreateSolidBrush", &[BLUE]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, brush]);
        gdi(&ctx, &mut m, "Rectangle", &[dc, 10, 10, 30, 30]);
        // The sides run through (10,10)-(29,29), five wide: x 8..12 and
        // 27..31, y the same.
        assert_eq!(row(&ctx, &mut m, dc, 20, 6, 33, RED), "..#####..............#####..");
        // Inside the pen, the brush.
        assert_eq!(row(&ctx, &mut m, dc, 20, 12, 14, BLUE), ".##");
        assert_eq!(px(&ctx, &mut m, dc, 26, 26), BLUE);
        // The outer corner: a round join's ellipse leaves it out, a
        // mitre fills it.
        assert_eq!(px(&ctx, &mut m, dc, 8, 8), corner);
        assert_eq!(px(&ctx, &mut m, dc, 31, 31), corner);
    }
}

#[test]
fn ps_alternate_lights_every_other_pixel() {
    // Wine's pen.c, test_ps_alternate: an 8x1 monochrome bitmap, a white
    // PS_COSMETIC | PS_ALTERNATE pen, each line from a cleared bitmap.
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let pen = ext_pen(&ctx, &mut m, PS_ALTERNATE, 1, [0, WHITE, 0], &[]);
    assert_ne!(pen, 0);
    let dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    let bmp = gdi(&ctx, &mut m, "CreateBitmap", &[8, 1, 1, 1, 0]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, bmp]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    gdi(&ctx, &mut m, "SetBkMode", &[dc, 1]);
    for (x1, x2, expect) in [(0, 1, 0b1000_0000), (0, 2, 0b1000_0000), (0, 3, 0b1010_0000), (0, 4, 0b1010_0000), (1, 4, 0b0101_0000), (1, 5, 0b0101_0000), (4, 8, 0b0000_1010)] {
        words(&mut m, OUT, &[0]);
        gdi(&ctx, &mut m, "SetBitmapBits", &[bmp, 4, OUT]);
        line(&ctx, &mut m, dc, (x1, 0), (x2, 0));
        gdi(&ctx, &mut m, "GetBitmapBits", &[bmp, 4, OUT]);
        assert_eq!(m.read_u32(OUT).unwrap() & 0xFF, expect, "{x1} to {x2}");
    }
}

#[test]
fn dashes_run_on_round_a_polyline_and_their_gaps_take_the_background_of_an_old_pen() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    // PS_DASH, one pixel: 18 on, 6 off, carried from one line of the
    // polyline to the next. Ten pixels along the top, then down from
    // (10,0): pixels 10 to 17 of the pattern on (y 0..7), 18 to 23 off
    // (y 8..13), on again from y 14.
    points(&mut m, &[(0, 0), (10, 0), (10, 20)]);
    let dc = canvas(&ctx, &mut m);
    gdi(&ctx, &mut m, "PatBlt", &[dc, 0, 0, 40, 40, 0x0000_0042]);
    let pen = gdi(&ctx, &mut m, "CreatePen", &[1, 1, BLUE]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    gdi(&ctx, &mut m, "Polyline", &[dc, POINTS, 3]);
    let column: String = (0..20).map(|y| match px(&ctx, &mut m, dc, 10, y) {
        BLUE => '#',
        WHITE => 'o',
        _ => '.',
    }).collect();
    // OPAQUE (the default): the gaps in the background colour.
    assert_eq!(column, "########oooooo######");
    // TRANSPARENT: the gaps left alone; and an ExtCreatePen pen's gaps
    // are left alone even when OPAQUE.
    for (mode, pen) in [(1, pen), (2, ext_pen(&ctx, &mut m, 1, 1, [0, BLUE, 0], &[]))] {
        let dc = canvas(&ctx, &mut m);
        gdi(&ctx, &mut m, "PatBlt", &[dc, 0, 0, 40, 40, 0x0000_0042]);
        gdi(&ctx, &mut m, "SetBkMode", &[dc, mode]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        gdi(&ctx, &mut m, "Polyline", &[dc, POINTS, 3]);
        assert_eq!(px(&ctx, &mut m, dc, 10, 9), BLACK, "mode {mode}");
        assert_eq!(px(&ctx, &mut m, dc, 10, 7), BLUE);
    }
}

#[test]
fn user_styles_are_three_pixel_units_on_a_cosmetic_pen_and_widths_on_a_geometric_one() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    // Cosmetic {1, 2}: 3 on, 6 off.
    let dc = canvas(&ctx, &mut m);
    let pen = ext_pen(&ctx, &mut m, PS_USERSTYLE, 1, [0, RED, 0], &[1, 2]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    line(&ctx, &mut m, dc, (0, 5), (20, 5));
    assert_eq!(row(&ctx, &mut m, dc, 5, 0, 20, RED), "###......###......##.");
    // A geometric PS_DASH one pixel wide: 3 on, 1 off, each dash two
    // pixels of line and its round caps (#1192), so the last one has the
    // line's end too.
    let dc = canvas(&ctx, &mut m);
    let pen = ext_pen(&ctx, &mut m, PS_GEOMETRIC | 1, 1, [0, RED, 0], &[]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    line(&ctx, &mut m, dc, (0, 5), (10, 5));
    assert_eq!(row(&ctx, &mut m, dc, 5, 0, 10, RED), "###.###.###");
    // Two wide, flat: {3, 1} widths, 6 on and 2 off, each dash a band of
    // rows 4 and 5.
    let dc = canvas(&ctx, &mut m);
    let pen = ext_pen(&ctx, &mut m, FLAT | 1, 2, [0, RED, 0], &[]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    line(&ctx, &mut m, dc, (0, 5), (30, 5));
    for y in [4, 5] {
        assert_eq!(row(&ctx, &mut m, dc, y, 0, 30, RED), "######..######..######..######.");
    }
    assert_eq!(px(&ctx, &mut m, dc, 2, 6), WHITE);
}

#[test]
fn a_pen_paints_with_its_brush() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    // HS_VERTICAL in red: column 7 of every 8, the rest the background.
    let dc = canvas(&ctx, &mut m);
    gdi(&ctx, &mut m, "SetBkColor", &[dc, BLUE]);
    let pen = ext_pen(&ctx, &mut m, FLAT, 4, [2, RED, 1], &[]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    line(&ctx, &mut m, dc, (0, 4), (16, 4));
    for y in 2..6 {
        assert_eq!(px(&ctx, &mut m, dc, 7, y), RED);
        assert_eq!(px(&ctx, &mut m, dc, 6, y), BLUE);
        assert_eq!(px(&ctx, &mut m, dc, 15, y), RED);
    }
    assert_eq!(px(&ctx, &mut m, dc, 7, 6), WHITE);
    // A monochrome pattern: its 0 bits in the text colour, its 1 bits in
    // the background colour, from the brush origin.
    let dc = canvas(&ctx, &mut m);
    // 8x8, the left half 0 and the right half 1 (rows padded to words).
    words(&mut m, OUT, &[0x000F_000F, 0x000F_000F, 0x000F_000F, 0x000F_000F]);
    let bitmap = gdi(&ctx, &mut m, "CreateBitmap", &[8, 8, 1, 1, OUT]);
    let pen = ext_pen(&ctx, &mut m, FLAT, 2, [3, 0, bitmap], &[]);
    assert_ne!(pen, 0);
    gdi(&ctx, &mut m, "SetTextColor", &[dc, RED]);
    gdi(&ctx, &mut m, "SetBkColor", &[dc, BLUE]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    line(&ctx, &mut m, dc, (0, 10), (16, 10));
    assert_eq!(row(&ctx, &mut m, dc, 10, 0, 16, RED), "####....####.....");
    assert_eq!(row(&ctx, &mut m, dc, 10, 0, 16, BLUE), "....####....####.");
}

#[test]
fn dc_brush_and_dc_pen_draw_in_the_dcs_colours() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let dc = canvas(&ctx, &mut m);
    let (brush, pen) = (gdi(&ctx, &mut m, "GetStockObject", &[18]), gdi(&ctx, &mut m, "GetStockObject", &[19]));
    assert_ne!(brush, 0);
    assert_ne!(pen, 0);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[brush]), 2);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[pen]), 1);
    // White and black to start with (Wine's test_emf_DCBrush).
    assert_eq!(gdi(&ctx, &mut m, "GetDCBrushColor", &[dc]), WHITE);
    assert_eq!(gdi(&ctx, &mut m, "GetDCPenColor", &[dc]), BLACK);
    assert_eq!(gdi(&ctx, &mut m, "SetDCBrushColor", &[dc, BLUE]), WHITE);
    assert_eq!(gdi(&ctx, &mut m, "SetDCPenColor", &[dc, RED]), BLACK);
    assert_eq!(gdi(&ctx, &mut m, "GetDCBrushColor", &[dc]), BLUE);
    assert_eq!(gdi(&ctx, &mut m, "SetDCBrushColor", &[0x1234, BLUE]), u32::MAX, "no DC: CLR_INVALID");
    gdi(&ctx, &mut m, "SelectObject", &[dc, brush]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    gdi(&ctx, &mut m, "Rectangle", &[dc, 2, 2, 12, 12]);
    assert_eq!(px(&ctx, &mut m, dc, 2, 2), RED);
    assert_eq!(px(&ctx, &mut m, dc, 5, 5), BLUE);
    // The colour is the DC's when it draws, not when it was selected.
    gdi(&ctx, &mut m, "SetDCBrushColor", &[dc, 0x0000_FF00]);
    gdi(&ctx, &mut m, "Rectangle", &[dc, 2, 2, 12, 12]);
    assert_eq!(px(&ctx, &mut m, dc, 5, 5), 0x0000_FF00);
    // FillRect with DC_BRUSH (USER32) fills in it too.
    words(&mut m, OUT, &[20, 20, 24, 24]);
    gdi(&ctx, &mut m, "SetDCBrushColor", &[dc, RED]);
    call(&ctx, &mut m, "USER32.dll", "FillRect", &[dc, OUT, brush]);
    assert_eq!(px(&ctx, &mut m, dc, 21, 21), RED);
    // SaveDC keeps them.
    gdi(&ctx, &mut m, "SaveDC", &[dc]);
    gdi(&ctx, &mut m, "SetDCBrushColor", &[dc, WHITE]);
    gdi(&ctx, &mut m, "RestoreDC", &[dc, (-1i32) as u32]);
    assert_eq!(gdi(&ctx, &mut m, "GetDCBrushColor", &[dc]), RED);
}

/// EXTLOGPEN on a 32-bit process: style, width, brush style, colour,
/// hatch, the count, the entries.
fn extlogpen(m: &mut Sparse, ctx: &ApiContext, pen: u32) -> (u32, Vec<u32>) {
    let size = gdi(ctx, m, "GetObjectA", &[pen, 0, 0]);
    assert_eq!(gdi(ctx, m, "GetObjectA", &[pen, 200, OUT]), size);
    let all: Vec<u32> = (0..size / 4).map(|i| m.read_u32(OUT + 4 * i).unwrap()).collect();
    (size, all)
}

#[test]
fn get_object_of_an_extended_pen_is_its_extlogpen() {
    // Wine's pen.c: test_logpen, test_brush_pens, test_ps_userstyle.
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let style = [0u32, 2, 0, 4, 5, 0, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 17];
    let pen = ext_pen(&ctx, &mut m, PS_GEOMETRIC | PS_USERSTYLE, 50, [0, 0xFF, 0], &style[..16]);
    assert_ne!(pen, 0);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[pen]), 11, "OBJ_EXTPEN");
    let (size, all) = extlogpen(&mut m, &ctx, pen);
    assert_eq!(size, 24 + 16 * 4);
    assert_eq!(all[..6], [PS_GEOMETRIC | PS_USERSTYLE, 50, 0, 0xFF, 0, 16]);
    assert_eq!(all[6..], style[..16]);
    // A buffer too small gets nothing.
    assert_eq!(gdi(&ctx, &mut m, "GetObjectA", &[pen, 16, OUT]), 0);
    // A cosmetic pen keeps its hatch, though solid.
    let pen = ext_pen(&ctx, &mut m, 2, 1, [0, 0x0056_3412, 4], &[]);
    assert_eq!(extlogpen(&mut m, &ctx, pen).1, [2, 1, 0, 0x0056_3412, 4, 0]);
    // A pattern pen: no colour, its bitmap as the hatch.
    let bitmap = gdi(&ctx, &mut m, "CreateBitmap", &[8, 8, 1, 1, 0]);
    let pen = ext_pen(&ctx, &mut m, PS_GEOMETRIC | 2, 3, [3, 0x0038_2212, bitmap], &[]);
    assert_eq!(extlogpen(&mut m, &ctx, pen).1, [PS_GEOMETRIC | 2, 3, 3, 0, bitmap, 0]);
}

#[test]
fn ext_create_pen_turns_down_what_windows_does() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let fails = |m: &mut Sparse, style: u32, width: u32, brush: [u32; 3], entries: &[u32], error: u32| {
        ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
        assert_eq!(ext_pen(&ctx, m, style, width, brush, entries), 0, "{style:#x} {width} {brush:?} {entries:?}");
        assert_eq!(ctx.shared.borrow().last_error, error, "{style:#x}");
    };
    let solid = [0, 0xFF, 0];
    // Entries without PS_USERSTYLE; a cosmetic pen wider than one or not
    // solid; PS_INSIDEFRAME cosmetic, PS_ALTERNATE geometric; no such
    // style.
    fails(&mut m, 0, 1, solid, &[1, 2], 87);
    fails(&mut m, 0, 2, solid, &[], 87);
    fails(&mut m, 0, 1, [2, 0xFF, 1], &[], 87);
    fails(&mut m, PS_INSIDEFRAME, 1, solid, &[], 87);
    fails(&mut m, PS_GEOMETRIC | PS_ALTERNATE, 1, solid, &[], 87);
    fails(&mut m, 9, 1, solid, &[], 87);
    // User styles: more than sixteen; all zero or negative (geometric).
    fails(&mut m, PS_GEOMETRIC | PS_USERSTYLE, 50, solid, &[1; 17], 87);
    fails(&mut m, PS_GEOMETRIC | PS_USERSTYLE, 50, solid, &[0; 5], 87);
    fails(&mut m, PS_GEOMETRIC | PS_USERSTYLE, 50, solid, &[4, 7, 8, 3, u32::MAX], 87);
    // Brush styles past BS_DIBPATTERNPT.
    for style in [4, 8, 9, 10] {
        fails(&mut m, PS_GEOMETRIC, 3, [style, 0, 0], &[], 87);
    }
    // PS_NULL, or a geometric pen with BS_NULL: the stock NULL_PEN.
    let null = gdi(&ctx, &mut m, "GetStockObject", &[8]);
    assert_eq!(ext_pen(&ctx, &mut m, PS_NULL, 1, solid, &[]), null);
    assert_eq!(ext_pen(&ctx, &mut m, PS_GEOMETRIC, 3, [1, 0, 0], &[]), null);
    // CreatePen: PS_NULL is NULL_PEN too, and a style it does not know is
    // a solid pen (test_logpen).
    assert_eq!(gdi(&ctx, &mut m, "CreatePen", &[PS_NULL, 3, 0xFF]), null);
    let pen = gdi(&ctx, &mut m, "CreatePen", &[PS_USERSTYLE, (-123i32) as u32, 0x0056_3412]);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[pen]), 1);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectA", &[pen, 0, 0]), 16);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectA", &[pen, 64, OUT]), 16);
    assert_eq!((0..4).map(|i| m.read_u32(OUT + 4 * i).unwrap()).collect::<Vec<_>>(), [0, 123, 0, 0x0056_3412]);
    // The null pen: an EXTLOGPEN's size gets one, width 0.
    words(&mut m, OUT, &[0xB0B0_B0B0; 8]);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectA", &[null, 28, OUT]), 28);
    assert_eq!((0..7).map(|i| m.read_u32(OUT + 4 * i).unwrap()).collect::<Vec<_>>(), [PS_NULL, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn a_64_bit_program_gets_a_pointer_sized_hatch_and_its_mitre_limit_from_xmm1() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(8);
    let pen = ext_pen(&ctx, &mut m, PS_USERSTYLE, 1, [0, 0xFF, 4], &[3, 5]);
    // elpHatch is 8 bytes at 16, the count at 24, the entries from 28.
    assert_eq!(gdi(&ctx, &mut m, "GetObjectA", &[pen, 0, 0]), 28 + 8);
    gdi(&ctx, &mut m, "GetObjectA", &[pen, 64, OUT]);
    let all: Vec<u32> = (0..9).map(|i| m.read_u32(OUT + 4 * i).unwrap()).collect();
    assert_eq!(all, [PS_USERSTYLE, 1, 0, 0xFF, 4, 0, 2, 3, 5]);
    // GetObjectW (the same for a pen): not taken for a font.
    assert_eq!(call(&ctx, &mut m, "GDI32.dll", "GetObjectW", &[pen, 0, 0]), 36);
    // SetMiterLimit's float comes in XMM1 (Sparse's registers read 0):
    // the third parameter is the pointer.
    let dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    assert_eq!(gdi(&ctx, &mut m, "SetMiterLimit", &[dc, 0x4000_0000, OUT]), 1);
    assert_eq!(f32::from_bits(m.read_u32(OUT).unwrap()), 10.0);
    gdi(&ctx, &mut m, "GetMiterLimit", &[dc, OUT]);
    assert_eq!(m.read_u32(OUT).unwrap(), 0, "XMM1's, not the integer argument");
}

#[test]
fn coverage_merges_overlaps_and_leaves_the_rest_of_a_rectangle() {
    let mut c = Coverage::default();
    c.add_rect(Rect::new(0, 0, 4, 2));
    c.add_rect(Rect::new(2, 1, 6, 3));
    assert_eq!(c.spans(), [(0, 0, 4), (1, 0, 6), (2, 2, 6)]);
    assert_eq!(c.outside_in(Rect::new(0, 0, 8, 3)), [(0, 4, 8), (1, 6, 8), (2, 0, 2), (2, 6, 8)]);
}

#[test]
fn dash_patterns_follow_the_pen() {
    // Geometric dashes in widths, shortened by a width for caps that
    // stick out; flat caps keep them.
    assert_eq!(PenDraw::dash_pattern(PS_GEOMETRIC | 1, 4, true, &[]), [8, 8]);
    assert_eq!(PenDraw::dash_pattern(PS_GEOMETRIC | PS_ENDCAP_FLAT | 3, 4, true, &[]), [12, 4, 4, 4]);
    assert_eq!(PenDraw::dash_pattern(3, 1, false, &[]), [9, 6, 3, 6]);
    // A wide old-style pen is not dashed.
    assert!(PenDraw::dash_pattern(1, 3, false, &[]).is_empty());
    assert_eq!(PenDraw::dash_pattern(PS_USERSTYLE, 1, true, &[1, 2, 3]), [3, 6, 9]);
}

/// A geometric pen's dashes in logical units (#1192; measured, caps1192).
#[test]
fn a_geometric_pens_dashes_are_logical_units() {
    // In widths, at a width of 1 too.
    assert_eq!(PenDraw::dash_units(PS_GEOMETRIC | PS_ENDCAP_FLAT | 1, 3, &[]), [9, 3]);
    assert_eq!(PenDraw::dash_units(PS_GEOMETRIC | PS_ENDCAP_FLAT | 4, 1, &[]), [3, 1, 1, 1, 1, 1]);
    // Round and square caps make up a width of each dash: a dot has no
    // length.
    assert_eq!(PenDraw::dash_units(PS_GEOMETRIC | 2, 3, &[]), [0, 6]);
    assert_eq!(PenDraw::dash_units(PS_GEOMETRIC | PS_ENDCAP_SQUARE | 3, 6, &[]), [12, 12, 0, 12]);
    assert_eq!(PenDraw::dash_units(PS_GEOMETRIC | 2, 1, &[]), [0, 2]);
    // A user style is its entries whatever the width and the caps.
    assert_eq!(PenDraw::dash_units(PS_GEOMETRIC | PS_USERSTYLE, 6, &[5, 3]), [5, 3]);
    assert_eq!(PenDraw::dash_units(PS_GEOMETRIC | PS_USERSTYLE | PS_ENDCAP_FLAT, 3, &[0, 4]), [0, 4]);
    // A solid pen has none.
    assert!(PenDraw::dash_units(PS_GEOMETRIC, 3, &[]).is_empty());
}

// ── Diagonal bands (#317) ────────────────────────────────────────────────

#[test]
fn a_diagonal_band_is_filled_by_windows_polygon_region_rule() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let dc = canvas(&ctx, &mut m);
    let pen = ext_pen(&ctx, &mut m, FLAT, 3, [0, RED, 0], &[]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    line(&ctx, &mut m, dc, (10, 10), (20, 20));
    // Windows widens it (#1032, the caps1032 line round: "flat 3 diag")
    // to the band (11,9) (9,11) (19,21) (21,19), its sides a pixel out
    // along each axis, and a pixel is in when its top left corner is:
    // the top corner (11,9) alone takes nothing.
    assert_eq!(row(&ctx, &mut m, dc, 8, 8, 23, RED), "................");
    assert_eq!(row(&ctx, &mut m, dc, 9, 8, 23, RED), "................");
    assert_eq!(row(&ctx, &mut m, dc, 10, 8, 23, RED), "..##............");
    assert_eq!(row(&ctx, &mut m, dc, 11, 8, 23, RED), ".####...........");
    assert_eq!(row(&ctx, &mut m, dc, 17, 8, 23, RED), ".......####.....");
    assert_eq!(row(&ctx, &mut m, dc, 19, 8, 23, RED), ".........####...");
    assert_eq!(row(&ctx, &mut m, dc, 20, 8, 23, RED), "..........##....");
    assert_eq!(row(&ctx, &mut m, dc, 21, 8, 23, RED), "................");
}

// ── Ellipses and arcs (#316) ─────────────────────────────────────────────

/// The outline of Ellipse(10, 10, 20, 20), counterclockwise from the
/// right (Wine's dibdrv_RoundRect of ellipse_first_quadrant(10, 10):
/// (9,5) (9,6) (8,7) (7,8) (6,9) (5,9) of the box, mirrored).
const RING: [(i32, i32); 24] = [
    (19, 14), (19, 13), (18, 12), (17, 11), (16, 10), (15, 10), (14, 10), (13, 10),
    (12, 11), (11, 12), (10, 13), (10, 14), (10, 15), (10, 16), (11, 17), (12, 18),
    (13, 19), (14, 19), (15, 19), (16, 19), (17, 18), (18, 17), (19, 16), (19, 15),
];

/// The integer trace (a played metafile's and a mirrored DC's shapes).
#[test]
fn the_integer_trace_of_an_ellipse() {
    assert_eq!(round_rect_points(Rect::new(10, 10, 20, 20), 10, 10, false), RING);
}

/// A one-pixel pen draws Ellipse as the line through its path: the same
/// pixels as a 1-wide geometric pen, which draws its path widened, and
/// in the box less its right and bottom edges (measured, thin1197
/// `fresh ellipse cosmetic` and `geo1`: the same rows, 6,7 to 26,22 for
/// Ellipse(6,7,26,22); the whole of it is replayed by
/// `gdipath::shape_tests::thin`).
#[test]
fn a_thin_ellipse_is_the_line_through_its_path() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let brush = gdi(&ctx, &mut m, "CreateSolidBrush", &[BLUE]);
    let mut pictures = Vec::new();
    for geometric in [false, true] {
        let dc = canvas(&ctx, &mut m);
        let pen = if geometric { ext_pen(&ctx, &mut m, 0x10000, 1, [0, RED, 0], &[]) } else { gdi(&ctx, &mut m, "CreatePen", &[0, 1, RED]) };
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, brush]);
        gdi(&ctx, &mut m, "Ellipse", &[dc, 10, 10, 20, 20]);
        let reds: Vec<(i32, i32)> = (0..30).flat_map(|y| (0..30).map(move |x| (x, y))).filter(|&(x, y)| px(&ctx, &mut m, dc, x, y) == RED).collect();
        assert_eq!(px(&ctx, &mut m, dc, 15, 15), BLUE);
        pictures.push(reds);
    }
    assert_eq!(pictures[0], pictures[1]);
    let p = &pictures[0];
    let bounds = (p.iter().map(|q| q.0).min(), p.iter().map(|q| q.1).min(), p.iter().map(|q| q.0).max(), p.iter().map(|q| q.1).max());
    assert_eq!(bounds, (Some(10), Some(10), Some(19), Some(19)));
}

#[test]
fn a_wide_pen_draws_an_ellipse_along_the_trace_and_inside_frame_moves_it_in() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let brush = gdi(&ctx, &mut m, "CreateSolidBrush", &[BLUE]);
    let red = gdi(&ctx, &mut m, "CreateSolidBrush", &[RED]);
    let reds = |ctx: &ApiContext, m: &mut Sparse, dc: u32| -> Vec<(i32, i32)> { (0..30).flat_map(|y| (0..30).map(move |x| (x, y))).filter(|&(x, y)| px(ctx, m, dc, x, y) == RED).collect() };
    for style in [0, 6] {
        let dc = canvas(&ctx, &mut m);
        let pen = gdi(&ctx, &mut m, "CreatePen", &[style, 3, RED]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, brush]);
        gdi(&ctx, &mut m, "Ellipse", &[dc, 10, 10, 20, 20]);
        let drawn = reds(&ctx, &mut m, dc);
        // Inside the pen's ring, the brush.
        assert_eq!(px(&ctx, &mut m, dc, 15, 15), BLUE, "style {style}");
        // The pen's pixels are those of its path flattened, widened and
        // filled, as on Windows with a brush (#1102, #1194;
        // `gdipath::shape_tests` has its pictures).
        let other = canvas(&ctx, &mut m);
        gdi(&ctx, &mut m, "SelectObject", &[other, pen]);
        gdi(&ctx, &mut m, "SelectObject", &[other, red]);
        gdi(&ctx, &mut m, "SetPolyFillMode", &[other, 2]);
        gdi(&ctx, &mut m, "BeginPath", &[other]);
        gdi(&ctx, &mut m, "Ellipse", &[other, 10, 10, 20, 20]);
        gdi(&ctx, &mut m, "EndPath", &[other]);
        assert_eq!(gdi(&ctx, &mut m, "FlattenPath", &[other]), 1);
        assert_eq!(gdi(&ctx, &mut m, "WidenPath", &[other]), 1);
        assert_eq!(gdi(&ctx, &mut m, "FillPath", &[other]), 1);
        assert_eq!(drawn, reds(&ctx, &mut m, other), "style {style}");
        // The path's top is row 10 and the band a row and a half either
        // side of it; a PS_INSIDEFRAME pen's path is a row and a half in,
        // and its band stays in the box (reaching its edge where the
        // flattened curve's joins stick out).
        let (left, top) = (drawn.iter().map(|p| p.0).min().unwrap(), drawn.iter().map(|p| p.1).min().unwrap());
        let (right, bottom) = (drawn.iter().map(|p| p.0).max().unwrap(), drawn.iter().map(|p| p.1).max().unwrap());
        assert_eq!((left, top, right, bottom), if style == 6 { (10, 10, 19, 19) } else { (9, 9, 20, 20) }, "style {style}");
    }
}

#[test]
fn a_wide_ellipse_is_painted_once_with_xor() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let dc = canvas(&ctx, &mut m);
    let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 4, WHITE]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    let white = gdi(&ctx, &mut m, "GetStockObject", &[0]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, white]);
    // R2_XORPEN: white on white is black, twice is white again.
    gdi(&ctx, &mut m, "SetROP2", &[dc, 7]);
    gdi(&ctx, &mut m, "Ellipse", &[dc, 10, 10, 30, 30]);
    // The pen's band round the top of the path (row 10) is one region:
    // black, never white again where its outline's figures overlap.
    for y in 9..12 {
        assert_eq!(px(&ctx, &mut m, dc, 20, y), BLACK, "row {y}");
    }
    // The brush (white, xored: black) fills inside it, not under it.
    assert_eq!(px(&ctx, &mut m, dc, 20, 20), BLACK);
    assert_eq!(px(&ctx, &mut m, dc, 20, 7), WHITE);
}

#[test]
fn an_arc_goes_round_the_way_set_arc_direction_says() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    for (direction, on, off) in [
        // Counterclockwise from the right to the top, the line through
        // the arc's path (thin1197 `arc cosmetic`, #1197).
        (1, &[(19, 14), (18, 13), (18, 12), (17, 11), (15, 10)][..], &[(16, 10), (19, 15), (10, 15)][..]),
        // Clockwise: down, round the left, to the top.
        (2, &[(19, 15), (14, 19), (10, 15), (10, 14), (13, 11)][..], &[(15, 10), (17, 11), (19, 13)][..]),
    ] {
        let dc = canvas(&ctx, &mut m);
        let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 1, RED]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        gdi(&ctx, &mut m, "SetArcDirection", &[dc, direction]);
        gdi(&ctx, &mut m, "Arc", &[dc, 10, 10, 20, 20, 20, 15, 15, 10]);
        for &(x, y) in on {
            assert_eq!(px(&ctx, &mut m, dc, x, y), RED, "direction {direction} ({x},{y})");
        }
        for &(x, y) in off {
            assert_eq!(px(&ctx, &mut m, dc, x, y), WHITE, "direction {direction} ({x},{y})");
        }
    }
}

#[test]
fn arc_to_and_angle_arc_draw_from_the_current_position_and_move_it() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let pos = |m: &mut Sparse, dc: u32| {
        gdi(&ctx, m, "GetCurrentPositionEx", &[dc, OUT]);
        (m.read_u32(OUT).unwrap() as i32, m.read_u32(OUT + 4).unwrap() as i32)
    };
    for angle in [false, true] {
        let dc = canvas(&ctx, &mut m);
        let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 1, RED]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        gdi(&ctx, &mut m, "MoveToEx", &[dc, 0, 0, 0]);
        if angle {
            // From 0 degrees (20,15) a quarter turn round (15,15): an
            // ArcTo of the circle from (20,15) to (15,10).
            gdi(&ctx, &mut m, "AngleArc", &[dc, 15, 15, 5, 0f32.to_bits(), 90f32.to_bits()]);
        } else {
            gdi(&ctx, &mut m, "ArcTo", &[dc, 10, 10, 20, 20, 20, 15, 15, 10]);
        }
        // The line from (0,0) to the arc, then the arc.
        assert_eq!(px(&ctx, &mut m, dc, 0, 0), RED);
        assert_eq!(px(&ctx, &mut m, dc, 19, 14), RED);
        if angle {
            // AngleArc's circle is the box (10,10)-(21,21), 11 pixels
            // across round (15,15) (#340): (20,13) (19,12) (18,11).
            assert_eq!(px(&ctx, &mut m, dc, 20, 13), RED);
            assert_eq!(px(&ctx, &mut m, dc, 18, 11), RED);
        } else {
            assert_eq!(px(&ctx, &mut m, dc, 17, 11), RED);
        }
        // Where the end's ray meets the ellipse.
        assert_eq!(pos(&mut m, dc), (15, 10), "AngleArc {angle}");
    }
    // A sweep the other way goes clockwise, and the DC's direction is
    // left as it was.
    let dc = canvas(&ctx, &mut m);
    let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 1, RED]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    gdi(&ctx, &mut m, "MoveToEx", &[dc, 20, 15, 0]);
    gdi(&ctx, &mut m, "AngleArc", &[dc, 15, 15, 5, 0f32.to_bits(), (-270f32).to_bits()]);
    assert_eq!(px(&ctx, &mut m, dc, 10, 15), RED);
    assert_eq!(px(&ctx, &mut m, dc, 17, 11), WHITE);
    assert_eq!(gdi(&ctx, &mut m, "GetArcDirection", &[dc]), 1);
    assert_eq!(pos(&mut m, dc), (15, 10));
}

#[test]
fn a_pie_is_filled_inside_its_arc_and_centre() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let dc = canvas(&ctx, &mut m);
    let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 1, RED]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    let brush = gdi(&ctx, &mut m, "CreateSolidBrush", &[BLUE]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, brush]);
    gdi(&ctx, &mut m, "Pie", &[dc, 10, 10, 20, 20, 20, 15, 15, 10]);
    // The polygon (19,14) (19,13) (18,12) (17,11) (16,10) (15,15): row 13
    // from the edge (16,10)-(15,15) at 16 to (19,13)-(19,14) at 19.
    assert_eq!(px(&ctx, &mut m, dc, 17, 13), BLUE);
    assert_eq!(px(&ctx, &mut m, dc, 18, 12), RED);
    assert_eq!(px(&ctx, &mut m, dc, 13, 13), WHITE);
}

#[test]
fn angle_arc_draws_its_whole_circle_round_its_centre() {
    // AngleArc's circle keeps its right and bottom edge, as its path does
    // on Windows (#340): radius 5 round (20,20) paints x and y 15 to 25,
    // where the ArcTo of the box (15,15)-(25,25) stops at 24.
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let dc = canvas(&ctx, &mut m);
    let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 1, RED]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    gdi(&ctx, &mut m, "MoveToEx", &[dc, 25, 20, 0]);
    gdi(&ctx, &mut m, "AngleArc", &[dc, 20, 20, 5, 0f32.to_bits(), 360f32.to_bits()]);
    for (x, y) in [(25, 20), (15, 20), (20, 15), (20, 25)] {
        assert_eq!(px(&ctx, &mut m, dc, x, y), RED, "({x},{y})");
    }
    for (x, y) in [(26, 20), (14, 20), (20, 14), (20, 26), (20, 20)] {
        assert_eq!(px(&ctx, &mut m, dc, x, y), WHITE, "({x},{y})");
    }
}

#[test]
fn a_pie_closes_at_the_centre_of_its_ellipses_box() {
    // Pie(10,10,23,24): its path closes at the middle of the box the
    // ellipse has, less its right and bottom edges, kept to the
    // sixteenth (caps1102 `box1102`: (15.5,14) for Pie(6,7,26,22)), here
    // (16,16.5), and a one-pixel pen draws the line through the path
    // (thin1197 `pie cosmetic`, #1197): the line in ends at (16,16).
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let dc = canvas(&ctx, &mut m);
    let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 1, RED]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
    let null_brush = gdi(&ctx, &mut m, "GetStockObject", &[5]);
    gdi(&ctx, &mut m, "SelectObject", &[dc, null_brush]);
    // A wedge on the right: from the ray to the bottom right round to the
    // ray to the top right.
    gdi(&ctx, &mut m, "Pie", &[dc, 10, 10, 23, 24, 30, 24, 30, 10]);
    assert_eq!(px(&ctx, &mut m, dc, 16, 16), RED);
    assert_eq!(px(&ctx, &mut m, dc, 15, 16), WHITE);
    assert_eq!(px(&ctx, &mut m, dc, 16, 17), WHITE);
}
