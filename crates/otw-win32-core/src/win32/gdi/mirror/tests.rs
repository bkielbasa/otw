//! Mirrored DCs (#805): what the MIRROR guest saw drawn on a mirrored
//! memory DC and on a WS_EX_LAYOUTRTL window's DC, pinned on OTW alone.
//!
//! Where text and bitmaps go is as Windows puts them (#828): the MIRROR
//! guest's output on Windows Server 2022 (10.0.20348.6019) and Server
//! 2025 (10.0.26100.34034), 32- and 64-bit alike, GitHub Actions runs
//! 50309224593, 50310332519 and 50311576625 of bkielbasa/otw ("the
//! runs" below).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext, GuestMemory},
};

const W: i32 = 16;
const H: i32 = 4;
const WHITE: u32 = 0xFF_FFFF;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "GDI32.dll", name, args)
}

/// A white `width` x H memory DC.
fn memory_dc(ctx: &ApiContext, memory: &mut Sparse, width: i32) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, width as u32, H as u32]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, width as u32, H as u32, 0x00FF_0062]);
    hdc
}

/// Row `y` of the DC's bitmap as it is in memory (left to right), read
/// with the DC unmirrored for the moment.
fn row(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, y: i32, width: i32) -> Vec<u32> {
    let layout = gdi(ctx, memory, "SetLayout", &[hdc, 0]);
    // (GetPixel's pixels, read at once: a call a pixel was most of the
    // oracle's replay, #937.)
    let pixels = crate::win32::gdi::pixels(ctx, memory, hdc, width, y + 1).split_off((y * width) as usize);
    gdi(ctx, memory, "SetLayout", &[hdc, layout]);
    pixels
}

/// Which columns of a row are not white.
fn inked(row: &[u32]) -> Vec<usize> {
    row.iter().enumerate().filter(|(_, &p)| p != WHITE).map(|(x, _)| x).collect()
}

fn brush(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, colour: u32) {
    let brush = gdi(ctx, memory, "CreateSolidBrush", &[colour]);
    gdi(ctx, memory, "SelectObject", &[hdc, brush]);
}

#[test]
fn set_layout_says_the_old_layout_and_get_map_mode_says_anisotropic() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = memory_dc(&ctx, &mut memory, W);
    assert_eq!(gdi(&ctx, &mut memory, "GetLayout", &[hdc]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GetMapMode", &[hdc]), 1, "MM_TEXT");
    assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]), 0);
    assert_eq!(gdi(&ctx, &mut memory, "GetLayout", &[hdc]), LAYOUT_RTL);
    assert_eq!(gdi(&ctx, &mut memory, "GetMapMode", &[hdc]), 8, "MM_ANISOTROPIC, as the docs say");
    // The origins and extents read back as they were.
    assert_eq!(gdi(&ctx, &mut memory, "GetViewportOrgEx", &[hdc, 0x400]), 1);
    assert_eq!(memory.read_bytes(0x400, 8).unwrap(), [0; 8]);
    assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED]), LAYOUT_RTL);
    assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[hdc, 0]), LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED);
    assert_eq!(gdi(&ctx, &mut memory, "GetMapMode", &[hdc]), 1);
    assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[0xDEAD, LAYOUT_RTL]), u32::MAX, "GDI_ERROR");
    assert_eq!(gdi(&ctx, &mut memory, "GetLayout", &[0xDEAD]), u32::MAX);
    // SaveDC and RestoreDC keep it with the rest.
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SaveDC", &[hdc]);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, 0]);
    gdi(&ctx, &mut memory, "RestoreDC", &[hdc, (-1i32) as u32]);
    assert_eq!(gdi(&ctx, &mut memory, "GetLayout", &[hdc]), LAYOUT_RTL);
}

/// #958: a fresh screen DC, read from by nothing yet, is mirrored in the
/// screen's width, not in its 1-wide surface's.
#[test]
fn a_fresh_screen_dc_is_mirrored_in_the_screens_width() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    ctx.shared.borrow_mut().gui.screen = (640, 480);
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let display = gdi(&ctx, &mut memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let screen = call(&ctx, &mut memory, "USER32.dll", "GetDC", &[0]);
    for hdc in [display, screen] {
        assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]), 0);
        let _ = memory.write_bytes(0x500, &[0; 8]);
        gdi(&ctx, &mut memory, "LPtoDP", &[hdc, 0x500, 1]);
        assert_eq!(memory.read_bytes(0x500, 4).unwrap(), 639i32.to_le_bytes(), "x' = 640 - 1 - 0");
    }
}

#[test]
fn lp_to_dp_mirrors_x_in_the_bitmaps_width() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = memory_dc(&ctx, &mut memory, W);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    let points = |memory: &mut Sparse, name: &str, at: [i32; 4]| {
        let bytes: Vec<u8> = at.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x500, &bytes);
        gdi(&ctx, memory, name, &[hdc, 0x500, 2]);
        let b = memory.read_bytes(0x500, 16).unwrap();
        (0..4).map(|i| i32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())).collect::<Vec<_>>()
    };
    assert_eq!(points(&mut memory, "LPtoDP", [0, 1, 5, 2]), [15, 1, 10, 2], "x' = width - 1 - x");
    assert_eq!(points(&mut memory, "DPtoLP", [15, 1, 10, 2]), [0, 1, 5, 2]);
    // After the mapping: the viewport origin moves it the other way.
    gdi(&ctx, &mut memory, "SetViewportOrgEx", &[hdc, 2, 0, 0]);
    assert_eq!(points(&mut memory, "LPtoDP", [0, 0, 1, 0]), [13, 0, 12, 0]);
}

#[test]
fn pixels_lines_and_rectangles_are_the_mirror_image() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = memory_dc(&ctx, &mut memory, W);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetPixel", &[hdc, 0, 0, 0xFF]);
    assert_eq!(inked(&row(&ctx, &mut memory, hdc, 0, W)), [15], "logical 0 is the rightmost column");
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[hdc, 0, 0]), 0xFF, "read back where it was set");
    // A line from 0 to 4 (4 excluded): columns 15 down to 12.
    gdi(&ctx, &mut memory, "MoveToEx", &[hdc, 0, 1, 0]);
    gdi(&ctx, &mut memory, "LineTo", &[hdc, 4, 1]);
    assert_eq!(inked(&row(&ctx, &mut memory, hdc, 1, W)), [12, 13, 14, 15]);
    // A filled rectangle [1, 5): the pixels [W - 5, W - 1).
    brush(&ctx, &mut memory, hdc, 0xFF00);
    gdi(&ctx, &mut memory, "PatBlt", &[hdc, 1, 2, 4, 1, 0x00F0_0021]);
    assert_eq!(inked(&row(&ctx, &mut memory, hdc, 2, W)), [11, 12, 13, 14]);
    // FillRect, as USER draws it, likewise.
    let rect: Vec<u8> = [1i32, 3, 5, 4].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x600, &rect);
    let red = gdi(&ctx, &mut memory, "CreateSolidBrush", &[0xFF]);
    call(&ctx, &mut memory, "USER32.dll", "FillRect", &[hdc, 0x600, red]);
    assert_eq!(inked(&row(&ctx, &mut memory, hdc, 3, W)), [11, 12, 13, 14]);
}

#[test]
fn a_rectangle_of_the_whole_width_fills_all_of_it() {
    // [0, W) is all of it: the mirrored edges are W - 1 - x plus one.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = memory_dc(&ctx, &mut memory, W);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    let rect: Vec<u8> = [0i32, 0, W, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x600, &rect);
    let black = gdi(&ctx, &mut memory, "GetStockObject", &[4]);
    call(&ctx, &mut memory, "USER32.dll", "FillRect", &[hdc, 0x600, black]);
    assert_eq!(inked(&row(&ctx, &mut memory, hdc, 0, W)).len(), W as usize);
}

#[test]
fn clipping_and_the_clip_box_are_in_mirrored_logical_units() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = memory_dc(&ctx, &mut memory, W);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    // (Drawn clipped, read unclipped: GetPixel outside the clip is
    // CLR_INVALID.)
    brush(&ctx, &mut memory, hdc, 0);
    gdi(&ctx, &mut memory, "SaveDC", &[hdc]);
    gdi(&ctx, &mut memory, "IntersectClipRect", &[hdc, 0, 0, 3, H as u32]);
    assert_eq!(gdi(&ctx, &mut memory, "GetClipBox", &[hdc, 0x700]), 2, "SIMPLEREGION");
    let b = memory.read_bytes(0x700, 16).unwrap();
    let rect: Vec<i32> = (0..4).map(|i| i32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())).collect();
    assert_eq!(rect, [0, 0, 3, H]);
    gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 0, W as u32, 1, 0x00F0_0021]);
    gdi(&ctx, &mut memory, "RestoreDC", &[hdc, (-1i32) as u32]);
    assert_eq!(inked(&row(&ctx, &mut memory, hdc, 0, W)), [13, 14, 15]);
    // A clip region (device units) is mirrored too, as Windows does.
    let region = gdi(&ctx, &mut memory, "CreateRectRgn", &[0, 0, 2, H as u32]);
    gdi(&ctx, &mut memory, "SelectClipRgn", &[hdc, region]);
    gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 1, W as u32, 1, 0x00F0_0021]);
    gdi(&ctx, &mut memory, "SelectClipRgn", &[hdc, 0]);
    assert_eq!(inked(&row(&ctx, &mut memory, hdc, 1, W)), [14, 15]);
}

/// A 4 x 1 bitmap's DC: colours 1, 2, 3, 4 from the left.
fn source(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let hdc = memory_dc(ctx, memory, 4);
    for x in 0..4 {
        gdi(ctx, memory, "SetPixel", &[hdc, x, 0, x + 1]);
    }
    hdc
}

/// The runs: BitBlt and StretchBlt cover the mirror image of their
/// rectangle and reflect the picture ("RGBK" to [10, 14) of 200 is
/// "KBGR" at 186..189). With LAYOUT_BITMAPORIENTATIONPRESERVED and an
/// unmirrored source the picture is kept and ends at the mirrored point,
/// one left of the mirror image ("RGBK" at 185..188; stretched to
/// [10, 18) "RRGGBBKK" at 181..188).
#[test]
fn bitblt_reflects_the_picture_unless_its_orientation_is_preserved() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let src = source(&ctx, &mut memory);
    let hdc = memory_dc(&ctx, &mut memory, W);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 1, 0, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 0, W)[10..16], [WHITE, 4, 3, 2, 1, WHITE], "the mirror image [11, 15), reflected");
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED]);
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 1, 1, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 1, W)[9..16], [WHITE, 1, 2, 3, 4, WHITE, WHITE], "not reflected, ending at the mirrored point 14");
    // StretchBlt twice as wide: reflected.
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "StretchBlt", &[hdc, 0, 2, 8, 1, src, 0, 0, 4, 1, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 2, W)[8..16], [4, 4, 3, 3, 2, 2, 1, 1]);
    // From a mirrored source to a mirrored destination: reflected twice.
    gdi(&ctx, &mut memory, "SetLayout", &[src, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 0, 3, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 3, W)[12..16], [1, 2, 3, 4]);
}

/// The runs: a preserved StretchBlt from an unmirrored DC is not
/// reflected and ends at the mirrored point; the flag does nothing to a
/// BitBlt from a mirrored DC ("CMY?" at 186..189 with and without it),
/// but a StretchBlt from a mirrored DC does follow it ("??YYMMCC" at
/// 181..188 with it, "CCMMYY??" at 182..189 without); the flag on the
/// source never matters.
#[test]
fn the_preserved_orientation_is_the_destinations_and_not_for_a_bitblt_from_a_mirrored_dc() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let src = source(&ctx, &mut memory);
    let hdc = memory_dc(&ctx, &mut memory, W);
    let preserved = LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED;
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, preserved]);
    gdi(&ctx, &mut memory, "StretchBlt", &[hdc, 0, 0, 8, 1, src, 0, 0, 4, 1, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 0, W)[6..16], [WHITE, 1, 1, 2, 2, 3, 3, 4, 4, WHITE], "[7, 15): ending at the mirrored point 15");
    // The flag on the source alone: as without it.
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetLayout", &[src, LAYOUT_BITMAPORIENTATIONPRESERVED]);
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 0, 1, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 1, W)[11..16], [WHITE, 4, 3, 2, 1]);
    // A mirrored source: BitBlt ignores the destination's flag...
    gdi(&ctx, &mut memory, "SetLayout", &[src, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, preserved]);
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 0, 2, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 2, W)[11..16], [WHITE, 1, 2, 3, 4], "reflected twice, the mirror image");
    // ... StretchBlt does not: the source's reflected picture kept, one
    // to the left.
    gdi(&ctx, &mut memory, "StretchBlt", &[hdc, 0, 3, 8, 1, src, 0, 0, 4, 1, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 3, W)[6..16], [WHITE, 4, 4, 3, 3, 2, 2, 1, 1, WHITE]);
}

#[test]
fn a_mirrored_source_is_read_from_its_mirror_image() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let src = source(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[src, LAYOUT_RTL]);
    let hdc = memory_dc(&ctx, &mut memory, W);
    // Logical [0, 2) of the source is its pixels 3 and 2, reflected.
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 0, 0, 2, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 0, W)[..3], [4, 3, WHITE]);
}

#[test]
fn stretch_di_bits_is_mirrored_and_reflected() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let hdc = memory_dc(&ctx, &mut memory, W);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    // A 2 x 1 32-bit top-down DIB: blue, green.
    let mut info = vec![0u8; 40];
    info[0..4].copy_from_slice(&40u32.to_le_bytes());
    info[4..8].copy_from_slice(&2i32.to_le_bytes());
    info[8..12].copy_from_slice(&(-1i32).to_le_bytes());
    info[12..14].copy_from_slice(&1u16.to_le_bytes());
    info[14..16].copy_from_slice(&32u16.to_le_bytes());
    let _ = memory.write_bytes(0x800, &info);
    let _ = memory.write_bytes(0x900, &[0xFF, 0, 0, 0, 0, 0xFF, 0, 0]);
    gdi(&ctx, &mut memory, "StretchDIBits", &[hdc, 0, 0, 2, 1, 0, 0, 2, 1, 0x900, 0x800, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 0, W)[13..16], [WHITE, 0xFF00, 0xFF_0000], "green, then blue at the right");
    // The runs: LAYOUT_BITMAPORIENTATIONPRESERVED changes nothing for
    // StretchDIBits ("KBGR" at 186..189 with and without it).
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED]);
    gdi(&ctx, &mut memory, "StretchDIBits", &[hdc, 0, 1, 2, 1, 0, 0, 2, 1, 0x900, 0x800, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 1, W)[13..16], [WHITE, 0xFF00, 0xFF_0000]);
    // SetDIBitsToDevice covers the mirror image and never reflects
    // ("RGBK" at 186..189, with the flag and without).
    for (y, layout) in [(2, LAYOUT_RTL), (3, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED)] {
        gdi(&ctx, &mut memory, "SetLayout", &[hdc, layout]);
        gdi(&ctx, &mut memory, "SetDIBitsToDevice", &[hdc, 1, y, 2, 1, 0, 0, 0, 1, 0x900, 0x800, 0]);
        assert_eq!(&row(&ctx, &mut memory, hdc, y as i32, W)[12..16], [WHITE, 0xFF_0000, 0xFF00, WHITE], "blue, then green, at [13, 15)");
    }
}

