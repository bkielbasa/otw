//! Tests of MaskBlt, PlgBlt and TransparentBlt, and of drawing on a window's DC.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{BLACK, BLUE, GREEN, MAGENTA, RED, Reads, WHITE, colour_dc, gdi, mono, row, section_dc, setup};

// ── MaskBlt, PlgBlt, TransparentBlt, FrameRgn, round regions (#200) ──

#[test]
fn mask_blt_applies_the_foreground_rop_where_the_mask_is_1_and_the_background_where_0() {
    let (ctx, mut memory) = setup();
    let src = colour_dc(&ctx, &mut memory, 4, 1, RED);
    let mask = mono(&ctx, &mut memory, &["1010"]);
    // MAKEROP4(SRCCOPY, DSTCOPY): the source where 1, the destination kept where 0.
    let dst = colour_dc(&ctx, &mut memory, 4, 1, WHITE);
    assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 4, 1, src, 0, 0, mask, 0, 0, 0xAACC_0020]), 1);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [RED, WHITE, RED, WHITE]);
    // MAKEROP4(SRCCOPY, BLACKNESS): the background operation is
    // applied, not skipped.
    let dst = colour_dc(&ctx, &mut memory, 4, 1, WHITE);
    gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 4, 1, src, 0, 0, mask, 0, 0, 0x00CC_0020]);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [RED, BLACK, RED, BLACK]);
    // The mask's (1, 0) under the destination's left: shifted by one.
    let dst = colour_dc(&ctx, &mut memory, 4, 1, WHITE);
    gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 4, 1, src, 0, 0, mask, 1, 0, 0xAACC_0020]);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [WHITE, RED, WHITE, RED]);
}

#[test]
fn mask_blt_repeats_a_small_mask_and_without_one_is_a_bitblt_with_the_foreground_rop() {
    let (ctx, mut memory) = setup();
    let src = colour_dc(&ctx, &mut memory, 6, 1, GREEN);
    let mask = mono(&ctx, &mut memory, &["10"]);
    let dst = colour_dc(&ctx, &mut memory, 6, 1, WHITE);
    gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 6, 1, src, 0, 0, mask, 0, 0, 0xAACC_0020]);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 6), [GREEN, WHITE, GREEN, WHITE, GREEN, WHITE]);
    let dst = colour_dc(&ctx, &mut memory, 6, 1, WHITE);
    assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[dst, 1, 0, 4, 1, src, 0, 0, 0, 0, 0, 0xAACC_0020]), 1);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 6), [WHITE, GREEN, GREEN, GREEN, GREEN, WHITE]);
}

#[test]
fn mask_blt_with_a_colour_mask_fails_and_draws_nothing() {
    let (ctx, mut memory) = setup();
    let src = colour_dc(&ctx, &mut memory, 2, 1, RED);
    let colour_mask = gdi(&ctx, &mut memory, "CreateBitmap", &[2, 1, 1, 32, 0]);
    let dst = colour_dc(&ctx, &mut memory, 2, 1, WHITE);
    assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 2, 1, src, 0, 0, colour_mask, 0, 0, 0xAACC_0020]), 0);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [WHITE, WHITE]);
}

#[test]
fn mask_blt_background_rop_can_use_the_brush() {
    // MAKEROP4(SRCCOPY, PATCOPY): the brush where the mask is 0.
    let (ctx, mut memory) = setup();
    let src = colour_dc(&ctx, &mut memory, 3, 1, RED);
    let mask = mono(&ctx, &mut memory, &["100"]);
    let dst = colour_dc(&ctx, &mut memory, 3, 1, WHITE);
    let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[BLUE]);
    gdi(&ctx, &mut memory, "SelectObject", &[dst, brush]);
    gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 3, 1, src, 0, 0, mask, 0, 0, 0xF0CC_0020]);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 3), [RED, BLUE, BLUE]);
}

/// A 2x2 source: red, green / blue, magenta.
fn quad(ctx: &ApiContext, memory: &mut Reads) -> u32 {
    let src = colour_dc(ctx, memory, 2, 2, WHITE);
    for (x, y, c) in [(0, 0, RED), (1, 0, GREEN), (0, 1, BLUE), (1, 1, MAGENTA)] {
        gdi(ctx, memory, "SetPixelV", &[src, x, y, c]);
    }
    src
}

