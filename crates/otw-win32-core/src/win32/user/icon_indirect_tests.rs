//! Icons a program builds itself from bitmaps (CreateIconIndirect),
//! replayed from what Windows drew of them: `scripts/windows-oracle/
//! icon2070.c`, run 51712731702 of bkielbasa/otw on Windows Server 2025
//! and Server 2022 (x64), which printed the same; kept as
//! `testdata/icon2070-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext, GuestMemory},
};

const MEASURED: &str = include_str!("../testdata/icon2070-windows.txt");

const SIDE: i32 = 16;
/// The colour bitmap's pixels (0x123456) and what the probe filled its
/// DIB section with before drawing (0x00FF00).
const COLOUR: u32 = 0x12_3456;
const BACKGROUND: u32 = 0x00_FF00;
const ROWS: [i32; 4] = [0, 7, 8, 15];
const COLUMNS: [i32; 4] = [0, 4, 12, 15];
const MASK_BITS: u32 = 0x1_0000;
const BMI: u32 = 0x1_1000;
const DIB_BITS: u32 = 0x1_2000;
const INFO: u32 = 0x1_3000;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// The pixels Windows drew of case `name`: by row of `ROWS`, the columns
/// of `COLUMNS`.
fn measured(name: &str) -> Vec<[u32; 4]> {
    let mut lines = MEASURED.lines().skip_while(|line| !line.starts_with(&format!("{name}: icon made")));
    assert!(lines.next().is_some(), "{name} measured");
    lines
        .take(4)
        .map(|line| {
            let values: Vec<u32> = line.split(':').nth(1).unwrap().split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap()).collect();
            [values[0], values[1], values[2], values[3]]
        })
        .collect()
}

/// As the probe: the mask with CreateBitmap(16, 16, 1, 1, bits) (rows of
/// whole WORDs, top down), its top half 0 (or all of it), the colour
/// with CreateCompatibleBitmap of the screen's DC filled by SetDIBits
/// from a bottom-up DIB of `bpp` bits (32: alpha `alpha.0` in the left
/// half, `alpha.1` in the right), and CreateIconIndirect of the two: the
/// icon's image, None where it is not drawn.
fn made(bpp: u16, alpha: (u8, u8), mask_all_shown: bool) -> Vec<Option<u32>> {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let mask: Vec<u8> = (0..SIDE).flat_map(|y| if y < SIDE / 2 || mask_all_shown { [0u8, 0] } else { [0xFF, 0xFF] }).collect();
    memory.write_bytes(MASK_BITS, &mask);
    let mask = call(&ctx, &mut memory, "GDI32.dll", "CreateBitmap", &[SIDE as u32, SIDE as u32, 1, 1, MASK_BITS]);
    assert_ne!(mask, 0);
    let screen = call(&ctx, &mut memory, "USER32.dll", "GetDC", &[0]);
    let colour = call(&ctx, &mut memory, "GDI32.dll", "CreateCompatibleBitmap", &[screen, SIDE as u32, SIDE as u32]);
    assert_ne!(colour, 0);
    let mut bmi: Vec<u8> = [40u32, SIDE as u32, SIDE as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    bmi.extend(1u16.to_le_bytes());
    bmi.extend(bpp.to_le_bytes());
    bmi.extend([0u8; 24]);
    memory.write_bytes(BMI, &bmi);
    let pixels: Vec<u8> = (0..SIDE * SIDE)
        .flat_map(|n| {
            let mut pixel = vec![0x56u8, 0x34, 0x12];
            if bpp == 32 {
                pixel.push(if n % SIDE < SIDE / 2 { alpha.0 } else { alpha.1 });
            }
            pixel
        })
        .collect();
    memory.write_bytes(DIB_BITS, &pixels);
    assert_eq!(call(&ctx, &mut memory, "GDI32.dll", "SetDIBits", &[screen, colour, 0, SIDE as u32, DIB_BITS, BMI, 0]), SIDE as u32);
    // ICONINFO { fIcon TRUE, hot spot, mask, colour }.
    for (at, value) in [(0, 1), (4, 0), (8, 0), (12, mask), (16, colour)] {
        memory.write_u32(INFO + at, value);
    }
    let icon = call(&ctx, &mut memory, "USER32.dll", "CreateIconIndirect", &[INFO]);
    assert_ne!(icon, 0);
    let image = ctx.shared.borrow().gui.icons.get(&icon).cloned().expect("an icon to draw").large;
    assert_eq!((image.width, image.height), (SIDE, SIDE));
    image.pixels
}

/// The icon OTW made shows the colour where Windows drew it and nothing
/// where Windows left the background. (Where the mask is 1 under a
/// colour that is not black, Windows draws the background XOR the
/// colour; OTW's icon images have no such pixels and show nothing:
/// skipped, #2081.) How many pixels were compared.
fn agrees(name: &str, image: &[Option<u32>]) -> usize {
    let mut compared = 0;
    for (row, drawn) in ROWS.iter().zip(measured(name)) {
        for (column, windows) in COLUMNS.iter().zip(drawn) {
            let expected = match windows & 0xFF_FFFF {
                COLOUR => Some(COLOUR),
                BACKGROUND => None,
                _ => continue,
            };
            assert_eq!(image[(row * SIDE + column) as usize], expected, "{name}: row {row}, column {column} (Windows drew {windows:08X})");
            compared += 1;
        }
    }
    compared
}

/// #2070: Total Commander makes its button bar's icons from its cache
/// file so, a display-format (32-bit) colour bitmap filled from a 24-bit
/// DIB: its alpha bytes all 0, the mask says what shows. OTW read them
/// as alpha and the buttons were empty.
#[test]
fn an_icon_whose_32_bit_colour_has_no_alpha_shows_by_its_mask() {
    for (name, bpp) in [("rgb24", 24), ("rgb32-a0", 32)] {
        let image = made(bpp, (0, 0), false);
        assert_eq!(agrees(name, &image), 8, "{name}");
        // The mask's top half is shown in the colour, its bottom half not.
        assert_eq!(image.iter().filter(|p| **p == Some(COLOUR)).count(), (SIDE * SIDE / 2) as usize, "{name}");
    }
}

/// With any alpha set, the alpha says what shows, and the mask not
/// (#875's Qt icons): the left half, whatever the mask says.
#[test]
fn an_icon_whose_32_bit_colour_has_alpha_shows_by_its_alpha_not_its_mask() {
    for (name, all_shown) in [("rgb32-aff", false), ("rgb32-aff-m0", true)] {
        let image = made(32, (0xFF, 0), all_shown);
        assert_eq!(agrees(name, &image), 16, "{name}");
    }
}