/// An 8 x 1 source, the oracle's RGBKCMY?: pixels 1 to 8.
fn source8(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let hdc = memory_dc(ctx, memory, 8);
    for x in 0..8 {
        gdi(ctx, memory, "SetPixel", &[hdc, x, 0, x + 1]);
    }
    hdc
}

/// Where a row's pixels that are not white start, and what they are.
fn painted(row: &[u32]) -> (usize, Vec<u32>) {
    let at = row.iter().position(|&p| p != WHITE).unwrap_or(0);
    (at, row[at..].iter().copied().take_while(|&p| p != WHITE).collect())
}

/// #842: StretchBlt with extents of either sign, as Windows Server 2022
/// and 2025 place them (run 50324295889; there the DC was 200 wide, here
/// 32: 168 less on a mirrored one). B, K, C, M, Y are 3 to 7.
#[test]
fn stretch_blt_places_negative_extents_as_windows_does() {
    const WIDE: i32 = 32;
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let src = source8(&ctx, &mut memory);
    let blt = |memory: &mut Sparse, layout: u32, (x, w): (i32, i32), (sx, sw): (i32, i32)| {
        let hdc = memory_dc(&ctx, memory, WIDE);
        gdi(&ctx, memory, "SetLayout", &[hdc, layout]);
        assert_eq!(gdi(&ctx, memory, "StretchBlt", &[hdc, x as u32, 0, w as u32, 1, src, sx as u32, 0, sw as u32, 1, 0x00CC_0020]), 1);
        painted(&row(&ctx, memory, hdc, 0, WIDE))
    };
    // Unmirrored.
    assert_eq!(blt(&mut memory, 0, (10, 8), (2, 4)), (10, vec![3, 3, 4, 4, 5, 5, 6, 6]));
    assert_eq!(blt(&mut memory, 0, (18, -8), (2, 4)), (11, vec![6, 6, 5, 5, 4, 4, 3, 3]), "[11, 19), reflected");
    assert_eq!(blt(&mut memory, 0, (10, 8), (6, -4)), (10, vec![7, 7, 6, 6, 5, 5, 4, 4]), "the source's [3, 7), reflected");
    assert_eq!(blt(&mut memory, 0, (18, -8), (6, -4)), (11, vec![4, 4, 5, 5, 6, 6, 7, 7]), "both: not reflected");
    assert_eq!(blt(&mut memory, 0, (14, -4), (2, 4)), (11, vec![6, 5, 4, 3]));
    assert_eq!(blt(&mut memory, 0, (10, 4), (6, -4)), (10, vec![7, 6, 5, 4]));
    assert_eq!(blt(&mut memory, 0, (14, -4), (6, -4)), (10, vec![3, 4, 5, 6]), "the same extents, a copy: [10, 14) from [2, 6)");
    // Mirrored: 18, -8 is BBKKCCMM at 181 of 200; 10, 4 from 6, -4 the
    // copy BKCM at 185; 10, 1 from 2, -1 is G at 188.
    assert_eq!(blt(&mut memory, LAYOUT_RTL, (18, -8), (2, 4)), (13, vec![3, 3, 4, 4, 5, 5, 6, 6]));
    assert_eq!(blt(&mut memory, LAYOUT_RTL, (10, 8), (2, 4)), (14, vec![6, 6, 5, 5, 4, 4, 3, 3]), "the mirror image, reflected");
    assert_eq!(blt(&mut memory, LAYOUT_RTL, (10, 4), (6, -4)), (17, vec![3, 4, 5, 6]));
    assert_eq!(blt(&mut memory, LAYOUT_RTL, (10, 1), (2, -1)), (20, vec![2]));
    // With LAYOUT_BITMAPORIENTATIONPRESERVED: MMCCKKBB at 182, and
    // 10, -1 from 2, 1 is B at 190.
    let preserved = LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED;
    assert_eq!(blt(&mut memory, preserved, (18, -8), (2, 4)), (14, vec![6, 6, 5, 5, 4, 4, 3, 3]));
    assert_eq!(blt(&mut memory, preserved, (10, -1), (2, 1)), (22, vec![3]));
    assert_eq!(blt(&mut memory, preserved, (10, 8), (2, 4)), (13, vec![3, 3, 4, 4, 5, 5, 6, 6]), "kept, ending at the mirrored point");
    // The flag on a mirrored source never matters: its [0, 4), the
    // last four pixels, reflected, to an unmirrored DC.
    for layout in [LAYOUT_RTL, preserved] {
        gdi(&ctx, &mut memory, "SetLayout", &[src, layout]);
        assert_eq!(blt(&mut memory, 0, (0, 8), (0, 4)), (0, vec![8, 8, 7, 7, 6, 6, 5, 5]));
    }
}

/// #842: the rule along either axis, and StretchDIBits' source.
#[test]
fn stretch_rects_and_dib_sources_follow_the_rule_along_y_too() {
    // Different extents: a negative one covers [x + e + 1, x + 1).
    let (to, from) = stretch_rects((50, 18, 1, -8), (0, 2, 1, 4));
    assert_eq!((to.normalized(), from), (Rect::new(50, 11, 51, 19), Rect::new(0, 2, 1, 6)));
    let (to, from) = stretch_rects((50, 10, 1, 8), (0, 6, 1, -4));
    assert_eq!((to, from.normalized()), (Rect::new(50, 10, 51, 18), Rect::new(0, 3, 1, 7)));
    // The same both ways: [x + e, x), a copy.
    let (to, from) = stretch_rects((50, 14, 1, -4), (0, 6, 1, -4));
    assert_eq!((to.normalized(), from.normalized()), (Rect::new(50, 10, 51, 14), Rect::new(0, 2, 1, 6)));
    // One axis the same and the other not: no copy (taken so).
    let (to, _) = stretch_rects((14, 0, -4, 2), (6, 0, -4, 1));
    assert_eq!(to.normalized(), Rect::new(11, 0, 15, 2));
    // StretchDIBits of a DIB 8 high: ySrc from the bottom (2 for 1 is
    // row 5; 2 for 4 rows 2..6), a negative extent one further on (6
    // for -4 is rows 3..7 backwards: from 7 for -4).
    assert_eq!(dib_source(8, (0, 1), (2, 1)), (0, 5));
    assert_eq!(dib_source(8, (0, 1), (2, 4)), (0, 2));
    assert_eq!(dib_source(8, (0, 1), (6, -4)), (0, 7));
    assert_eq!(dib_source(8, (0, 1), (2, -1)), (0, 8), "row 7");
    assert_eq!(dib_source(1, (6, -4), (0, 1)), (7, 0), "pixels 3..7 backwards");
    // The source's rows a blit reads (a DIB section's are fetched): a
    // negative extent's one further on.
    assert_eq!((super::super::source_rows(2, 4), super::super::source_rows(6, -4)), ((2, 6), (2, 7)));
}

/// #842: StretchDIBits with negative extents (run 50324295889): on an
/// unmirrored DC 14, -4 from 6, -4 is KCMY at 11 (never a copy) and
/// 18, -8 from 2, 4 MMCCKKBB at 11; on a mirrored DC 200 wide 18, -8 is
/// BBKKCCMM at 182 and 10, -1 from 2, 1 B at 190, with
/// LAYOUT_BITMAPORIENTATIONPRESERVED too. It answers the DIB's height.
#[test]
fn stretch_di_bits_places_negative_extents_as_windows_does() {
    const WIDE: i32 = 32;
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let mut info = vec![0u8; 40];
    info[0..4].copy_from_slice(&40u32.to_le_bytes());
    info[4..8].copy_from_slice(&8i32.to_le_bytes());
    info[8..12].copy_from_slice(&(-1i32).to_le_bytes());
    info[12..14].copy_from_slice(&1u16.to_le_bytes());
    info[14..16].copy_from_slice(&32u16.to_le_bytes());
    let _ = memory.write_bytes(0x800, &info);
    let bits: Vec<u8> = (1..=8u8).flat_map(|v| [0, 0, v, 0]).collect();
    let _ = memory.write_bytes(0x900, &bits);
    let dib = |memory: &mut Sparse, layout: u32, (x, w): (i32, i32), (sx, sw): (i32, i32)| {
        let hdc = memory_dc(&ctx, memory, WIDE);
        gdi(&ctx, memory, "SetLayout", &[hdc, layout]);
        assert_eq!(gdi(&ctx, memory, "StretchDIBits", &[hdc, x as u32, 0, w as u32, 1, sx as u32, 0, sw as u32, 1, 0x900, 0x800, 0, 0x00CC_0020]), 1, "the DIB's scan lines");
        painted(&row(&ctx, memory, hdc, 0, WIDE))
    };
    assert_eq!(dib(&mut memory, 0, (10, 8), (2, 4)), (10, vec![3, 3, 4, 4, 5, 5, 6, 6]));
    assert_eq!(dib(&mut memory, 0, (18, -8), (2, 4)), (11, vec![6, 6, 5, 5, 4, 4, 3, 3]));
    assert_eq!(dib(&mut memory, 0, (10, 8), (6, -4)), (10, vec![7, 7, 6, 6, 5, 5, 4, 4]));
    assert_eq!(dib(&mut memory, 0, (14, -4), (6, -4)), (11, vec![4, 5, 6, 7]));
    for layout in [LAYOUT_RTL, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED] {
        assert_eq!(dib(&mut memory, layout, (18, -8), (2, 4)), (14, vec![3, 3, 4, 4, 5, 5, 6, 6]));
        assert_eq!(dib(&mut memory, layout, (10, -1), (2, 1)), (22, vec![3]));
        assert_eq!(dib(&mut memory, layout, (10, 8), (2, 4)), (14, vec![6, 6, 5, 5, 4, 4, 3, 3]), "the mirror image, reflected");
    }
}

/// The System font's "Hi" drawn on a W2 x H2 DC at x, as it is in memory.
const W2: i32 = 80;
const H2: i32 = 20;

fn text_dc(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, W2 as u32, H2 as u32]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    let system = gdi(ctx, memory, "GetStockObject", &[13]);
    gdi(ctx, memory, "SelectObject", &[hdc, system]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, W2 as u32, H2 as u32, 0x00FF_0062]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    hdc
}

fn text_shot(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<Vec<u32>> {
    (0..H2).map(|y| row(ctx, memory, hdc, y, W2)).collect()
}

/// The inked columns of a picture.
fn columns(shot: &[Vec<u32>]) -> (usize, usize) {
    let all: Vec<usize> = shot.iter().flat_map(|row| inked(row)).collect();
    (*all.iter().min().unwrap(), *all.iter().max().unwrap())
}

/// `shot` moved `by` columns (what leaves the picture is lost).
fn moved(shot: &[Vec<u32>], by: i32) -> Vec<Vec<u32>> {
    shot.iter()
        .map(|row| {
            let mut out = vec![WHITE; row.len()];
            for (x, &p) in row.iter().enumerate() {
                let to = x as i32 + by;
                if (0..row.len() as i32).contains(&to) {
                    out[to as usize] = p;
                }
            }
            out
        })
        .collect()
}

/// The runs: a run an unmirrored DC puts at logical [l, l + w) is the
/// device's [W - 1 - l - w, W - 1 - l): it *ends at l's mirrored point*,
/// one to the left of the mirror image (TextOutW at 10 of 200, 37 wide:
/// 153..189; TA_RIGHT at 200 starts at -1, its first column lost).
#[test]
fn text_is_drawn_left_to_right_ending_at_the_mirrored_point() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x300, b"Hi");
    // Unmirrored, for the picture and the width.
    let plain = text_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "TextOutA", &[plain, 0, 0, 0x300, 2]);
    let expected = text_shot(&ctx, &mut memory, plain);
    gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[plain, 0x300, 2, 0x400]);
    let width = i32::from_le_bytes(memory.read_bytes(0x400, 4).unwrap().try_into().unwrap());
    let drawn = |memory: &mut Sparse, align: u32, x: i32| {
        let hdc = text_dc(&ctx, memory);
        gdi(&ctx, memory, "SetLayout", &[hdc, LAYOUT_RTL]);
        gdi(&ctx, memory, "SetTextAlign", &[hdc, align]);
        gdi(&ctx, memory, "TextOutA", &[hdc, x as u32, 0, 0x300, 2]);
        text_shot(&ctx, memory, hdc)
    };
    // TA_LEFT at logical 5: [W2 - 1 - 5 - width, W2 - 1 - 5), not reflected.
    assert_eq!(drawn(&mut memory, 0, 5), moved(&expected, W2 - 1 - 5 - width), "the same picture, ending at the mirrored point");
    // TA_RIGHT starts the run at the mirrored point: at W2 - 1 the
    // device's 0, at W2 the device's -1.
    assert_eq!(drawn(&mut memory, 2, W2 - 1), expected);
    assert_eq!(drawn(&mut memory, 2, W2), moved(&expected, -1));
    // TA_CENTER: half the width (rounded down) before the mirrored point
    // (widths 37 and 34 at 100 of 200 start at 81 and 82; 11 at 94).
    assert_eq!(drawn(&mut memory, 6, 40), moved(&expected, W2 - 1 - 40 - width / 2));
    assert_eq!(mirrored_run_left(6, 99, 37), 81);
    assert_eq!(mirrored_run_left(6, 99, 34), 82);
    assert_eq!(mirrored_run_left(6, 99, 11), 94);
    assert_eq!(mirrored_run_left(0, 189, 37), 152, "TA_LEFT at 10: ink from 153 with the bearing");
    assert_eq!(mirrored_run_left(2, -1, 37), -1, "TA_RIGHT at 200");
    // TA_UPDATECP moves the current position forward in logical units.
    let update = text_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[update, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[update, 1]);
    gdi(&ctx, &mut memory, "MoveToEx", &[update, 3, 0, 0]);
    gdi(&ctx, &mut memory, "TextOutA", &[update, 0, 0, 0x300, 2]);
    gdi(&ctx, &mut memory, "GetCurrentPositionEx", &[update, 0x480]);
    assert_eq!(i32::from_le_bytes(memory.read_bytes(0x480, 4).unwrap().try_into().unwrap()), 3 + width);
}