fn plg(ctx: &ApiContext, memory: &mut Reads, dst: u32, points: [(i32, i32); 3], src: u32, mask: u32) -> u32 {
    let bytes: Vec<u8> = points.iter().flat_map(|&(x, y)| [x.to_le_bytes(), y.to_le_bytes()].concat()).collect();
    memory.write_bytes(0x2000, &bytes);
    gdi(ctx, memory, "PlgBlt", &[dst, 0x2000, src, 0, 0, 2, 2, mask, 0, 0])
}

#[test]
fn plg_blt_onto_an_upright_rectangle_is_a_stretched_copy() {
    let (ctx, mut memory) = setup();
    let src = quad(&ctx, &mut memory);
    let dst = colour_dc(&ctx, &mut memory, 5, 4, WHITE);
    assert_eq!(plg(&ctx, &mut memory, dst, [(1, 0), (5, 0), (1, 4)], src, 0), 1);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 5), [WHITE, RED, RED, GREEN, GREEN]);
    assert_eq!(row(&ctx, &mut memory, dst, 3, 5), [WHITE, BLUE, BLUE, MAGENTA, MAGENTA]);
}

#[test]
fn plg_blt_turns_the_source_with_the_parallelogram() {
    // Top-left to (2, 0), top-right to (2, 2), bottom-left to (0, 0):
    // a quarter turn clockwise. The top row (red, green) becomes the
    // right column, the left column (red, blue) the top row.
    let (ctx, mut memory) = setup();
    let src = quad(&ctx, &mut memory);
    let dst = colour_dc(&ctx, &mut memory, 2, 2, WHITE);
    plg(&ctx, &mut memory, dst, [(2, 0), (2, 2), (0, 0)], src, 0);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [BLUE, RED]);
    assert_eq!(row(&ctx, &mut memory, dst, 1, 2), [MAGENTA, GREEN]);
    // B left of A: mirrored, a rectangle with whole-pixel corners,
    // so as StretchBlt from 2 back 2, one further on: 1 and 2 (off
    // the surface), from green and red (Windows, #1045: in a
    // mapping that flips, 3 + 5 at 187 back is 183..188).
    let dst = colour_dc(&ctx, &mut memory, 2, 2, WHITE);
    plg(&ctx, &mut memory, dst, [(2, 0), (0, 0), (2, 2)], src, 0);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [WHITE, GREEN]);
}

#[test]
fn plg_blt_copies_only_where_its_mask_is_1() {
    let (ctx, mut memory) = setup();
    let src = quad(&ctx, &mut memory);
    let mask = mono(&ctx, &mut memory, &["10", "01"]);
    let dst = colour_dc(&ctx, &mut memory, 2, 2, WHITE);
    plg(&ctx, &mut memory, dst, [(0, 0), (2, 0), (0, 2)], src, mask);
    assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [RED, WHITE]);
    assert_eq!(row(&ctx, &mut memory, dst, 1, 2), [WHITE, MAGENTA]);
    // A colour mask is an error.
    let colour_mask = gdi(&ctx, &mut memory, "CreateBitmap", &[2, 2, 1, 32, 0]);
    assert_eq!(plg(&ctx, &mut memory, dst, [(0, 0), (2, 0), (0, 2)], src, colour_mask), 0);
}

#[test]
fn transparent_blt_stretches_and_leaves_out_the_key_colour() {
    let (ctx, mut memory) = setup();
    let src = colour_dc(&ctx, &mut memory, 2, 1, MAGENTA);
    gdi(&ctx, &mut memory, "SetPixelV", &[src, 1, 0, BLUE]);
    let dst = colour_dc(&ctx, &mut memory, 4, 2, WHITE);
    // MSIMG32's TransparentBlt is GDI32's GdiTransparentBlt.
    let msimg = crate::win32::dispatch_with_memory(&ctx, &mut memory, "MSIMG32.dll", &ImportName::ByName("TransparentBlt".into()), &[dst, 0, 0, 4, 2, src, 0, 0, 2, 1, MAGENTA], 0);
    assert_eq!(msimg.map(|o| o.value), Some(1));
    assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [WHITE, WHITE, BLUE, BLUE]);
    assert_eq!(row(&ctx, &mut memory, dst, 1, 4), [WHITE, WHITE, BLUE, BLUE]);
    // It does not mirror: a negative extent fails.
    assert_eq!(gdi(&ctx, &mut memory, "GdiTransparentBlt", &[dst, 4, 0, -4i32 as u32, 2, src, 0, 0, 2, 1, MAGENTA]), 0);
}

