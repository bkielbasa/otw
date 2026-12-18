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
    let pixels = (0..width).map(|x| gdi(ctx, memory, "GetPixel", &[hdc, x as u32, y as u32])).collect();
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
