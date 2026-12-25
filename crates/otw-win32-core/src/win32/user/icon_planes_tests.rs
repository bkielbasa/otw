//! What a program's own icons and cursors draw where their AND mask is 1
//! (#2081), replayed from Windows: `scripts/windows-oracle/icon2081.c`,
//! run 51725854485 of bkielbasa/otw on Windows Server 2025 and Server
//! 2022 (x64), which printed the same; kept as
//! `testdata/icon2081-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icon_planes::{draw_icon_planes, icon_planes, IconPlanes, DI_IMAGE, DI_MASK, DI_NORMAL};
use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext, GuestMemory},
};

const MEASURED: &str = include_str!("../testdata/icon2081-windows.txt");

const SIDE: u32 = 16;
const AREA: u32 = 32;
const BACKGROUND: u32 = 0x00_FF00;
/// The probe's sample points, in the icon's pixels.
const AT: [(u32, u32); 8] = [(2, 2), (10, 2), (2, 10), (10, 10), (6, 6), (14, 6), (6, 14), (14, 14)];
const PLANES: u32 = 0x1_0000;
const BMI: u32 = 0x1_1000;
const DIB_BITS: u32 = 0x1_2000;
const INFO: u32 = 0x1_3000;
const SECTION_BMI: u32 = 0x1_4000;
const SECTION_BITS_AT: u32 = 0x1_5000;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// What Windows drew of case `name` with `op` (DrawIcon, DI_NORMAL,
/// DI_MASK, DI_IMAGE): the eight samples.
fn measured(name: &str, op: &str) -> Vec<u32> {
    let mut lines = MEASURED.lines().skip_while(|line| *line != format!("{name}: icon made"));
    assert!(lines.next().is_some(), "{name} measured");
    let line = lines.take(4).find(|line| line.trim_start().starts_with(op)).unwrap_or_else(|| panic!("{name} {op} measured"));
    line.split(':').nth(1).unwrap().split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap()).collect()
}

/// The probe's planes: AND 0 in columns 0-7 and 1 in 8-15; XOR (or the
/// colour) set in rows 0-7. Rows of whole WORDs, top down.
fn and_plane() -> Vec<u8> {
    (0..SIDE).flat_map(|_| [0x00u8, 0xFF]).collect()
}

fn xor_plane() -> Vec<u8> {
    (0..SIDE).flat_map(|y| if y < 8 { [0xFFu8, 0xFF] } else { [0, 0] }).collect()
}