/// The runs: an OPAQUE background is one wider than its run, covering
/// the mirrored point too (TextOutW at 10, 37 wide: 152..189 of 200,
/// where the run is 152..188); ETO_OPAQUE's rectangle is a rectangle,
/// the mirror image ([20, 80) is 120..179).
#[test]
fn an_opaque_background_covers_the_mirrored_point_and_an_eto_rectangle_is_the_mirror_image() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x300, b"Hi");
    let background = |memory: &mut Sparse, layout: u32| {
        let hdc = text_dc(&ctx, memory);
        gdi(&ctx, memory, "SetLayout", &[hdc, layout]);
        gdi(&ctx, memory, "SetBkMode", &[hdc, 2]);
        gdi(&ctx, memory, "SetBkColor", &[hdc, 0x00FF_FF00]);
        gdi(&ctx, memory, "TextOutA", &[hdc, 5, 0, 0x300, 2]);
        gdi(&ctx, memory, "GetTextExtentPoint32A", &[hdc, 0x300, 2, 0x400]);
        let width = i32::from_le_bytes(memory.read_bytes(0x400, 4).unwrap().try_into().unwrap());
        (columns(&text_shot(&ctx, memory, hdc)), width as usize)
    };
    let ((left, right), width) = background(&mut memory, 0);
    assert_eq!((left, right), (5, 5 + width - 1), "unmirrored: its run");
    let ((left, right), width) = background(&mut memory, LAYOUT_RTL);
    let w2 = W2 as usize;
    assert_eq!((left, right), (w2 - 1 - 5 - width, w2 - 1 - 5), "the run and the mirrored point");
    // ExtTextOut(ETO_OPAQUE) with no text: [2, 6) fills [W2 - 6, W2 - 2).
    let hdc = text_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetBkColor", &[hdc, 0x00FF_FF00]);
    for (at, value) in [(0x600, 2), (0x604, 0), (0x608, 6), (0x60C, 3)] {
        let _ = memory.write_u32(at, value);
    }
    gdi(&ctx, &mut memory, "ExtTextOutA", &[hdc, 0, 0, 2, 0x600, 0x300, 0, 0]);
    assert_eq!(columns(&text_shot(&ctx, &mut memory, hdc)), (w2 - 6, w2 - 3));
}

#[test]
fn truetype_text_is_not_reflected_either() {
    let db = crate::win32::fonts::db();
    if db.family_index("DejaVu Sans").is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let font = |memory: &mut Sparse| {
        let mut logfont = vec![0u8; 60];
        logfont[..4].copy_from_slice(&(-14i32).to_le_bytes());
        logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
        logfont[26] = 3; // NONANTIALIASED_QUALITY
        logfont[28..39].copy_from_slice(b"DejaVu Sans");
        let _ = memory.write_bytes(0x200, &logfont);
        gdi(&ctx, memory, "CreateFontIndirectA", &[0x200])
    };
    let units: Vec<u8> = "Lb".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x300, &units);
    let plain = text_dc(&ctx, &mut memory);
    let tt = font(&mut memory);
    gdi(&ctx, &mut memory, "SelectObject", &[plain, tt]);
    gdi(&ctx, &mut memory, "TextOutW", &[plain, 0, 0, 0x300, 2]);
    let expected = text_shot(&ctx, &mut memory, plain);
    let mirrored = text_dc(&ctx, &mut memory);
    let tt = font(&mut memory);
    gdi(&ctx, &mut memory, "SelectObject", &[mirrored, tt]);
    gdi(&ctx, &mut memory, "SetLayout", &[mirrored, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[mirrored, 2]); // TA_RIGHT
    // (At W2 - 1: its mirrored point is the device's 0, where TA_RIGHT
    // starts the run, #828.)
    gdi(&ctx, &mut memory, "TextOutW", &[mirrored, (W2 - 1) as u32, 0, 0x300, 2]);
    let shot = text_shot(&ctx, &mut memory, mirrored);
    assert_eq!(columns(&shot), columns(&expected));
    assert_eq!(shot, expected, "'L' then 'b', as unmirrored");
}

#[test]
fn a_layoutrtl_windows_dc_is_mirrored_in_its_client_width_and_its_children_inherit() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (top, child, plain) = (0x1_0010, 0x1_0020, 0x1_0030);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 40, height: 10, style: 0x8000_0000, ex_style: WS_EX_LAYOUTRTL, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: plain, width: 40, height: 10, style: 0x8000_0000, visible: true, ..Default::default() });
        crate::win32::user::ensure_surface(&mut shared, top);
    }
    let hdc = call(&ctx, &mut memory, "USER32.dll", "GetDC", &[top]);
    assert_eq!(gdi(&ctx, &mut memory, "GetLayout", &[hdc]), LAYOUT_RTL);
    let width = crate::win32::user::dc_width(&ctx.shared.borrow().gui, top, true).unwrap();
    gdi(&ctx, &mut memory, "SetPixel", &[hdc, 0, 0, 0xFF]);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[hdc, (width - 1) as u32, 0]), 0xFF, "logical 0 at the client's right");
    let plain_dc = call(&ctx, &mut memory, "USER32.dll", "GetDC", &[plain]);
    assert_eq!(gdi(&ctx, &mut memory, "GetLayout", &[plain_dc]), 0);
    let _ = child;
    // Children: WS_EX_LAYOUTRTL from a mirrored parent, unless it says
    // WS_EX_NOINHERITLAYOUT; owned windows never.
    const WS_CHILD: u32 = 0x4000_0000;
    assert_eq!(inherited_ex_style(0, WS_CHILD, Some(WS_EX_LAYOUTRTL)), WS_EX_LAYOUTRTL);
    assert_eq!(inherited_ex_style(0, WS_CHILD, Some(WS_EX_LAYOUTRTL | WS_EX_NOINHERITLAYOUT)), 0);
    assert_eq!(inherited_ex_style(0, 0x8000_0000, Some(WS_EX_LAYOUTRTL)), 0, "an owned popup");
    assert_eq!(inherited_ex_style(0, WS_CHILD, Some(0)), 0);
    assert_eq!(inherited_ex_style(0, WS_CHILD, None), 0);
}

#[test]
fn the_text_frame_moves_the_point_to_the_mirrored_one_and_back() {
    let mut attrs = DcAttrs { layout: LAYOUT_RTL, layout_width: 100, ..DcAttrs::default() };
    assert_eq!(attrs.text_point(10, 7), (89, 7), "the mirrored point's device x, unmirrored");
    assert_eq!(attrs.text_point(89, 7), (10, 7), "its own inverse");
    attrs.window_org = (3, 0);
    attrs.viewport_org = (5, 0);
    let (x, _) = attrs.text_point(10, 0);
    let mut ltr = attrs.clone();
    ltr.layout = 0;
    assert_eq!(ltr.lp_to_dp(x, 0).0, attrs.lp_to_dp(10, 0).0);
    let (frame, fx, fy) = attrs.text_frame(10, 0);
    assert!(!frame.mirrored());
    assert_eq!((fx, fy), (x, 0));
    assert_eq!(frame.text_align, 2, "TA_LEFT is drawn as TA_RIGHT");
    assert_eq!(flip_align(2), 0);
    assert_eq!(flip_align(6), 6, "TA_CENTER stays");
    assert_eq!(flip_align(24 | 1), 24 | 1 | 2, "baseline and TA_UPDATECP kept");
    // An unmirrored DC's frame is itself.
    let plain = DcAttrs::default();
    assert_eq!(plain.text_frame(4, 5).1, 4);
}

/// #1387: GM_COMPATIBLE lays TrueType text out upright and unmirrored
/// where its mapping flips x, or y with a font not made on a scaled
/// device; GM_ADVANCED's flips mirror it (`ttfont::device_flip`), and a
/// DC that neither flips nor turns draws it as it is.
#[test]
fn gm_compatible_draws_text_upright_where_its_mapping_flips() {
    let mapped = |window: (i32, i32), viewport: (i32, i32), advanced: bool| DcAttrs { map_mode: 8, window_ext: window, viewport_ext: viewport, advanced, ..DcAttrs::default() };
    assert!(flips_upright(&mapped((1, 1), (-1, 1), false), false));
    assert!(flips_upright(&mapped((1, 1), (1, -1), false), false));
    assert!(flips_upright(&mapped((1, 1), (-2, 1), false), true), "x flipped, a font made on the device");
    assert!(!flips_upright(&mapped((1, 1), (2, -2), false), true), "y alone with a device font: drawn upright already");
    assert!(!flips_upright(&mapped((1, 1), (-1, 1), true), false), "GM_ADVANCED mirrors it");
    assert!(!flips_upright(&mapped((1, 1), (1, 1), false), false));
    assert!(!flips_upright(&DcAttrs::default(), false));
}

#[test]
fn rectangles_and_regions_map_to_their_mirror_image_and_back() {
    let attrs = DcAttrs { layout: LAYOUT_RTL, layout_width: 100, ..DcAttrs::default() };
    let rect = attrs.rect_to_dp(10, 1, 30, 2);
    assert_eq!((rect.left, rect.top, rect.right, rect.bottom), (70, 1, 90, 2));
    let back = attrs.rect_to_lp(rect);
    assert_eq!((back.left, back.right), (10, 30));
    let region = attrs.mirror_region(&Region::from_rect(Rect::new(0, 0, 10, 5)));
    let b = region.bounds();
    assert_eq!((b.left, b.right), (90, 100));
    // gdipath's points (paths, TrueType outlines) too.
    let (x, _) = crate::win32::gdipath::to_device(&attrs, 10.0, 0.0);
    assert_eq!(x, 89.0);
}

/// #811: DrawText in a bitmap face (what a button, a label and an edit
/// in the System font draw with) on a mirrored DC: its line is not run
/// off the DC's right edge from the mirrored point; DT_RIGHT at the
/// device's left; a prefix's underline under its letter. And #828, the
/// runs: DrawText's line is the exact mirror image of an unmirrored
/// DC's, one to the right of where TextOut at the rectangle's left puts
/// it (DT_LEFT in [20, 120) of 200, 37 wide: 143..179, TextOut at 20:
/// 142..178).
#[test]
fn draw_text_in_a_bitmap_face_lays_its_line_out_mirrored() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x300, b"Hi");
    let _ = memory.write_bytes(0x320, b"&Hi");
    for (at, value) in [(0x600, 0), (0x604, 0), (0x608, W2), (0x60C, H2)] {
        let _ = memory.write_u32(at, value as u32);
    }
    let mirrored = |ctx: &ApiContext, memory: &mut Sparse| {
        let hdc = text_dc(ctx, memory);
        gdi(ctx, memory, "SetLayout", &[hdc, LAYOUT_RTL]);
        hdc
    };
    const DT_RIGHT: u32 = 0x2;
    const DT_SINGLELINE: u32 = 0x20;
    // DT_LEFT: the device's right, one right of TextOut's TA_LEFT at
    // logical 0 (TextOut's at -1).
    let by_text_out = mirrored(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "TextOutA", &[by_text_out, (-1i32) as u32, 0, 0x300, 2]);
    let expected = text_shot(&ctx, &mut memory, by_text_out);
    let left = mirrored(&ctx, &mut memory);
    call(&ctx, &mut memory, "USER32.dll", "DrawTextA", &[left, 0x300, 2, 0x600, DT_SINGLELINE]);
    let shot = text_shot(&ctx, &mut memory, left);
    assert_eq!(columns(&shot), columns(&expected));
    assert_eq!(shot, expected);
    assert!(columns(&shot).1 >= (W2 - 3) as usize, "at the right: {:?}", columns(&shot));
    // DT_RIGHT: an unmirrored DC's DT_LEFT picture.
    let plain = text_dc(&ctx, &mut memory);
    call(&ctx, &mut memory, "USER32.dll", "DrawTextA", &[plain, 0x300, 2, 0x600, DT_SINGLELINE]);
    let right = mirrored(&ctx, &mut memory);
    call(&ctx, &mut memory, "USER32.dll", "DrawTextA", &[right, 0x300, 2, 0x600, DT_SINGLELINE | DT_RIGHT]);
    assert_eq!(text_shot(&ctx, &mut memory, right), text_shot(&ctx, &mut memory, plain));
    // "&Hi": the underline under the H: the unmirrored picture (line and
    // underline) moved to the mirrored place, not reflected.
    let plain_prefixed = text_dc(&ctx, &mut memory);
    call(&ctx, &mut memory, "USER32.dll", "DrawTextA", &[plain_prefixed, 0x320, 3, 0x600, DT_SINGLELINE]);
    let unmirrored = text_shot(&ctx, &mut memory, plain_prefixed);
    gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[plain_prefixed, 0x300, 2, 0x400]);
    let width = i32::from_le_bytes(memory.read_bytes(0x400, 4).unwrap().try_into().unwrap());
    let shift = (W2 - width) as usize;
    let moved: Vec<Vec<u32>> = unmirrored
        .iter()
        .map(|row| {
            let mut out = vec![WHITE; W2 as usize];
            for (x, &p) in row.iter().enumerate().take(width as usize) {
                out[x + shift] = p;
            }
            out
        })
        .collect();
    let prefixed = mirrored(&ctx, &mut memory);
    call(&ctx, &mut memory, "USER32.dll", "DrawTextA", &[prefixed, 0x320, 3, 0x600, DT_SINGLELINE]);
    assert_eq!(text_shot(&ctx, &mut memory, prefixed), moved);
}

