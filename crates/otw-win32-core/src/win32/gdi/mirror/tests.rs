//! Mirrored DCs (#805): what the MIRROR guest saw drawn on a mirrored
//! memory DC and on a WS_EX_LAYOUTRTL window's DC, pinned on OTW alone.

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

#[test]
fn bitblt_reflects_the_picture_unless_its_orientation_is_preserved() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let src = source(&ctx, &mut memory);
    let hdc = memory_dc(&ctx, &mut memory, W);
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 1, 0, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 0, W)[10..16], [WHITE, 4, 3, 2, 1, WHITE], "mirrored and reflected");
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL | LAYOUT_BITMAPORIENTATIONPRESERVED]);
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 1, 1, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 1, W)[10..16], [WHITE, 1, 2, 3, 4, WHITE], "mirrored, not reflected");
    // StretchBlt twice as wide: reflected.
    gdi(&ctx, &mut memory, "SetLayout", &[hdc, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "StretchBlt", &[hdc, 0, 2, 8, 1, src, 0, 0, 4, 1, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 2, W)[8..16], [4, 4, 3, 3, 2, 2, 1, 1]);
    // From a mirrored source to a mirrored destination: reflected twice.
    gdi(&ctx, &mut memory, "SetLayout", &[src, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "BitBlt", &[hdc, 0, 3, 4, 1, src, 0, 0, 0x00CC_0020]);
    assert_eq!(&row(&ctx, &mut memory, hdc, 3, W)[12..16], [1, 2, 3, 4]);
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

#[test]
fn text_is_drawn_left_to_right_where_the_mirrored_run_lies() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x300, b"Hi");
    // Unmirrored, for the picture and the width.
    let plain = text_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "TextOutA", &[plain, 0, 0, 0x300, 2]);
    let expected = text_shot(&ctx, &mut memory, plain);
    gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[plain, 0x300, 2, 0x400]);
    let width = i32::from_le_bytes(memory.read_bytes(0x400, 4).unwrap().try_into().unwrap());
    // Mirrored, TA_LEFT at logical x = 5: the run is logical [5, 5 + width),
    // the device's [W2 - 5 - width, W2 - 5), its glyphs not reflected.
    let mirrored = text_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[mirrored, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "TextOutA", &[mirrored, 5, 0, 0x300, 2]);
    let shot = text_shot(&ctx, &mut memory, mirrored);
    let shift = (W2 - 5 - width) as usize;
    let moved: Vec<Vec<u32>> = expected.iter().map(|row| {
        let mut out = vec![WHITE; W2 as usize];
        for (x, &p) in row.iter().enumerate().take(width as usize) {
            out[x + shift] = p;
        }
        out
    }).collect();
    assert_eq!(shot, moved, "the same picture, at the mirrored place");
    // TA_RIGHT at logical W2 ends the run at logical W2: device [0, width).
    let right = text_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[right, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[right, 2]);
    gdi(&ctx, &mut memory, "TextOutA", &[right, W2 as u32, 0, 0x300, 2]);
    assert_eq!(text_shot(&ctx, &mut memory, right), expected);
    // TA_UPDATECP moves the current position forward in logical units.
    let update = text_dc(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "SetLayout", &[update, LAYOUT_RTL]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[update, 1]);
    gdi(&ctx, &mut memory, "MoveToEx", &[update, 3, 0, 0]);
    gdi(&ctx, &mut memory, "TextOutA", &[update, 0, 0, 0x300, 2]);
    gdi(&ctx, &mut memory, "GetCurrentPositionEx", &[update, 0x480]);
    assert_eq!(i32::from_le_bytes(memory.read_bytes(0x480, 4).unwrap().try_into().unwrap()), 3 + width);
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
    gdi(&ctx, &mut memory, "TextOutW", &[mirrored, W2 as u32, 0, 0x300, 2]);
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
    assert_eq!(attrs.text_point(10, 7), (90, 7), "device 89 + 1, unmirrored");
    assert_eq!(attrs.text_point(90, 7), (10, 7), "its own inverse");
    attrs.window_org = (3, 0);
    attrs.viewport_org = (5, 0);
    let (x, _) = attrs.text_point(10, 0);
    let mut ltr = attrs.clone();
    ltr.layout = 0;
    assert_eq!(ltr.lp_to_dp(x, 0).0, attrs.lp_to_dp(10, 0).0 + 1);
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
/// in the System font draw with) on a mirrored DC: its line is where
/// TextOut puts it, not run off the DC's right edge from the mirrored
/// point; DT_RIGHT at the device's left; a prefix's underline under its
/// letter.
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
    // DT_LEFT: TextOut's TA_LEFT at logical 0, the device's right.
    let by_text_out = mirrored(&ctx, &mut memory);
    gdi(&ctx, &mut memory, "TextOutA", &[by_text_out, 0, 0, 0x300, 2]);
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
