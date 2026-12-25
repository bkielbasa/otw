//! An ILC_COLOR32 image list given a 32-bit bitmap with alpha (#2096),
//! replayed from Windows: `scripts/windows-oracle/il2096.c`, run
//! 51733877889 of bkielbasa/otw on Windows Server 2025 and Server 2022
//! (x64), which printed the same; kept as `testdata/il2096-windows.txt`
//! (comctl32 5) and `testdata/il2096v6-windows.txt` (comctl32 6).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const V5: &str = include_str!("../testdata/il2096-windows.txt");
const V6: &str = include_str!("../testdata/il2096v6-windows.txt");

const W: u32 = 11;
const H: u32 = 7;
const BACKGROUND: u32 = 0x00F0_F0F0;
/// The probe's columns of row 3 (1: 0xFF00FF at alpha 0; 4: black at
/// 0xFF; 7: 0x402010 at 0x80; 10: 0x123456 at 0xFF).
const COLUMNS: [u32; 4] = [1, 4, 7, 10];
const BMI: u32 = 0x1_0000;
const BITS_AT: u32 = 0x1_0100;
const MASK_BITS: u32 = 0x1_0200;

/// What Windows drew of case `name` with ImageList_DrawEx(ILD_NORMAL,
/// CLR_DEFAULT, CLR_DEFAULT), by column.
fn measured(text: &str, name: &str) -> Vec<u32> {
    let mut lines = text.lines().skip_while(|line| *line != format!("{name}: count 1"));
    assert!(lines.next().is_some(), "{name} measured");
    let line = lines.next().unwrap();
    assert!(line.trim_start().starts_with("DrawEx-normal"), "{line}");
    line.split(':').nth(1).unwrap().split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap()).collect()
}

/// As the probe: the 11 x 7 image as a 32-bit top-down DIB section (every
/// alpha 0 for `alpha` false), added to a new list made with `flags` by
/// ImageList_Add (`how` 1: with a mask, 1 in columns 0-2) or
/// ImageList_AddMasked(0xFF00FF) (`how` 2); then drawn at (0, 0) of a
/// bitmap filled with the background. The drawn pixels at `COLUMNS`.
fn drawn(comctl6: bool, flags: u32, alpha: bool, how: u32) -> Vec<u32> {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().uxtheme.themed = comctl6;
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let gdi = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let mut bmi: Vec<u8> = [40u32, W, (-(H as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    bmi.extend(1u16.to_le_bytes());
    bmi.extend(32u16.to_le_bytes());
    bmi.extend([0u8; 24]);
    memory.write_bytes(BMI, &bmi);
    let section = gdi(&mut memory, "CreateDIBSection", &[0, BMI, 0, BITS_AT, 0, 0]);
    assert_ne!(section, 0);
    let bits = memory.read_u64(BITS_AT).unwrap() as u32;
    for y in 0..H {
        for x in 0..W {
            let value: u32 = match x {
                0..=2 => 0x00FF_00FF,
                3..=5 => 0xFF00_0000,
                6..=8 => 0x8040_2010,
                _ => 0xFF12_3456,
            };
            memory.write_u32(bits + 4 * (y * W + x), if alpha { value } else { value & 0xFF_FFFF });
        }
    }
    let list = dispatch(&ctx, &mut memory, "ImageList_Create", &[W, H, flags, 4, 4]).unwrap().value;
    let added = match how {
        1 => {
            memory.write_bytes(MASK_BITS, &[0xE0, 0].repeat(H as usize));
            let mask = gdi(&mut memory, "CreateBitmap", &[W, H, 1, 1, MASK_BITS]);
            dispatch(&ctx, &mut memory, "ImageList_Add", &[list, section, mask]).unwrap().value
        }
        2 => dispatch(&ctx, &mut memory, "ImageList_AddMasked", &[list, section, 0x00FF_00FF]).unwrap().value,
        _ => dispatch(&ctx, &mut memory, "ImageList_Add", &[list, section, 0]).unwrap().value,
    };
    assert_eq!(added, 0);
    let dc = gdi(&mut memory, "CreateCompatibleDC", &[0]);
    let target = gdi(&mut memory, "CreateBitmap", &[16, 8, 1, 32, 0]);
    gdi(&mut memory, "SelectObject", &[dc, target]);
    let brush = gdi(&mut memory, "CreateSolidBrush", &[BACKGROUND]);
    gdi(&mut memory, "SelectObject", &[dc, brush]);
    gdi(&mut memory, "PatBlt", &[dc, 0, 0, 16, 8, 0x00F0_0021]);
    let ok = dispatch(&ctx, &mut memory, "ImageList_DrawEx", &[list, 0, dc, 0, 0, W, H, CLR_DEFAULT, CLR_DEFAULT, 0]).unwrap().value;
    assert_eq!(ok, 1);
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.bitmap_surface(target).unwrap();
    COLUMNS.iter().map(|&x| surface.get(x as i32, 3).unwrap() & 0xFF_FFFF).collect()
}

/// Every column as Windows drew it, column 7's alpha 0x80 blended with
/// comctl32 6 (0x402010 over 0xF0F0F0: 0x988880, #2105).
fn agrees(text: &str, name: &str, comctl6: bool, flags: u32, alpha: bool, how: u32) {
    let windows = measured(text, name);
    let otw = drawn(comctl6, flags, alpha, how);
    for (i, column) in COLUMNS.iter().enumerate() {
        assert_eq!(otw[i], windows[i] & 0xFF_FFFF, "{name} (comctl32 {}): column {column}", if comctl6 { 6 } else { 5 });
    }
}

/// comctl32 6's ILC_COLOR24 list given the same bitmap: its alpha-0
/// magenta white, the 0x80 pixel blended over white (0x9F8F87), opaque.
#[test]
fn comctl32_6_blends_an_ilc_color24_lists_alpha_bitmap_over_white() {
    agrees(V6, "color24", true, 0x18, true, 0);
    agrees(V5, "color24", false, 0x18, true, 0);
}

/// #2096: Total Commander's path header buttons: an ILC_COLOR32 list
/// given a 32-bit DIB whose transparent colour (0xFF00FF) is at alpha 0
/// and no mask. comctl32 6 draws by the alpha; OTW drew the magenta.
#[test]
fn comctl32_6_draws_an_ilc_color32_lists_images_by_their_alpha() {
    agrees(V6, "color32", true, 0x20, true, 0);
    agrees(V6, "color32-mask-null", true, 0x21, true, 0);
    // With a mask or a colour key too: the alpha decides.
    agrees(V6, "color32-mask", true, 0x21, true, 1);
    agrees(V6, "color32-addmasked", true, 0x21, true, 2);
}

/// No alpha set anywhere: opaque, or by the mask, in either version.
#[test]
fn a_bitmap_without_alpha_is_opaque_or_drawn_by_its_mask() {
    for (text, v6) in [(V6, true), (V5, false)] {
        agrees(text, "color32-noalpha", v6, 0x20, false, 0);
        agrees(text, "color32-mask-noalpha", v6, 0x21, false, 1);
    }
}

/// comctl32 5 leaves the alpha out: the magenta shows without a mask,
/// the mask or colour key decides with one.
#[test]
fn comctl32_5_leaves_out_the_alpha() {
    agrees(V5, "color32", false, 0x20, true, 0);
    agrees(V5, "color32-mask-null", false, 0x21, true, 0);
    agrees(V5, "color32-mask", false, 0x21, true, 1);
    agrees(V5, "color32-addmasked", false, 0x21, true, 2);
}