/// DrawText's prefix underline on a mirrored DC (#820): "&Hi" at logical
/// [5, ...) is drawn left to right where its run lies mirrored, and the
/// underline goes under the H there, as on an unmirrored DC moved by the
/// same shift: the picture is the unmirrored one's, moved.
#[test]
fn a_prefix_underline_follows_the_mirrored_run() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x300, b"&Hi");
    let _ = memory.write_bytes(0x310, b"Hi");
    let rect = |memory: &mut Sparse, left: i32| {
        let bytes: Vec<u8> = [left, 0, W2, H2].iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x500, &bytes);
    };
    let plain = text_dc(&ctx, &mut memory);
    rect(&mut memory, 0);
    call(&ctx, &mut memory, "USER32.dll", "DrawTextA", &[plain, 0x300, 3, 0x500, 0x20]);
    let expected = text_shot(&ctx, &mut memory, plain);
    gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[plain, 0x310, 2, 0x400]);
    let width = i32::from_le_bytes(memory.read_bytes(0x400, 4).unwrap().try_into().unwrap());
    gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[plain, 0x310, 1, 0x400]);
    let h = i32::from_le_bytes(memory.read_bytes(0x400, 4).unwrap().try_into().unwrap());
    // The underline is H's: some row is inked across [0, h) alone.
    assert!(expected.iter().any(|row| inked(row) == (0..h as usize).collect::<Vec<_>>()), "underlined H");
    let mirrored = text_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[mirrored, LAYOUT_RTL]);
    rect(&mut memory, 5);
    call(&ctx, &mut memory, "USER32.dll", "DrawTextA", &[mirrored, 0x300, 3, 0x500, 0x20]);
    let shift = (W2 - 5 - width) as usize;
    let moved: Vec<Vec<u32>> = expected.iter().map(|row| {
        let mut out = vec![WHITE; W2 as usize];
        for (x, &p) in row.iter().enumerate().take(width as usize) {
            out[x + shift] = p;
        }
        out
    }).collect();
    assert_eq!(text_shot(&ctx, &mut memory, mirrored), moved);
}

/// #843: a mirrored DC's text is a right-to-left paragraph: what has no
/// direction of its own (a trailing space, a colon) goes to the left of
/// the letters, with lpDx's cells too. Windows Server 2022 and 2025
/// (the MIRROR guest's runs 50324295889 and 50333635996), the System
/// font on a DC 200 wide, the first inked column: "Hi" (14 wide) at
/// logical 10 is at 176, "Hi " (18) at 176 too and " Hi" at 172; with
/// TA_RTLREADING (left to right again) "Hi " at 172 and " Hi" at 176;
/// "Hi " in cells of 20 at 150.
#[test]
fn a_mirrored_dcs_text_is_a_right_to_left_paragraph() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(&ctx, &mut memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 200, 20]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, bitmap]);
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    gdi(&ctx, &mut memory, "SelectObject", &[hdc, system]);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    let first = |memory: &mut Sparse, text: &str, align: u32, cells: bool| {
        gdi(&ctx, memory, "SetLayout", &[hdc, 0]);
        gdi(&ctx, memory, "PatBlt", &[hdc, 0, 0, 200, 20, 0x00FF_0062]);
        gdi(&ctx, memory, "SetLayout", &[hdc, LAYOUT_RTL]);
        gdi(&ctx, memory, "SetTextAlign", &[hdc, align]);
        let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_bytes(0x7000_0200, &units);
        let _ = memory.write_bytes(0x7000_0300, &[20u32, 20, 20].iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>());
        let length = text.len() as u32;
        if cells {
            gdi(&ctx, memory, "ExtTextOutW", &[hdc, 10, 2, 0, 0, 0x7000_0200, length, 0x7000_0300]);
        } else {
            gdi(&ctx, memory, "TextOutW", &[hdc, 10, 2, 0x7000_0200, length]);
        }
        gdi(&ctx, memory, "SetLayout", &[hdc, 0]);
        let found = (0..200u32).find(|&x| (0..20u32).any(|y| gdi(&ctx, memory, "GetPixel", &[hdc, x, y]) != WHITE));
        gdi(&ctx, memory, "SetLayout", &[hdc, LAYOUT_RTL]);
        found
    };
    const TA_RTLREADING: u32 = 0x100;
    assert_eq!(first(&mut memory, "Hi", 0, false), Some(176));
    assert_eq!(first(&mut memory, "Hi ", 0, false), Some(176), "the space at the left of the letters");
    assert_eq!(first(&mut memory, " Hi", 0, false), Some(172));
    assert_eq!(first(&mut memory, "Hi ", TA_RTLREADING, false), Some(172), "left to right again");
    assert_eq!(first(&mut memory, " Hi", TA_RTLREADING, false), Some(176));
    assert_eq!(first(&mut memory, "Hi ", 0, true), Some(150), "the space's cell at the left");
    // TextOutA too.
    let _ = memory.write_bytes(0x7000_0200, b"Hi ");
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, 0]);
    gdi(&ctx, &mut memory, "PatBlt", &[hdc, 0, 0, 200, 20, 0x00FF_0062]);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[hdc, 0]);
    gdi(&ctx, &mut memory, "TextOutA", &[hdc, 10, 2, 0x7000_0200, 3]);
    assert_eq!(inked(&row(&ctx, &mut memory, hdc, 8, 200)).first(), Some(&176));
}

/// #845: a run that needs a linked font beside the bitmap face ("Hi" and
/// a Cyrillic letter in the System font) has the same OPAQUE background
/// as a single-font run: one wider on a mirrored DC, covering the
/// mirrored point too.
#[test]
fn a_mixed_font_runs_opaque_background_covers_the_mirrored_point_too() {
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let units: Vec<u8> = "Hi\u{416}".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x7000_0300, &units);
    let background = |memory: &mut Sparse, layout: u32| {
        let hdc = text_dc(&ctx, memory);
        gdi(&ctx, memory, "SetLayout", &[hdc, layout]);
        gdi(&ctx, memory, "SetBkMode", &[hdc, 2]);
        gdi(&ctx, memory, "SetBkColor", &[hdc, 0x00FF_FF00]);
        gdi(&ctx, memory, "TextOutW", &[hdc, 5, 0, 0x7000_0300, 3]);
        gdi(&ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x7000_0300, 3, 0x7000_0400]);
        let width = i32::from_le_bytes(memory.read_bytes(0x7000_0400, 4).unwrap().try_into().unwrap());
        (columns(&text_shot(&ctx, memory, hdc)), width as usize)
    };
    let ((left, right), width) = background(&mut memory, 0);
    assert_eq!((left, right), (5, 5 + width - 1), "unmirrored: its run");
    let ((left, right), width) = background(&mut memory, LAYOUT_RTL);
    let w2 = W2 as usize;
    assert_eq!((left, right), (w2 - 1 - 5 - width, w2 - 1 - 5), "the run and the mirrored point");
}

/// #863: which source pixels BitBlt, StretchBlt and StretchDIBits put on
/// each destination pixel. `testdata/blt863-windows.txt` is what
/// scripts/windows-oracle/blt863.c printed on Windows Server 2025
/// (10.0.26100.34034; Server 2022 and the 32-bit build printed the very
/// same; GitHub Actions run 50361996015 of bkielbasa/otw), thinned to a
/// quarter. Every line is a call and the row or column it painted, each
/// pixel named by the source pixels it is made of (the sources' colours
/// have one bit clear, or for WHITEONBLACK one bit set); here the same
/// calls are made of OTW and must give the same lines.
mod blt863 {
    use super::*;

    const ORACLE: &str = include_str!("../../testdata/blt863-windows.txt");
    const DW: i32 = 64;
    const DH: i32 = 48;
    const UNTOUCHED: u32 = 0x55_5555;
    const SRCCOPY: u32 = 0x00CC_0020;

    struct Bench {
        ctx: ApiContext,
        memory: Sparse,
        dc: u32,
        across: u32,
        down: u32,
        square: u32,
        or_mode: Option<bool>,
    }