// ── What GDIBLT.EXE checked besides (gdiblt.c until #1048, #893) ──
//
// The guest's other checks are the tests above, value for value; these
// are the ones it made that no test here did.

#[test]
fn transparent_blt_does_not_compare_a_32_bit_dibs_alpha_byte() {
    // A 32-bit DIB's 0xFFFFFFFF is white: with white as the key it is
    // left out, whatever its alpha byte.
    let (ctx, mut memory) = setup();
    let (src, _) = section_dc(&ctx, &mut memory, 1, &[0xFFFF_FFFF], 0x1000);
    let one = colour_dc(&ctx, &mut memory, 1, 1, 0x56_3412);
    assert_eq!(gdi(&ctx, &mut memory, "GdiTransparentBlt", &[one, 0, 0, 1, 1, src, 0, 0, 1, 1, WHITE]), 1);
    assert_eq!(row(&ctx, &mut memory, one, 0, 1), [0x56_3412]);
}

/// A visible window at (300, 200) with a surface; its DC from GetDC.
fn window_dc(ctx: &ApiContext, memory: &mut Reads, hwnd: u32, size: (i32, i32), style: u32) -> u32 {
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd, x: 300, y: 200, width: size.0, height: size.1, style, visible: true, ..Default::default() });
        crate::win32::user::ensure_surface(&mut shared, hwnd);
    }
    user32(ctx, memory, "GetDC", &[hwnd])
}

fn user32(ctx: &ApiContext, memory: &mut Reads, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

#[test]
fn mask_blt_draws_on_a_windows_client_area() {
    // An overlapped window (a caption and a frame round its client
    // area): the DC's (0, 0) is the client area's.
    let (ctx, mut memory) = setup();
    let dc = window_dc(&ctx, &mut memory, 0x1_0040, (200, 120), 0x10CF_0000);
    gdi(&ctx, &mut memory, "PatBlt", &[dc, 0, 0, 8, 1, 0x00FF_0062]);
    let src = colour_dc(&ctx, &mut memory, 4, 1, GREEN);
    let mask = mono(&ctx, &mut memory, &["1010"]);
    assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[dc, 2, 0, 4, 1, src, 0, 0, mask, 0, 0, 0xAACC_0020]), 1);
    assert_eq!(row(&ctx, &mut memory, dc, 0, 8), [WHITE, WHITE, GREEN, WHITE, GREEN, WHITE, WHITE, WHITE]);
    assert_eq!(user32(&ctx, &mut memory, "ReleaseDC", &[0x1_0040, dc]), 1);
}

#[test]
fn a_window_regions_dc_draws_and_reads_only_inside_it() {
    // SetWindowRgn (#259) through the calls a program makes: a popup
    // 40 by 30 with an elliptic region.
    let (ctx, mut memory) = setup();
    const WINDOW: u32 = 0x1_0050;
    let dc = window_dc(&ctx, &mut memory, WINDOW, (40, 30), 0x9000_0000);
    user32(&ctx, &mut memory, "ReleaseDC", &[WINDOW, dc]);
    let ellipse = gdi(&ctx, &mut memory, "CreateEllipticRgn", &[0, 0, 40, 30]);
    assert_eq!(user32(&ctx, &mut memory, "SetWindowRgn", &[WINDOW, ellipse, 1]), 1);
    // The mouse: the corner is not the window's, the middle is.
    assert_ne!(user32(&ctx, &mut memory, "WindowFromPoint", &[300, 200]), WINDOW);
    assert_eq!(user32(&ctx, &mut memory, "WindowFromPoint", &[320, 215]), WINDOW);
    // Drawing: clipped to the ellipse; outside it GetPixel has no pixel.
    let dc = user32(&ctx, &mut memory, "GetDC", &[WINDOW]);
    gdi(&ctx, &mut memory, "PatBlt", &[dc, 0, 0, 40, 30, 0x00FF_0062]);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 20, 15]), WHITE);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 0, 0]), u32::MAX, "CLR_INVALID: outside the clip");
    user32(&ctx, &mut memory, "ReleaseDC", &[WINDOW, dc]);
    // A null region: the rectangle again.
    assert_eq!(user32(&ctx, &mut memory, "SetWindowRgn", &[WINDOW, 0, 1]), 1);
    assert_eq!(user32(&ctx, &mut memory, "GetWindowRgnBox", &[WINDOW, 0x2000]), 0);
    assert_eq!(user32(&ctx, &mut memory, "WindowFromPoint", &[300, 200]), WINDOW);
}