/// As the probe makes each case: the icon's handle.
fn made(ctx: &ApiContext, memory: &mut Sparse, name: &str) -> u32 {
    let (and, xor) = (and_plane(), xor_plane());
    match name {
        "createicon" | "cursor" => {
            memory.write_bytes(PLANES, &and);
            memory.write_bytes(PLANES + 0x100, &xor);
            if name == "cursor" {
                call(ctx, memory, "USER32.dll", "CreateCursor", &[0x40_0000, 0, 0, SIDE, SIDE, PLANES, PLANES + 0x100])
            } else {
                call(ctx, memory, "USER32.dll", "CreateIcon", &[0x40_0000, SIDE, SIDE, 1, 1, PLANES, PLANES + 0x100])
            }
        }
        _ => {
            let mono = name == "mono";
            let mut bits = and.clone();
            if mono {
                bits.extend(&xor);
            }
            memory.write_bytes(PLANES, &bits);
            let mask = call(ctx, memory, "GDI32.dll", "CreateBitmap", &[SIDE, if mono { 2 * SIDE } else { SIDE }, 1, 1, PLANES]);
            let colour = if mono {
                0
            } else {
                // A display-format bitmap filled from a top-down DIB of
                // 24 bits, or of 32 with alpha 0xFF in rows 0-3 and 8-11.
                let bpp: u16 = if name == "alpha" { 32 } else { 24 };
                let screen = call(ctx, memory, "USER32.dll", "GetDC", &[0]);
                let colour = call(ctx, memory, "GDI32.dll", "CreateCompatibleBitmap", &[screen, SIDE, SIDE]);
                let mut bmi: Vec<u8> = [40u32, SIDE, (-(SIDE as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
                bmi.extend(1u16.to_le_bytes());
                bmi.extend(bpp.to_le_bytes());
                bmi.extend([0u8; 24]);
                memory.write_bytes(BMI, &bmi);
                let pixels: Vec<u8> = (0..SIDE * SIDE)
                    .flat_map(|n| {
                        let y = n / SIDE;
                        let mut pixel = if y < 8 { vec![0x56u8, 0x34, 0x12] } else { vec![0, 0, 0] };
                        if bpp == 32 {
                            pixel.push(if y % 8 < 4 { 0xFF } else { 0 });
                        }
                        pixel
                    })
                    .collect();
                memory.write_bytes(DIB_BITS, &pixels);
                assert_eq!(call(ctx, memory, "GDI32.dll", "SetDIBits", &[screen, colour, 0, SIDE, DIB_BITS, BMI, 0]), SIDE);
                colour
            };
            for (at, value) in [(0, 1), (4, 0), (8, 0), (12, mask), (16, colour)] {
                memory.write_u32(INFO + at, value);
            }
            call(ctx, memory, "USER32.dll", "CreateIconIndirect", &[INFO])
        }
    }
}

/// A memory DC with a 32 x 32 32-bit top-down DIB section selected and
/// its bits: the DC and where the bits are.
fn canvas(ctx: &ApiContext, memory: &mut Sparse) -> (u32, u32) {
    let dc = call(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let mut bmi: Vec<u8> = [40u32, AREA, (-(AREA as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    bmi.extend(1u16.to_le_bytes());
    bmi.extend(32u16.to_le_bytes());
    bmi.extend([0u8; 24]);
    memory.write_bytes(SECTION_BMI, &bmi);
    let section = call(ctx, memory, "GDI32.dll", "CreateDIBSection", &[dc, SECTION_BMI, 0, SECTION_BITS_AT, 0, 0]);
    assert_ne!(section, 0);
    call(ctx, memory, "GDI32.dll", "SelectObject", &[dc, section]);
    (dc, memory.read_u32(SECTION_BITS_AT).unwrap())
}

/// Draw case `name`'s planes as `op` does onto the background and read
/// back the samples.
fn drawn(name: &str, op: &str) -> Vec<u32> {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let icon = made(&ctx, &mut memory, name);
    assert_ne!(icon, 0, "{name}");
    let planes = icon_planes(&ctx, icon).unwrap_or_else(|| panic!("{name}: planes kept"));
    let (dc, bits) = canvas(&ctx, &mut memory);
    for n in 0..AREA * AREA {
        memory.write_u32(bits + 4 * n, BACKGROUND);
    }
    // DrawIcon: DI_NORMAL at the system's icon size (32, the probe's
    // SM_CXICON); DrawIconEx 16 x 16.
    let (size, flags, scale) = match op {
        "DrawIcon" => ((32, 32), DI_NORMAL, 2),
        "DI_NORMAL" => ((16, 16), DI_NORMAL, 1),
        "DI_MASK" => ((16, 16), DI_MASK, 1),
        _ => ((16, 16), DI_IMAGE, 1),
    };
    draw_icon_planes(&ctx, &mut memory, dc, 0, 0, &planes, size, flags);
    AT.iter().map(|&(x, y)| memory.read_u32(bits + 4 * (y * scale * AREA + x * scale)).unwrap()).collect()
}

/// The colour where OTW and Windows are compared: Windows' DIB section
/// also gets the alpha byte an alpha icon's pixels have (0xFF), which
/// OTW's drawing does not write.
fn colours(values: &[u32]) -> Vec<u32> {
    values.iter().map(|v| v & 0xFF_FFFF).collect()
}

/// #2081: a colour icon draws, where its mask is 1, the destination XOR
/// the colour (0x00FF00 under 0x123456: 0x12CB56); DI_MASK copies the
/// mask, DI_IMAGE the colour.
#[test]
fn a_colour_icon_draws_the_destination_xor_its_colour_where_the_mask_is_1() {
    for op in ["DrawIcon", "DI_NORMAL", "DI_MASK", "DI_IMAGE"] {
        assert_eq!(colours(&drawn("colour24", op)), colours(&measured("colour24", op)), "colour24 {op}");
    }
}

/// With alpha set the alpha says what DI_NORMAL shows; DI_MASK still
/// copies the mask and DI_IMAGE the colour as the bitmap has it.
#[test]
fn an_alpha_icon_is_blended_by_its_alpha_and_its_planes_still_drawn_alone() {
    for op in ["DrawIcon", "DI_NORMAL", "DI_MASK", "DI_IMAGE"] {
        assert_eq!(colours(&drawn("alpha", op)), colours(&measured("alpha", op)), "alpha {op}");
    }
}

/// A monochrome icon (CreateIconIndirect of a mask alone, CreateIcon of
/// one bit) and a cursor (CreateCursor): AND 1 / XOR 1 inverts the
/// destination, AND 0 / XOR 1 is white.
#[test]
fn monochrome_icons_and_cursors_invert_the_destination_where_and_and_xor_are_1() {
    for name in ["mono", "createicon", "cursor"] {
        for op in ["DrawIcon", "DI_NORMAL", "DI_MASK", "DI_IMAGE"] {
            assert_eq!(colours(&drawn(name, op)), colours(&measured(name, op)), "{name} {op}");
        }
    }
}

/// The planes read: CreateCursor's rows are padded to a WORD, a set AND
/// bit is true, a set XOR bit white.
#[test]
fn planes_of_bits_read_a_word_a_row() {
    let planes = IconPlanes::of_bits(3, 2, &[0x20, 0, 0x80, 0], &[0x40, 0, 0x80, 0]).unwrap();
    assert_eq!(planes.and, [false, false, true, true, false, false]);
    assert_eq!(planes.image, [0, 0xFF_FFFF, 0, 0xFF_FFFF, 0, 0]);
    assert_eq!(planes.pixel(0, 1, 0x12_3456, DI_NORMAL), 0xED_CBA9, "AND 1 / XOR 1 inverts");
    assert_eq!(planes.pixel(2, 0, 0x12_3456, DI_NORMAL), 0x12_3456, "AND 1 / XOR 0 leaves it");
    assert!(IconPlanes::of_bits(0, 1, &[], &[]).is_none());
}