    fn bitmap_dc(ctx: &ApiContext, memory: &mut Sparse, w: i32, h: i32) -> u32 {
        let _ = memory.write_bytes(0x100, b"DISPLAY\0");
        let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
        let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
        let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, w as u32, h as u32]);
        gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
        hdc
    }

    impl Bench {
        fn new() -> Self {
            let ctx = ApiContext::default();
            let mut memory = Sparse::new(4);
            let dc = bitmap_dc(&ctx, &mut memory, DW, DH);
            brush(&ctx, &mut memory, dc, UNTOUCHED);
            let across = bitmap_dc(&ctx, &mut memory, 16, 1);
            let down = bitmap_dc(&ctx, &mut memory, 1, 16);
            let square = bitmap_dc(&ctx, &mut memory, 4, 4);
            // StretchDIBits' DIB: 16 x 1, 32 bits, top-down.
            let mut info = vec![0u8; 40];
            info[0..4].copy_from_slice(&40u32.to_le_bytes());
            info[4..8].copy_from_slice(&16i32.to_le_bytes());
            info[8..12].copy_from_slice(&(-1i32).to_le_bytes());
            info[12..14].copy_from_slice(&1u16.to_le_bytes());
            info[14..16].copy_from_slice(&32u16.to_le_bytes());
            let _ = memory.write_bytes(0x800, &info);
            Bench { ctx, memory, dc, across, down, square, or_mode: None }
        }

        fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
            gdi(&self.ctx, &mut self.memory, name, args)
        }

        /// The sources' colours: pixel i all bits but bit i, or bit i
        /// alone.
        fn colours(&mut self, or_mode: bool) {
            if self.or_mode == Some(or_mode) {
                return;
            }
            self.or_mode = Some(or_mode);
            let (across, down, square) = (self.across, self.down, self.square);
            let mut bits = Vec::new();
            for i in 0..16u32 {
                let colour = if or_mode { 1 << i } else { 0xFF_FFFF & !(1 << i) };
                self.gdi("SetPixel", &[across, i, 0, colour]);
                self.gdi("SetPixel", &[down, 0, i, colour]);
                self.gdi("SetPixel", &[square, i % 4, i / 4, colour]);
                // (A DIB's bytes are blue, green, red.)
                bits.extend_from_slice(&[(colour >> 16) as u8, (colour >> 8) as u8, colour as u8, 0]);
            }
            let _ = self.memory.write_bytes(0x900, &bits);
        }

        fn layout(&mut self, name: &str) {
            let layout = match name {
                "clip-mirrored" | "mirrored" => LAYOUT_RTL,
                "clip-preserved" | "mirrored, preserved" => LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED,
                _ => 0,
            };
            let dc = self.dc;
            self.gdi("SetLayout", &[dc, layout]);
        }

        fn clear(&mut self) {
            let dc = self.dc;
            self.gdi("PatBlt", &[dc, 0, 0, DW as u32, DH as u32, 0x00F0_0021]);
        }

        /// The destination's pixels as they are in memory.
        fn pixel(&mut self, x: i32, y: i32) -> u32 {
            let dc = self.dc;
            let layout = self.gdi("SetLayout", &[dc, 0]);
            let pixel = self.gdi("GetPixel", &[dc, x as u32, y as u32]);
            self.gdi("SetLayout", &[dc, layout]);
            pixel
        }

        /// The painted pixels of a row (or a column): "at L tok tok".
        fn painted(&mut self, vertical: bool, line: i32) -> String {
            let or_mode = self.or_mode == Some(true);
            let length = if vertical { DH } else { DW };
            let pixels: Vec<u32> = (0..length).map(|i| if vertical { self.pixel(line, i) } else { self.pixel(i, line) }).collect();
            let Some(lo) = pixels.iter().position(|&p| p != UNTOUCHED) else { return "nothing".into() };
            let hi = pixels.iter().rposition(|&p| p != UNTOUCHED).unwrap();
            let mut out = format!("at {lo}");
            for &pixel in &pixels[lo..=hi] {
                out.push(' ');
                let members = if or_mode { pixel } else { !pixel & 0xFF_FFFF };
                if pixel == UNTOUCHED {
                    out.push('.');
                } else if members == 0 || members >> 16 != 0 {
                    out.push_str(&format!("?{pixel:06x}"));
                } else {
                    out.extend((0..16u8).filter(|i| members >> i & 1 != 0).map(|i| (b'a' + i) as char));
                }
            }
            out
        }

        fn rows(&mut self, rows: core::ops::Range<i32>) -> String {
            let mut out = String::new();
            for y in rows {
                let row = self.painted(false, y);
                if row != "nothing" {
                    out.push_str(&format!(" row {y} {row};"));
                }
            }
            out
        }
    }

    fn mode_of(name: &str) -> u32 {
        match name {
            "BLACKONWHITE" => 1,
            "WHITEONBLACK" => 2,
            "COLORONCOLOR" => 3,
            _ => 4,
        }
    }

    /// "10,-4" as two numbers.
    fn pair(text: &str) -> (i32, i32) {
        let (a, b) = text.split_once(',').unwrap();
        (a.trim().parse().unwrap(), b.trim().parse().unwrap())
    }

    /// One line of the oracle's output made again by OTW.
    fn replay(bench: &mut Bench, line: &str) -> Option<String> {
        let (call, _) = line.split_once(": ")?;
        let words: Vec<&str> = call.split(' ').collect();
        let u = |v: i32| v as u32;
        let (dc, across, down, square) = (bench.dc, bench.across, bench.down, bench.square);
        if words[0] == "2d" {
            // 2d MODE to W x H
            let mode = mode_of(words[1]);
            let (w, h): (i32, i32) = (words[3].parse().unwrap(), words[5].parse().unwrap());
            bench.layout("");
            bench.colours(mode == 2);
            bench.clear();
            bench.gdi("SetStretchBltMode", &[dc, mode]);
            bench.gdi("StretchBlt", &[dc, if w < 0 { 20 } else { 10 }, if h < 0 { 20 } else { 10 }, u(w), u(h), square, 0, 0, 4, 4, SRCCOPY]);
            return Some(format!("{call}:{}", bench.rows(8..24)));
        }
        if words[0] == "bitblt" {
            // bitblt LAYOUT x|y X,W from [a mirrored source's ]S[, height -2 at 20]
            let axis = words.iter().position(|w| *w == "x" || *w == "y")?;
            let layout = words[1..axis].join(" ");
            let vertical = words[axis] == "y";
            let (x, w) = pair(words[axis + 1]);
            let mirrored_source = call.contains("a mirrored source's");
            let tall = call.contains("height -2");
            let from = words[if mirrored_source { axis + 6 } else { axis + 3 }].trim_end_matches(',').parse::<i32>().unwrap();
            bench.layout(&layout);
            bench.colours(false);
            bench.clear();
            bench.gdi("SetLayout", &[across, if mirrored_source { LAYOUT_RTL } else { 0 }]);
            let (result, painted) = if tall {
                let result = bench.gdi("BitBlt", &[dc, u(x), 20, u(w), u(-2), across, u(from), 0, SRCCOPY]);
                (result, bench.rows(16..24))
            } else if vertical {
                let result = bench.gdi("BitBlt", &[dc, 30, u(x), 1, u(w), down, 0, u(from), SRCCOPY]);
                (result, format!(" {}", bench.painted(true, if layout == "unmirrored" { 30 } else { DW - 1 - 30 })))
            } else {
                let result = bench.gdi("BitBlt", &[dc, u(x), 3, u(w), 1, across, u(from), 0, SRCCOPY]);
                (result, format!(" {}", bench.painted(false, 3)))
            };
            bench.gdi("SetLayout", &[across, 0]);
            return Some(format!("{call}: {result},{painted}"));
        }
        if !matches!(words.get(1), Some(&"StretchBlt") | Some(&"StretchDIBits")) {
            return None;
        }
        // SECTION API MODE x|y D,DE from S,SE
        let dib = words[1] == "StretchDIBits";
        let mode = mode_of(words[2]);
        let vertical = words[3] == "y";
        let ((d, de), (s, se)) = (pair(words[4]), pair(words[6]));
        bench.layout(words[0]);
        bench.colours(mode == 2);
        bench.clear();
        bench.gdi("SetStretchBltMode", &[dc, mode]);
        let result = match (dib, vertical) {
            (false, false) => bench.gdi("StretchBlt", &[dc, u(d), 3, u(de), 1, across, u(s), 0, u(se), 1, SRCCOPY]),
            (false, true) => bench.gdi("StretchBlt", &[dc, 30, u(d), 1, u(de), down, 0, u(s), 1, u(se), SRCCOPY]),
            (true, _) => bench.gdi("StretchDIBits", &[dc, u(d), 3, u(de), 1, u(s), 0, u(se), 1, 0x900, 0x800, 0, SRCCOPY]),
        };
        let line = if vertical { if words[0] == "clip-mirrored" { DW - 1 - 30 } else { 30 } } else { 3 };
        Some(format!("{call}: {result}, {}", bench.painted(vertical, line)))
    }

    #[test]
    fn every_line_of_the_oracle_is_what_otw_paints() {
        let mut bench = Bench::new();
        let (mut made, mut wrong) = (0, Vec::new());
        for line in ORACLE.lines() {
            if line.starts_with("halftone") {
                continue; // (HALFTONE's averages are not implemented.)
            }
            let Some(ours) = replay(&mut bench, line) else { continue };
            made += 1;
            if ours != line {
                wrong.push(format!("Windows: {line}\n    OTW: {ours}"));
            }
        }
        assert!(made > 2300, "the oracle's lines were replayed: {made}");
        assert!(wrong.is_empty(), "{} of {made} lines differ:\n{}", wrong.len(), wrong.iter().take(25).cloned().collect::<Vec<_>>().join("\n"));
    }

    /// The rule itself, in the oracle's own examples.
    #[test]
    fn the_axis_rule_in_windows_examples() {
        use crate::win32::gfx::StretchAxis;
        let groups = |axis: StretchAxis, m: i32| -> Vec<Option<Vec<i32>>> { (0..m).map(|j| axis.sources(j).map(|s| s.collect())).collect() };
        let some = |groups: &[&[i32]]| -> Vec<Option<Vec<i32>>> { groups.iter().map(|g| Some(g.to_vec())).collect() };
        // "scale StretchBlt BLACKONWHITE x 10,1 from 2,3: 1, at 10 cd":
        // the third is dropped; 12 to 1 is the first seven.
        assert_eq!(groups(StretchAxis::new(2, 3, 1, false, 16, true), 1), some(&[&[2, 3]]));
        assert_eq!(groups(StretchAxis::new(2, 12, 1, false, 16, true), 1), some(&[&[2, 3, 4, 5, 6, 7, 8]]));
        // "x 10,2 from 2,8: at 10 cde fghi", "x 10,4 from 2,6: at 10 c de f gh".
        assert_eq!(groups(StretchAxis::new(2, 8, 2, false, 16, true), 2), some(&[&[2, 3, 4], &[5, 6, 7, 8]]));
        assert_eq!(groups(StretchAxis::new(2, 6, 4, false, 16, true), 4), some(&[&[2], &[3, 4], &[5], &[6, 7]]));
        // By one: "x 10,3 from 2,4: at 10 c d e", "x 10,4 from 2,3: at 10
        // c d e e"; StretchDIBits has no such rule ("c de f", "c d d e"),
        // nor has a reflected picture ("x 30,-2 from 2,3: at 29 e cd").
        assert_eq!(groups(StretchAxis::new(2, 4, 3, false, 16, true), 3), some(&[&[2], &[3], &[4]]));
        assert_eq!(groups(StretchAxis::new(2, 3, 4, false, 16, true), 4), some(&[&[2], &[3], &[4], &[4]]));
        assert_eq!(groups(StretchAxis::new(2, 4, 3, false, 16, false), 3), some(&[&[2], &[3, 4], &[5]]));
        assert_eq!(groups(StretchAxis::new(2, 3, 4, false, 16, false), 4), some(&[&[2], &[3], &[3], &[4]]));
        assert_eq!(groups(StretchAxis::new(2, 3, 2, true, 16, true), 2), some(&[&[4], &[3, 2]]));
        // Growing: the pixel under the centre ("x 10,8 from 2,3: at 10 c
        // c c d d e e e").
        assert_eq!(groups(StretchAxis::new(2, 3, 8, false, 16, true), 8), some(&[&[2], &[2], &[2], &[3], &[3], &[4], &[4], &[4]]));
        // Outside the surface: "x 40,-8 from -1,4: at 35 c c b b a a" (the
        // part inside reflected where it lay), and the MIRROR guest's
        // "x 10,3 from 2,-6: at 11 BK" of a surface 8 long (runs
        // 50324295889 and 50333635996): nothing, then pixel 2 alone, then
        // 1 and 0.
        assert_eq!(groups(StretchAxis::new(-1, 4, 8, true, 16, true), 8), vec![None, None, Some(vec![2]), Some(vec![2]), Some(vec![1]), Some(vec![1]), Some(vec![0]), Some(vec![0])]);
        assert_eq!(groups(StretchAxis::new(-3, 6, 3, true, 8, true), 3), vec![None, Some(vec![2]), Some(vec![1, 0])]);
        // A pixel whose last source pixel is outside is left alone: "x
        // 40,-6 from 16,-12: at 35 fg hi jk lm no" (p and the pixel past
        // the end).
        assert_eq!(groups(StretchAxis::new(5, 12, 6, false, 16, true), 6).last(), Some(&None));
    }

    /// The MIRROR guest's lines of #842 that OTW did not give (Windows
    /// Server 2022 and 2025, runs 50324295889 and 50333635996; the source
    /// RGBKCMY?, here 1 to 8, on a DC 200 wide there and 32 here).
    #[test]
    fn the_mirror_guests_lines_of_863() {
        const WIDE: i32 = 32;
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let src = source8(&ctx, &mut memory);
        let mut blt = |layout: u32, (x, w): (i32, i32), (sx, sw): (i32, i32)| {
            let hdc = memory_dc(&ctx, &mut memory, WIDE);
            gdi(&ctx, &mut memory, "SetLayout", &[hdc, layout]);
            if sw == 0 {
                assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[hdc, x as u32, 0, w as u32, 1, src, sx as u32, 0, 0x00CC_0020]), 1);
            } else {
                assert_eq!(gdi(&ctx, &mut memory, "StretchBlt", &[hdc, x as u32, 0, w as u32, 1, src, sx as u32, 0, sw as u32, 1, 0x00CC_0020]), 1);
            }
            let row = row(&ctx, &mut memory, hdc, 0, WIDE);
            if row.iter().all(|&p| p == WHITE) {
                None
            } else {
                Some(painted(&row))
            }
        };
        // "unmirrored BitBlt x 18,-8 from 0: returned 1, nothing";
        // "mirrored BitBlt x 18,-8 from 0: returned 1, at 188 R".
        assert_eq!(blt(0, (18, -8), (0, 0)), None);
        assert_eq!(blt(LAYOUT_RTL, (18, -8), (0, 0)), Some((20, vec![1])));
        // "unmirrored StretchBlt x 10,3 from 2,-6: at 11 BK" (K: red and
        // green ANDed), "x 13,-3 from 2,6: at 11 ?BK" (grey and yellow,
        // magenta and cyan, black and blue).
        assert_eq!(blt(0, (10, 3), (2, -6)), Some((11, vec![3, 1 & 2])));
        assert_eq!(blt(0, (13, -3), (2, 6)), Some((11, vec![8 & 7, 6 & 5, 4 & 3])));
        // "x 10,16 from 8,-8: at 10 ??YYMMCCKKBBGG" (24 and 25 left).
        assert_eq!(blt(0, (10, 16), (8, -8)), Some((10, vec![8, 8, 7, 7, 6, 6, 5, 5, 4, 4, 3, 3, 2, 2])));
        // "mirrored StretchBlt x 10,8 from -1,4: at 184 BBGGRR", "from
        // 6,4: at 182 ??YY"; "mirrored, preserved ... from -1,4: at 183
        // RRGGBB".
        assert_eq!(blt(LAYOUT_RTL, (10, 8), (-1, 4)), Some((16, vec![3, 3, 2, 2, 1, 1])));
        assert_eq!(blt(LAYOUT_RTL, (10, 8), (6, 4)), Some((14, vec![8, 8, 7, 7])));
        assert_eq!(blt(LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED, (10, 8), (-1, 4)), Some((15, vec![1, 1, 2, 2, 3, 3])));
        // "mirrored StretchBlt x 10,3 from 2,-6: at 188 RK", "x 13,-3 from
        // 2,6: at 186 KB?".
        assert_eq!(blt(LAYOUT_RTL, (10, 3), (2, -6)), Some((20, vec![1, 2 & 3])));
        assert_eq!(blt(LAYOUT_RTL, (13, -3), (2, 6)), Some((18, vec![3 & 4, 5 & 6, 7 & 8])));
    }
}

// ---- The MIRROR guest's own drawing, at its own size (#893) -------------
//
// scripts/guests/mirror.c draws on 200 x 160 memory DCs and reads their
// pixels; what follows is its `memory_dc_checks`, `text_checks`,
// `text_detail`, `blit_detail`, `blit_more` and `text_more` on OTW's GDI
// alone, with the same checks and the lines Windows Server 2022 and 2025
// printed (the runs above and 50324295889, 50333635996).

const GW: i32 = 200;
const GH: i32 = 160;
const GREY: u32 = 0x00C0_C0C0;
/// The guest's RGBKCMY? as its DIB sections hold them.
const COLOURS: [u32; 8] = [0xFF0000, 0x00FF00, 0x0000FF, 0x000000, 0x00FFFF, 0xFF00FF, 0xFFFF00, 0x808080];

type Bits = crate::win32::gfx::Surface;

/// The guest's `dib`: a white 200 x 160 memory DC, its background
/// transparent; and its bitmap.
fn guest_dc(ctx: &ApiContext, memory: &mut Sparse) -> (u32, u32) {
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(ctx, memory, "CreateBitmap", &[GW as u32, GH as u32, 1, 32, 0]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, GW as u32, GH as u32, 0x00FF_0062]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    (hdc, bitmap)
}

/// The bitmap's pixels as they are in memory.
fn bits(ctx: &ApiContext, bitmap: u32) -> Bits {
    ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap()
}

fn px(s: &Bits, x: i32, y: i32) -> u32 {
    s.get(x, y).map_or(WHITE, |p| p & 0xFF_FFFF)
}

/// The guest's `strip`: a DC on a bitmap `width` x `height` of COLOURS,
/// along x or along y.
fn strip(ctx: &ApiContext, memory: &mut Sparse, width: i32, height: i32) -> u32 {
    let mut surface = crate::win32::gfx::Surface::new(width, height, 32);
    for i in 0..width.max(height) {
        surface.put(if height == 1 { i } else { 0 }, if height == 1 { 0 } else { i }, COLOURS[i as usize]);
    }
    let bitmap = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Bitmap(crate::win32::gdi::Bitmap { surface, dib: None }));
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    hdc
}

/// The guest's `inked`: row y's columns that are not white, as ranges.
fn g_inked(s: &Bits, y: i32) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut x = 0;
    while x < GW {
        if px(s, x, y) == WHITE {
            x += 1;
            continue;
        }
        let start = x;
        while x < GW && px(s, x, y) != WHITE {
            x += 1;
        }
        out.push(format!("{start}-{}", x - 1));
    }
    out.join(",")
}

/// The guest's `span` (`colour` None) and `span_of`: the leftmost and
/// rightmost columns of rows y0..y1 that are not white, or are `colour`.
fn g_span(s: &Bits, y0: i32, y1: i32, colour: Option<u32>) -> (i32, i32) {
    let hit = |x: i32| (y0..y1).any(|y| colour.map_or(px(s, x, y) != WHITE, |c| px(s, x, y) == c));
    let columns: Vec<i32> = (0..GW).filter(|&x| hit(x)).collect();
    (columns.first().copied().unwrap_or(GW), columns.last().copied().unwrap_or(-1))
}

/// The guest's `find_shift`: by how much rows y0..y1 of `a` are moved to
/// give those of `b`; 9999 when they are not the same picture.
fn g_find_shift(a: &Bits, b: &Bits, y0: i32, y1: i32) -> i32 {
    let same = |dx: i32| (y0..y1).all(|y| (0..GW).all(|x| px(b, x, y) == if (0..GW).contains(&(x - dx)) { px(a, x - dx, y) } else { WHITE }));
    if same(0) {
        return 0;
    }
    (1..GW).flat_map(|dx| [dx, -dx]).find(|&dx| same(dx)).unwrap_or(9999)
}

fn letter(c: u32) -> char {
    match c {
        0xFF0000 => 'R',
        0x00FF00 => 'G',
        0x0000FF => 'B',
        0 => 'K',
        WHITE => '.',
        0x00FFFF => 'C',
        0xFF00FF => 'M',
        0xFFFF00 => 'Y',
        _ => '?',
    }
}

/// The guest's `letters`: columns x0..x1 of row y, a letter a pixel.
fn g_letters(s: &Bits, y: i32, x0: i32, x1: i32) -> String {
    (x0..x1).map(|x| letter(px(s, x, y))).collect()
}

/// The guest's `painted`: where row y's pixels that are not white start,
/// and what they are.
fn g_painted(s: &Bits, y: i32) -> String {
    match g_span(s, y, y + 1, None) {
        (_, -1) => "nothing".into(),
        (l, r) => format!("at {l} {}", g_letters(s, y, l, r + 1)),
    }
}

/// The guest's `painted_column`.
fn g_painted_column(s: &Bits, x: i32) -> String {
    let rows: Vec<i32> = (0..GH).filter(|&y| px(s, x, y) != WHITE).collect();
    match (rows.first(), rows.last()) {
        (Some(&t), Some(&b)) => format!("at {t} {}", (t..=b).map(|y| letter(px(s, x, y))).collect::<String>()),
        _ => "nothing".into(),
    }
}

/// The guest's `profile`: the first column of rows 0..60 with a black
/// pixel, then a digit a column (how many it has: 0-9, then a-z).
fn g_profile(s: &Bits) -> String {
    let (l, r) = g_span(s, 0, 60, Some(0));
    if r < 0 {
        return "nothing".into();
    }
    let digits: String = (l..=r).map(|x| char::from_digit((0..60).filter(|&y| px(s, x, y) == 0).count().min(35) as u32, 36).unwrap()).collect();
    format!("{l} {digits}")
}

fn put_wide(memory: &mut Sparse, at: u32, text: &str) -> u32 {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(at, &units);
    text.encode_utf16().count() as u32
}

fn put_rect(memory: &mut Sparse, at: u32, rect: [i32; 4]) -> u32 {
    for (i, v) in rect.iter().enumerate() {
        let _ = memory.write_u32(at + 4 * i as u32, *v as u32);
    }
    at
}

fn read_i32(memory: &mut Sparse, at: u32) -> i32 {
    memory.read_u32(at).unwrap() as i32
}

/// The guest's `memory_dc_checks` (25 checks with what follows of
/// `window_checks` elsewhere): the lines it prints are Windows'.
#[test]
fn the_mirror_guests_memory_dc_checks_hold() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (dc, bitmap) = guest_dc(&ctx, &mut memory);
    assert_eq!(gdi(&ctx, &mut memory, "GetLayout", &[dc]), 0, "GetLayout: 0 at first");
    // "SetLayout old 0, GetLayout 1, GetMapMode 8"
    assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[dc, LAYOUT_RTL]), 0);
    assert_eq!((gdi(&ctx, &mut memory, "GetLayout", &[dc]), gdi(&ctx, &mut memory, "GetMapMode", &[dc])), (1, 8));
    gdi(&ctx, &mut memory, "GetViewportOrgEx", &[dc, 0x400]);
    assert_eq!((read_i32(&mut memory, 0x400), read_i32(&mut memory, 0x404)), (0, 0), "the viewport origin reads back as set");
    // "LPtoDP (0,0) (5,1): (199,0) (194,1)"
    put_rect(&mut memory, 0x500, [0, 0, 5, 1]);
    gdi(&ctx, &mut memory, "LPtoDP", &[dc, 0x500, 2]);
    assert_eq!([0, 4, 8, 12].map(|o| read_i32(&mut memory, 0x500 + o)), [199, 0, 194, 1]);
    gdi(&ctx, &mut memory, "DPtoLP", &[dc, 0x500, 2]);
    assert_eq!([0, 4, 8, 12].map(|o| read_i32(&mut memory, 0x500 + o)), [0, 0, 5, 1], "DPtoLP undoes it");
    // "SetPixel(0, 0): row 0 inked 199-199"
    gdi(&ctx, &mut memory, "SetPixel", &[dc, 0, 0, 0xFF]);
    assert_eq!(g_inked(&bits(&ctx, bitmap), 0), "199-199");
    assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 0, 0]), 0xFF, "GetPixel reads it back at logical 0");
    // "LineTo 0..20: row 2 inked 180-199"
    let pen = gdi(&ctx, &mut memory, "CreatePen", &[0, 1, 0xFF_0000]);
    let old = gdi(&ctx, &mut memory, "SelectObject", &[dc, pen]);
    gdi(&ctx, &mut memory, "MoveToEx", &[dc, 0, 2, 0]);
    gdi(&ctx, &mut memory, "LineTo", &[dc, 20, 2]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, old]);
    assert_eq!(g_inked(&bits(&ctx, bitmap), 2), "180-199");
    // "FillRect [10, 40): row 5 inked 160-189"
    let green = gdi(&ctx, &mut memory, "CreateSolidBrush", &[0x00A000]);
    put_rect(&mut memory, 0x600, [10, 4, 40, 10]);
    call(&ctx, &mut memory, "USER32.dll", "FillRect", &[dc, 0x600, green]);
    assert_eq!(g_inked(&bits(&ctx, bitmap), 5), "160-189");
    // "Rectangle [50, 90): row 15 inked 110-149"
    let yellow = gdi(&ctx, &mut memory, "CreateSolidBrush", &[0x00DCFF]);
    let old = gdi(&ctx, &mut memory, "SelectObject", &[dc, yellow]);
    gdi(&ctx, &mut memory, "Rectangle", &[dc, 50, 12, 90, 20]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, old]);
    assert_eq!(g_inked(&bits(&ctx, bitmap), 15), "110-149");
    // "BitBlt to logical 0: device 196.. 000000 0000ff 00ff00 ff0000"
    let src = strip(&ctx, &mut memory, 4, 1);
    gdi(&ctx, &mut memory, "BitBlt", &[dc, 0, 22, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(g_letters(&bits(&ctx, bitmap), 22, 196, 200), "KBGR", "BitBlt reflects the picture");
    // "LAYOUT_BITMAPORIENTATIONPRESERVED: device 196.. 00ff00 0000ff 000000 ffffff"
    gdi(&ctx, &mut memory, "SetLayout", &[dc, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED]);
    gdi(&ctx, &mut memory, "BitBlt", &[dc, 0, 23, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(g_letters(&bits(&ctx, bitmap), 23, 194, 200), ".RGBK.", "the flag keeps its orientation, ending at the mirrored point");
    gdi(&ctx, &mut memory, "SetLayout", &[dc, LAYOUT_RTL]);
    // "StretchBlt to logical [100, 140): device 60 is 000000, 99 is ff0000"
    gdi(&ctx, &mut memory, "StretchBlt", &[dc, 100, 26, 40, 16, src, 0, 0, 4, 1, 0x00CC_0020]);
    let s = bits(&ctx, bitmap);
    assert_eq!((px(&s, 60, 30), px(&s, 99, 30), px(&s, 59, 30), px(&s, 100, 30)), (0, 0xFF0000, WHITE, WHITE), "StretchBlt reflects the picture");
    // "GetClipBox after IntersectClipRect [0, 30): 0 84 30 90"
    gdi(&ctx, &mut memory, "SaveDC", &[dc]);
    gdi(&ctx, &mut memory, "IntersectClipRect", &[dc, 0, 84, 30, 90]);
    gdi(&ctx, &mut memory, "GetClipBox", &[dc, 0x700]);
    assert_eq!([0, 4, 8, 12].map(|o| read_i32(&mut memory, 0x700 + o)), [0, 84, 30, 90]);
    // "FillRect clipped to [0, 30): row 86 inked 170-199"
    put_rect(&mut memory, 0x600, [0, 84, GW, 90]);
    call(&ctx, &mut memory, "USER32.dll", "FillRect", &[dc, 0x600, green]);
    gdi(&ctx, &mut memory, "RestoreDC", &[dc, (-1i32) as u32]);
    assert_eq!(g_inked(&bits(&ctx, bitmap), 86), "170-199");
    assert_eq!(gdi(&ctx, &mut memory, "GetLayout", &[dc]), LAYOUT_RTL, "RestoreDC keeps the layout");
}

/// One of the guest's drawings (its `text_case`) on an unmirrored and
/// on a mirrored DC in `font` (0: the System font): the black ink and
/// all it painted on each, and the shift between the two pictures.
struct TextCase {
    un_ink: (i32, i32),
    un_all: (i32, i32),
    mi_ink: (i32, i32),
    mi_all: (i32, i32),
    shift: i32,
}

fn text_case(ctx: &ApiContext, memory: &mut Sparse, font: u32, draw: &dyn Fn(&ApiContext, &mut Sparse, u32, i32)) -> TextCase {
    let (a, pa) = guest_dc(ctx, memory);
    let (b, pb) = guest_dc(ctx, memory);
    if font != 0 {
        gdi(ctx, memory, "SelectObject", &[a, font]);
        gdi(ctx, memory, "SelectObject", &[b, font]);
    }
    gdi(ctx, memory, "SetLayout", &[b, LAYOUT_RTL]);
    draw(ctx, memory, a, 4);
    draw(ctx, memory, b, 4);
    let (sa, sb) = (bits(ctx, pa), bits(ctx, pb));
    gdi(ctx, memory, "DeleteDC", &[a]);
    gdi(ctx, memory, "DeleteDC", &[b]);
    TextCase { un_ink: g_span(&sa, 0, 60, Some(0)), un_all: g_span(&sa, 0, 60, None), mi_ink: g_span(&sb, 0, 60, Some(0)), mi_all: g_span(&sb, 0, 60, None), shift: g_find_shift(&sa, &sb, 0, 60) }
}

const FIVE: u32 = 0x7000_1000;
const PREFIXED: u32 = 0x7000_1100;

fn draw_five(format: u32) -> impl Fn(&ApiContext, &mut Sparse, u32, i32) {
    move |ctx, memory, dc, y| {
        let rect = put_rect(memory, 0x600, [20, y, 120, y + 30]);
        gdi(ctx, memory, "SetBkMode", &[dc, 2]);
        gdi(ctx, memory, "SetBkColor", &[dc, GREY]);
        // DT_SINGLELINE | DT_NOPREFIX
        call(ctx, memory, "USER32.dll", "DrawTextW", &[dc, FIVE, 5, rect, 0x20 | 0x800 | format]);
    }
}

/// The guest's `text_checks` and `text_detail` in a font: its 19 checks
/// of where "Hi Lb" lands on a mirrored DC (#828).
fn text_detail(ctx: &ApiContext, memory: &mut Sparse, face: &str, font: u32) {
    const W: i32 = GW;
    put_wide(memory, FIVE, "Hi Lb");
    put_wide(memory, PREFIXED, "&Hi Lb");
    let measure = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    if font != 0 {
        gdi(ctx, memory, "SelectObject", &[measure, font]);
    }
    gdi(ctx, memory, "GetTextExtentPoint32W", &[measure, FIVE, 5, 0x400]);
    let cx = read_i32(memory, 0x400);
    gdi(ctx, memory, "DeleteDC", &[measure]);
    let case = |memory: &mut Sparse, draw: &dyn Fn(&ApiContext, &mut Sparse, u32, i32)| text_case(ctx, memory, font, draw);
    // TextOut at x: the run ends at x's mirrored point.
    let left = (W - 1 - 10 - cx) - 10;
    let t = case(memory, &|ctx, memory, dc, y| {
        gdi(ctx, memory, "TextOutW", &[dc, 10, y as u32, FIVE, 5]);
    });
    assert_eq!(t.shift, left, "{face}: TextOut's run ends at the mirrored point (text at the mirrored place, not reflected)");
    let bearing = t.un_ink.0 - 10;
    let t = case(memory, &|ctx, memory, dc, y| {
        gdi(ctx, memory, "SetBkMode", &[dc, 2]);
        gdi(ctx, memory, "SetBkColor", &[dc, GREY]);
        gdi(ctx, memory, "TextOutW", &[dc, 10, y as u32, FIVE, 5]);
    });
    assert_eq!((t.mi_ink.0 - t.un_ink.0, t.mi_all), (left, (W - 1 - 10 - cx, W - 1 - 10)), "{face}: an opaque background covers the mirrored point too");
    let aligned = |align: u32, x: i32| {
        move |ctx: &ApiContext, memory: &mut Sparse, dc: u32, y: i32| {
            gdi(ctx, memory, "SetTextAlign", &[dc, align]);
            gdi(ctx, memory, "TextOutW", &[dc, x as u32, y as u32, FIVE, 5]);
        }
    };
    assert_eq!(case(memory, &aligned(2, 100)).shift, (W - 1 - 100) - (100 - cx), "{face}: TA_RIGHT's run starts at the mirrored point");
    assert_eq!(case(memory, &aligned(2, W)).shift, -1 - (W - cx), "{face}: TA_RIGHT at the width starts one left of the device (TA_RIGHT on a mirrored DC)");
    let t = case(memory, &aligned(6, 100));
    assert_eq!(t.mi_ink.0 - bearing, W - 1 - 100 - cx / 2, "{face}: TA_CENTER: the run starts half its width before the mirrored point");
    let t = case(memory, &|ctx, memory, dc, y| {
        gdi(ctx, memory, "MoveToEx", &[dc, 10, y as u32, 0]);
        gdi(ctx, memory, "SetTextAlign", &[dc, 1]);
        gdi(ctx, memory, "TextOutW", &[dc, 0, 0, FIVE, 5]);
        gdi(ctx, memory, "GetCurrentPositionEx", &[dc, 0x480]);
    });
    assert_eq!((t.shift, read_i32(memory, 0x480)), (left, 10 + cx), "{face}: TA_UPDATECP moves the position by the width");
    let t = case(memory, &|ctx, memory, dc, y| {
        let rect = put_rect(memory, 0x600, [20, y, 80, y + 30]);
        gdi(ctx, memory, "SetBkColor", &[dc, GREY]);
        gdi(ctx, memory, "ExtTextOutW", &[dc, 30, y as u32, 2, rect, FIVE, 5, 0]);
    });
    assert_eq!((t.mi_all, t.mi_ink.0 - t.un_ink.0), ((W - 80, W - 20 - 1), (W - 1 - 30 - cx) - 30), "{face}: ETO_OPAQUE: the rectangle's mirror image, the text one left of its own");
    let t = case(memory, &|ctx, memory, dc, y| {
        let rect = put_rect(memory, 0x600, [20, y, 36, y + 30]);
        gdi(ctx, memory, "ExtTextOutW", &[dc, 10, y as u32, 4, rect, FIVE, 5, 0]);
    });
    assert!(t.mi_ink.0 >= W - 36 && t.mi_ink.1 < W - 20 && t.mi_ink.1 >= t.mi_ink.0, "{face}: ETO_CLIPPED: clipped to the rectangle's mirror image: {:?}", t.mi_ink);
    let t = case(memory, &|ctx, memory, dc, y| {
        for i in 0..5 {
            let _ = memory.write_u32(0x680 + 4 * i, 12);
        }
        gdi(ctx, memory, "ExtTextOutW", &[dc, 10, y as u32, 0, 0, FIVE, 5, 0x680]);
    });
    assert_eq!(t.shift, (W - 1 - 10 - 60) - 10, "{face}: ExtTextOut's widths: the run they make ends at the mirrored point");
    let t = case(memory, &|ctx, memory, dc, y| {
        call(ctx, memory, "USER32.dll", "TabbedTextOutW", &[dc, 10, y as u32, FIVE, 5, 0, 0, 0]);
    });
    assert_eq!(t.shift, left, "{face}: TabbedTextOut as TextOut");
    // DrawText: the exact mirror image of an unmirrored DC's line.
    assert_eq!(case(memory, &draw_five(0)).shift, W - cx - 2 * 20, "{face}: DrawText DT_LEFT: the line's exact mirror image, the background clipped to the rectangle");
    for (format, what) in [(2, "DT_RIGHT"), (1, "DT_CENTER")] {
        let t = case(memory, &draw_five(format));
        let moved = W - cx - 2 * t.un_all.0;
        assert_eq!((t.mi_ink.0 - t.un_ink.0, t.mi_all), (moved, (t.un_all.0 + moved, t.un_all.1 + moved + 1)), "{face}: DrawText {what}: the line's exact mirror image, its background one wider");
    }
    let t = case(memory, &|ctx, memory, dc, y| {
        let rect = put_rect(memory, 0x600, [20, y, 120, y + 30]);
        call(ctx, memory, "USER32.dll", "DrawTextW", &[dc, PREFIXED, 6, rect, 0x20]);
    });
    assert_eq!(t.shift, W - cx - 2 * 20, "{face}: DrawText's underlined prefix moves with its line");
    let t = case(memory, &draw_five(0x100));
    assert_eq!((t.mi_ink.0 - t.un_ink.0, t.mi_all), (W - cx - 2 * 20, (W - 20 - cx, W - 20)), "{face}: DrawText DT_NOCLIP: the background one wider");
}

#[test]
fn the_mirror_guests_text_checks_hold_in_the_system_font() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    // GetStockObject(SYSTEM_FONT), as the guest.
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    text_detail(&ctx, &mut memory, "System", system);
}

/// The same in a TrueType font, as the guest's Arial (here DejaVu Sans:
/// the checks are of where the run lies, whatever its width).
#[test]
fn the_mirror_guests_text_checks_hold_in_a_truetype_font() {
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        eprintln!("skipping: no DejaVu Sans");
        return;
    }
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[26] = 3; // NONANTIALIASED_QUALITY
    logfont[28..39].copy_from_slice(b"DejaVu Sans");
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
    text_detail(&ctx, &mut memory, "DejaVu Sans", font);
}

/// The guest's `blit_detail` (#828): the 24 columns from device 176 of
/// each row it blits to a mirrored DC, without and with
/// LAYOUT_BITMAPORIENTATIONPRESERVED (22 checks), and a mirrored source
/// read by an unmirrored DC (6 checks).
#[test]
fn the_mirror_guests_blit_checks_hold() {
    const SRCCOPY: u32 = 0x00CC_0020;
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (dc, bitmap) = guest_dc(&ctx, &mut memory);
    let (plain, plain_bitmap) = guest_dc(&ctx, &mut memory);
    let src = strip(&ctx, &mut memory, 4, 1);
    let msrc = strip(&ctx, &mut memory, 8, 1);
    // The four colours as a top-down 32-bit DIB, for the DIB calls.
    let (info, dib_bits) = (0x800, 0x900);
    for (offset, value) in [(0, 40), (4, 4), (8, -1i32 as u32), (12, 1 | 32 << 16)] {
        let _ = memory.write_u32(info + offset, value);
    }
    for (i, colour) in COLOURS.iter().take(4).enumerate() {
        let _ = memory.write_u32(dib_bits + 4 * i as u32, *colour);
    }
    let mut y = 0;
    for preserved in [false, true] {
        gdi(&ctx, &mut memory, "SetLayout", &[dc, LAYOUT_RTL | if preserved { LAYOUT_BITMAPORIENTATIONPRESERVED } else { 0 }]);
        let row = |memory: &mut Sparse, y: &mut i32, what: &str, plain_row: &str, preserved_row: &str| {
            let _ = memory;
            assert_eq!(g_letters(&bits(&ctx, bitmap), *y, 176, 200), if preserved { preserved_row } else { plain_row }, "{}{what}", if preserved { "preserved " } else { "" });
            *y += 1;
        };
        gdi(&ctx, &mut memory, "BitBlt", &[dc, 0, y as u32, 4, 1, src, 0, 0, SRCCOPY]);
        row(&mut memory, &mut y, "BitBlt RGBK to 0", "....................KBGR", "...................RGBK.");
        gdi(&ctx, &mut memory, "BitBlt", &[dc, 10, y as u32, 4, 1, src, 0, 0, SRCCOPY]);
        row(&mut memory, &mut y, "BitBlt RGBK to 10", "..........KBGR..........", ".........RGBK...........");
        gdi(&ctx, &mut memory, "StretchBlt", &[dc, 10, y as u32, 8, 1, src, 0, 0, 4, 1, SRCCOPY]);
        row(&mut memory, &mut y, "StretchBlt RGBK to [10, 18)", "......KKBBGGRR..........", ".....RRGGBBKK...........");
        gdi(&ctx, &mut memory, "PatBlt", &[dc, 10, y as u32, 4, 1, 0x42]);
        row(&mut memory, &mut y, "PatBlt [10, 14)", "..........KKKK..........", "..........KKKK..........");
        gdi(&ctx, &mut memory, "SetDIBitsToDevice", &[dc, 10, y as u32, 4, 1, 0, 0, 0, 1, dib_bits, info, 0]);
        row(&mut memory, &mut y, "SetDIBitsToDevice RGBK to 10", "..........RGBK..........", "..........RGBK..........");
        gdi(&ctx, &mut memory, "StretchDIBits", &[dc, 10, y as u32, 4, 1, 0, 0, 4, 1, dib_bits, info, 0, SRCCOPY]);
        row(&mut memory, &mut y, "StretchDIBits RGBK to 10", "..........KBGR..........", "..........KBGR..........");
        gdi(&ctx, &mut memory, "StretchDIBits", &[dc, 10, y as u32, 8, 1, 0, 0, 4, 1, dib_bits, info, 0, SRCCOPY]);
        row(&mut memory, &mut y, "StretchDIBits RGBK to [10, 18)", "......KKBBGGRR..........", "......KKBBGGRR..........");
        // From a mirrored source (RGBKCMY?, its logical 0 the grey).
        gdi(&ctx, &mut memory, "SetLayout", &[msrc, LAYOUT_RTL]);
        gdi(&ctx, &mut memory, "BitBlt", &[dc, 10, y as u32, 4, 1, msrc, 0, 0, SRCCOPY]);
        row(&mut memory, &mut y, "BitBlt a mirrored RGBKCMY?'s [0, 4) to 10", "..........CMY?..........", "..........CMY?..........");
        gdi(&ctx, &mut memory, "SetLayout", &[msrc, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED]);
        gdi(&ctx, &mut memory, "BitBlt", &[dc, 10, y as u32, 4, 1, msrc, 0, 0, SRCCOPY]);
        row(&mut memory, &mut y, "BitBlt a preserved mirrored RGBKCMY?'s [0, 4) to 10", "..........CMY?..........", "..........CMY?..........");
    }
    // A mirrored source read by an unmirrored DC.
    let mut py = 0;
    for preserved in [false, true] {
        gdi(&ctx, &mut memory, "SetLayout", &[msrc, LAYOUT_RTL | if preserved { LAYOUT_BITMAPORIENTATIONPRESERVED } else { 0 }]);
        gdi(&ctx, &mut memory, "BitBlt", &[plain, 0, py, 4, 1, msrc, 0, 0, SRCCOPY]);
        assert_eq!(g_letters(&bits(&ctx, plain_bitmap), py as i32, 0, 8), "?YMC....", "a mirrored source's [0, 4) is its last four pixels, reflected");
        gdi(&ctx, &mut memory, "BitBlt", &[plain, 0, py + 1, 4, 1, msrc, 1, 0, SRCCOPY]);
        assert_eq!(g_letters(&bits(&ctx, plain_bitmap), py as i32 + 1, 0, 8), "YMCK....", "a mirrored source's [1, 5), reflected");
        gdi(&ctx, &mut memory, "StretchBlt", &[plain, 0, py + 2, 8, 1, msrc, 0, 0, 4, 1, SRCCOPY]);
        assert_eq!(g_letters(&bits(&ctx, plain_bitmap), py as i32 + 2, 0, 8), "??YYMMCC", "a mirrored source stretched, reflected");
        py += 3;
    }
}

/// The guest's `blit_more` (#842): StretchBlt and StretchDIBits with
/// extents of either sign, the lines Windows Server 2022 and 2025
/// printed (runs 50324295889 and 50333635996).
#[test]
fn the_mirror_guests_negative_extent_lines_are_windows() {
    const SRCCOPY: u32 = 0x00CC_0020;
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (dc, bitmap) = guest_dc(&ctx, &mut memory);
    let src = strip(&ctx, &mut memory, 8, 1);
    // RGBKCMY? as a top-down DIB 8 x 1, as one 1 x 8, and bottom-up 1 x 8.
    let (info, dib_bits, vinfo, upinfo, upbits) = (0x800, 0x900, 0xA00, 0xB00, 0xC00);
    for (at, width, height) in [(info, 8, -1i32), (vinfo, 1, -8), (upinfo, 1, 8)] {
        for (offset, value) in [(0, 40), (4, width), (8, height as u32), (12, 1 | 32 << 16)] {
            let _ = memory.write_u32(at + offset, value);
        }
    }
    for (i, colour) in COLOURS.iter().enumerate() {
        let _ = memory.write_u32(dib_bits + 4 * i as u32, *colour);
        let _ = memory.write_u32(upbits + 4 * (7 - i as u32), *colour);
    }
    let white = |memory: &mut Sparse| {
        gdi(&ctx, memory, "PatBlt", &[dc, 0, 0, GW as u32, GH as u32, 0x00FF_0062]);
    };
    let preserved = LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED;
    // Along x: (layout, DIB, destination start and extent, source start
    // and extent, returned, painted).
    for (layout, dib, to, from, returned, painted) in [
        (0, false, (18, -8), (2, 4), 1, "at 11 MMCCKKBB"),
        (0, false, (10, 8), (6, -4), 1, "at 10 YYMMCCKK"),
        (0, false, (14, -4), (6, -4), 1, "at 10 BKCM"),
        (0, false, (10, 4), (6, -4), 1, "at 10 YMCK"),
        (LAYOUT_RTL, false, (18, -8), (2, 4), 1, "at 181 BBKKCCMM"),
        (preserved, false, (14, -4), (2, 4), 1, "at 186 MCKB"),
        (0, true, (18, -8), (6, -4), 1, "at 11 KKCCMMYY"),
    ] {
        white(&mut memory);
        gdi(&ctx, &mut memory, "SetLayout", &[dc, layout]);
        let (x, w, sx, sw) = (to.0 as u32, to.1 as u32, from.0 as u32, from.1 as u32);
        let result = if dib { gdi(&ctx, &mut memory, "StretchDIBits", &[dc, x, 3, w, 1, sx, 0, sw, 1, dib_bits, info, 0, SRCCOPY]) } else { gdi(&ctx, &mut memory, "StretchBlt", &[dc, x, 3, w, 1, src, sx, 0, sw, 1, SRCCOPY]) };
        assert_eq!((result, g_painted(&bits(&ctx, bitmap), 3).as_str()), (returned, painted), "layout {layout}, DIB {dib}: x {to:?} from {from:?}");
    }
    // Along y, StretchDIBits: "mirrored StretchDIBits y 10,8 from 6,-4:
    // returned 8, at 10 YYMMCCKK", and from a bottom-up DIB unmirrored.
    for (layout, dib_info, dib_at, column) in [(LAYOUT_RTL, vinfo, dib_bits, GW - 1 - 50), (0, upinfo, upbits, 50)] {
        white(&mut memory);
        gdi(&ctx, &mut memory, "SetLayout", &[dc, layout]);
        let result = gdi(&ctx, &mut memory, "StretchDIBits", &[dc, 50, 10, 1, 8, 0, 6, 1, -4i32 as u32, dib_at, dib_info, 0, SRCCOPY]);
        assert_eq!((result, g_painted_column(&bits(&ctx, bitmap), column).as_str()), (8, "at 10 YYMMCCKK"), "layout {layout}");
    }
    // "unmirrored StretchBlt x 14,-4 from 6,-4, heights 2 from 1: at 11 KCMY"
    white(&mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[dc, 0]);
    gdi(&ctx, &mut memory, "StretchBlt", &[dc, 14, 3, -4i32 as u32, 2, src, 6, 0, -4i32 as u32, 1, SRCCOPY]);
    assert_eq!(g_painted(&bits(&ctx, bitmap), 3), "at 11 KCMY");
    // "unmirrored StretchBlt x 18,-8 y 13,-4 from x 2,4: rows at 10 MMMM;
    // its first row at 11 MMCCKKBB"
    white(&mut memory);
    gdi(&ctx, &mut memory, "StretchBlt", &[dc, 18, 13, -8i32 as u32, -4i32 as u32, src, 2, 0, 4, 1, SRCCOPY]);
    let s = bits(&ctx, bitmap);
    assert_eq!((g_painted_column(&s, 12).as_str(), g_painted(&s, 10).as_str()), ("at 10 MMMM", "at 11 MMCCKKBB"));
    // From a mirrored source: "mirrored StretchBlt x 10,8 from a mirrored
    // source's 0,4: at 182 CCMMYY??" and, preserved, "at 181 ??YYMMCC".
    gdi(&ctx, &mut memory, "SetLayout", &[src, LAYOUT_RTL]);
    for (layout, painted) in [(LAYOUT_RTL, "at 182 CCMMYY??"), (preserved, "at 181 ??YYMMCC")] {
        white(&mut memory);
        gdi(&ctx, &mut memory, "SetLayout", &[dc, layout]);
        gdi(&ctx, &mut memory, "StretchBlt", &[dc, 10, 3, 8, 1, src, 0, 0, 4, 1, SRCCOPY]);
        assert_eq!(g_painted(&bits(&ctx, bitmap), 3), painted, "layout {layout}");
    }
}

/// The guest's `text_more` (#843), the System font: a mirrored DC's
/// text is a right-to-left paragraph ("Hi:" has its colon at the left;
/// with TA_RTLREADING it reads left to right again), and lpDx's cells go
/// with their characters. The lines are Windows' (runs 50324295889 and
/// 50333635996).
#[test]
fn the_mirror_guests_run_pieces_are_windows() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (dc, bitmap) = guest_dc(&ctx, &mut memory);
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, system]);
    gdi(&ctx, &mut memory, "SetLayout", &[dc, LAYOUT_RTL]);
    let n = put_wide(&mut memory, FIVE, "Hi:");
    let white = |memory: &mut Sparse| {
        gdi(&ctx, memory, "PatBlt", &[dc, 0, 0, GW as u32, GH as u32, 0x00FF_0062]);
    };
    // "mirrored TextOutW at 10: 172 4400aa1111aa0099"
    gdi(&ctx, &mut memory, "TextOutW", &[dc, 10, 4, FIVE, n]);
    assert_eq!(g_profile(&bits(&ctx, bitmap)), "172 4400aa1111aa0099");
    // "mirrored TA_RTLREADING at 10: 172 aa1111aa00990044"
    white(&mut memory);
    gdi(&ctx, &mut memory, "SetTextAlign", &[dc, 256]);
    gdi(&ctx, &mut memory, "TextOutW", &[dc, 10, 4, FIVE, n]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[dc, 0]);
    assert_eq!(g_profile(&bits(&ctx, bitmap)), "172 aa1111aa00990044");
    // "System mirrored ExtTextOutW "Hi " with 20s at 10: 150 aa1111aa00000000000099"
    white(&mut memory);
    let n = put_wide(&mut memory, FIVE, "Hi ");
    for i in 0..3 {
        let _ = memory.write_u32(0x680 + 4 * i, 20);
    }
    gdi(&ctx, &mut memory, "ExtTextOutW", &[dc, 10, 4, 0, 0, FIVE, n, 0x680]);
    assert_eq!(g_profile(&bits(&ctx, bitmap)), "150 aa1111aa00000000000099");
    // "System mirrored ExtTextOutW "Hi:" with 20s at 10: 146 4400aa1111aa00000000000099":
    // the colon, placed right to left, at the right end of its cell.
    white(&mut memory);
    let n = put_wide(&mut memory, FIVE, "Hi:");
    gdi(&ctx, &mut memory, "ExtTextOutW", &[dc, 10, 4, 0, 0, FIVE, n, 0x680]);
    assert_eq!(g_profile(&bits(&ctx, bitmap)), "146 4400aa1111aa00000000000099");
}

/// A font of `face` 16 high in character set `charset`
/// (CreateFontIndirectW).
fn charset_font(ctx: &ApiContext, memory: &mut Sparse, face: &str, charset: u8) -> u32 {
    let mut lf = vec![0u8; 92];
    lf[..4].copy_from_slice(&(-16i32).to_le_bytes());
    lf[16..20].copy_from_slice(&400u32.to_le_bytes());
    lf[23] = charset;
    lf[26] = 3;
    for (i, unit) in face.encode_utf16().enumerate() {
        lf[28 + 2 * i..30 + 2 * i].copy_from_slice(&unit.to_le_bytes());
    }
    let _ = memory.write_bytes(0x7000_3000, &lf);
    gdi(ctx, memory, "CreateFontIndirectW", &[0x7000_3000])
}

/// #843, the MIRROR guest's "leftovers" (run 50496433591, Windows
/// Server 2022 and 2025): TextOutA's bytes past ASCII on a mirrored DC
/// are read in the code page of the font's character set and drawn as
/// TextOutW draws their characters ("café:", Greek "αβ:", "Hi·", and in
/// a Shift-JIS font "あ:", "Hi\u{3000}", "1\u{3000}2", "Hiｱ:": every
/// line "TextOutA and TextOutW the same: yes").
#[test]
fn a_mirrored_dcs_a_text_is_laid_out_as_its_characters() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (dc, bitmap) = guest_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[dc, LAYOUT_RTL]);
    let white = |memory: &mut Sparse| {
        gdi(&ctx, memory, "PatBlt", &[dc, 0, 0, GW as u32, GH as u32, 0x00FF_0062]);
    };
    for (charset, bytes, text) in [(0u8, &b"caf\xE9:"[..], "café:"), (0, b"Hi \xAB", "Hi «"), (161, b"\xE1\xE2:", "αβ:"), (161, b"Hi\xB7", "Hi·")] {
        let font = charset_font(&ctx, &mut memory, "Arial", charset);
        let old = gdi(&ctx, &mut memory, "SelectObject", &[dc, font]);
        let _ = memory.write_bytes(FIVE, bytes);
        white(&mut memory);
        gdi(&ctx, &mut memory, "TextOutA", &[dc, 10, 4, FIVE, bytes.len() as u32]);
        let narrow = g_profile(&bits(&ctx, bitmap));
        // The characters OTW draws for those bytes (the ANSI code page's).
        let drawn: String = bytes.iter().map(|&b| char::from_u32(u32::from(crate::win32::unicode::cp_unit(1252, b))).unwrap()).collect();
        let n = put_wide(&mut memory, FIVE, &drawn);
        white(&mut memory);
        gdi(&ctx, &mut memory, "TextOutW", &[dc, 10, 4, FIVE, n]);
        assert_eq!(narrow, g_profile(&bits(&ctx, bitmap)), "{text}");
        gdi(&ctx, &mut memory, "SelectObject", &[dc, old]);
    }
    // In a Shift-JIS font a lead byte and its second byte are one
    // character, kept whole, its cells (one a byte) with it; a colon
    // placed right to left is at the right of its cell.
    let font = charset_font(&ctx, &mut memory, "MS Gothic", 128);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, font]);
    for i in 0..4 {
        let _ = memory.write_u32(0x680 + 4 * i, 20);
    }
    let text = |memory: &mut Sparse, bytes: &[u8], dx: bool| -> Vec<u8> {
        let _ = memory.write_bytes(FIVE, bytes);
        let args = [dc, 10, 4, 0, 0, FIVE, bytes.len() as u32, if dx { 0x680 } else { 0 }];
        let rewritten = super::super::rtlrun::rewrite(&ctx, memory, "ExtTextOutA", &args).expect("reordered");
        let mut out = memory.read_bytes(rewritten.args[5], bytes.len()).unwrap();
        if dx {
            out.extend(memory.read_bytes(rewritten.args[7], bytes.len() * 4).unwrap().chunks(4).map(|c| c[0]));
        }
        out
    };
    let colon = crate::win32::ttfont::font_text_width(&ctx, font, &[0x3A]) as u8;
    assert_eq!(text(&mut memory, b"\x82\xA0:", true), [b':', 0x82, 0xA0, colon, 20, 20]);
    assert_eq!(text(&mut memory, b"1\x81\x402", false), b"2\x81\x401");
    assert_eq!(text(&mut memory, b"Hi\xB1:", false), b":Hi\xB1");
    assert_eq!(text(&mut memory, b"Hi\x81\x5B:", false), b":Hi\x81\x5B", "0x5B is a second byte, no bracket");
}

/// #843, the MIRROR guest's "leftovers" (run 50497192720), the System
/// font: TA_UPDATECP with lpDx on a mirrored DC draws the run where it
/// is drawn without the flag (a colon placed right to left at the right
/// of its cell), and the position moves by the cells as given: past the
/// run with TA_LEFT, to its start with TA_RIGHT, nowhere with TA_CENTER,
/// as on an unmirrored DC.
#[test]
fn update_cp_with_cells_on_a_mirrored_dc_is_windows() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (dc, bitmap) = guest_dc(&ctx, &mut memory);
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, system]);
    for i in 0..8 {
        let _ = memory.write_u32(0x680 + 4 * i, 20);
    }
    let lines = [
        ("Hi", 1, 10, true, "150 aa1111aa00000000000099", 50),
        ("Hi", 3, 100, true, "100 aa1111aa00000000000099", 60),
        ("Hi", 7, 100, true, "80 aa1111aa00000000000099", 100),
        ("Hi", 3, 100, false, "61 aa1111aa00000000000099", 60),
        ("Hi", 7, 100, false, "81 aa1111aa00000000000099", 100),
        ("Hi:", 1, 10, true, "146 4400aa1111aa00000000000099", 70),
        ("Hi:", 3, 100, true, "116 4400aa1111aa00000000000099", 40),
        ("Hi:", 7, 100, true, "86 4400aa1111aa00000000000099", 100),
        ("Hi:", 3, 100, false, "41 aa1111aa0000000000009900000000000000000044", 40),
        ("Hi:", 2, 100, true, "116 4400aa1111aa00000000000099", 100),
        ("Hi:", 6, 100, true, "86 4400aa1111aa00000000000099", 100),
        ("Hi ", 3, 100, true, "120 aa1111aa00000000000099", 40),
        ("L...", 1, 10, true, "126 22000000000000000000220000000000000000002200aa11111", 90),
        ("L...", 3, 100, true, "116 22000000000000000000220000000000000000002200aa11111", 20),
        ("L...", 7, 100, true, "76 22000000000000000000220000000000000000002200aa11111", 100),
        ("L...", 3, 100, false, "21 aa111110000000000000220000000000000000002200000000000000000022", 20),
    ];
    for (text, align, from, mirrored, profile, then) in lines {
        gdi(&ctx, &mut memory, "PatBlt", &[dc, 0, 0, GW as u32, GH as u32, 0x00FF_0062]);
        gdi(&ctx, &mut memory, "SetLayout", &[dc, if mirrored { LAYOUT_RTL } else { 0 }]);
        gdi(&ctx, &mut memory, "MoveToEx", &[dc, from, 4, 0]);
        gdi(&ctx, &mut memory, "SetTextAlign", &[dc, align]);
        let n = put_wide(&mut memory, FIVE, text);
        let (x, y) = if align & 1 == 0 { (from, 4) } else { (0, 0) };
        gdi(&ctx, &mut memory, "ExtTextOutW", &[dc, x, y, 0, 0, FIVE, n, 0x680]);
        gdi(&ctx, &mut memory, "GetCurrentPositionEx", &[dc, 0x700]);
        gdi(&ctx, &mut memory, "SetTextAlign", &[dc, 0]);
        let at = memory.read_u32(0x700).unwrap() as i32;
        let then = if align & 1 == 0 { from } else { then };
        assert_eq!((g_profile(&bits(&ctx, bitmap)), at), (profile.to_string(), then as i32), "{text:?} align {align} from {from} mirrored {mirrored}");
    }
}

/// TA_CENTER's run (#1386, cell1360.c on Windows Server 2025, run
/// 51061627445): half its length before the point rounded up, a space of
/// 5 at 400 over 397 to 402, MS Sans Serif's 'f' (3) over 398 to 401,
/// "Hello" (37) from 381; rounded down where the DC mirrors or the
/// transform flips (398, 399, 382), as `opaque_extra` widens the
/// background there; even lengths centred exactly.
#[test]
fn a_centred_run_of_odd_length_starts_half_of_it_rounded_up_before_the_point() {
    assert_eq!(centred_left(400, 5, false), 397);
    assert_eq!(centred_left(400, 3, false), 398);
    assert_eq!(centred_left(400, 37, false), 381);
    assert_eq!(centred_left(400, 6, false), 397);
    assert_eq!(centred_left(400, 5, true), 398);
    assert_eq!(centred_left(400, 3, true), 399);
    assert_eq!(centred_left(400, 37, true), 382);
    assert_eq!(centred_left(400, 6, true), 397);
    assert_eq!(centred_left(-3, 5, false), -6, "left of the origin too");
    assert_eq!(mirrored_run_left(6, 400, 5), centred_left(400, 5, true), "a mirrored DC's raster run");
    let flipped = DcAttrs { map_mode: 8, window_ext: (1, 1), viewport_ext: (-1, 1), ..DcAttrs::default() };
    assert_eq!((opaque_extra(&DcAttrs::default()), opaque_extra(&flipped)), (0, 1), "which way it rounds");
}

/// A TrueType run's start along the baseline in logical units: TA_LEFT
/// none, TA_RIGHT its length; TA_CENTER, drawn upright to the pixel,
/// whole device pixels, half the device length rounded up (down on a
/// mirrored DC): "Hello", 51 pixels under a world scale of 1.25 (40.8
/// logical), at 374 for 400, as Windows; 82 under a scale of 2 at 359.
/// Not to the pixel (turned, sheared), half the length exactly.
#[test]
fn a_centred_truetype_run_starts_whole_device_pixels_before_the_point() {
    assert_eq!(run_shift(0, 37.0, Some(1.0), false), 0.0);
    assert_eq!(run_shift(2, 37.0, Some(1.0), false), -37.0);
    assert_eq!(run_shift(6, 37.0, Some(1.0), false), -19.0);
    assert_eq!(run_shift(6, 37.0, Some(1.0), true), -18.0);
    assert_eq!(run_shift(6, 36.0, Some(1.0), false), -18.0);
    assert!((400.0 + 1.25 * run_shift(6, 51.0 / 1.25, Some(1.25), false) - 374.0).abs() < 1e-4);
    assert!((400.0 + 2.0 * run_shift(6, 41.0, Some(2.0), false) - 359.0).abs() < 1e-4);
    // (A sum of advances a hair off a whole pixel still is one.)
    assert_eq!(run_shift(6, 36.000_004, Some(1.0), false), -18.0);
    assert_eq!(run_shift(6, 37.0, None, false), -18.5);
}

/// The glyphs whose ink widens an OPAQUE background (#1407): a run's
/// logically first at its left, its logically last at its right. Laid out
/// as written, the run's ends; in a mirrored DC's right-to-left paragraph,
/// where `rtlrun::rewrite` puts them: "f " drawn " f" has its 'f' (first)
/// at 1 and its space (last) at 0, "jf" drawn as it is keeps 0 and 1.
#[test]
fn the_logically_first_and_last_characters_widen_the_background() {
    assert_eq!(overhangs(&DcAttrs::default(), 3), (0, 2));
    assert_eq!(overhangs(&DcAttrs::default(), 0), (0, 0));
    let f_space = [(1, u16::from(b' ')), (0, u16::from(b'f'))];
    assert_eq!(logical_ends(&f_space), Some((1, 0)));
    assert_eq!(logical_ends(&[(0, u16::from(b'j')), (1, u16::from(b'f'))]), Some((0, 1)));
    assert_eq!(logical_ends(&[]), None);
    let attrs = DcAttrs { logical_ends: logical_ends(&f_space), ..DcAttrs::default() };
    assert_eq!(overhangs(&attrs, 2), (1, 0));
    // Code units to glyphs: a glyph starting at each of 0, 1 and 3 (a
    // pair of units drawn by one glyph at 1).
    assert_eq!(glyph_ends((3, 0), &[0, 1, 3]), (2, 0));
    assert_eq!(glyph_ends((2, 1), &[0, 1, 3]), (1, 1));
}
