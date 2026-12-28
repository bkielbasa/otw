//! LoadImage(IMAGE_BITMAP) as Windows gives it (#2554), replaying
//! `testdata/npp2554-load-windows.txt` (`npp2554.c`, run 52387855603,
//! Windows Server 2025): pictures of 1 to 32 bits as resources and
//! `.bmp` files, scaled, with LR_LOADMAP3DCOLORS and LR_LOADTRANSPARENT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/npp2554-load-windows.txt");
const MODULE: u32 = 0x40_0000;
const PATH: u32 = 0x2_0000;

/// The probe's 4 x 4 pictures: the first, and with 0x200 its greys at
/// the left magenta.
const PICTURE: [Rgb; 16] = [
    0xC0C0C0, 0x808080, 0xDFDFDF, 0xFFFFFF, 0x000000, 0xFF0000, 0xC0C0C0, 0x123456, 0xC0C0C0, 0x00FF00, 0xF0F0F0, 0x808080, 0xFFFFFF, 0x0000FF, 0xDFDFDF, 0xC0C0C0,
];

/// Pixel (x, y) of picture `id`, as `npp2554.c` makes them.
fn pixel(id: u32, x: u32, y: u32) -> Rgb {
    match id / 100 {
        1 if id == 101 => if (x + y) % 3 != 0 { 0xFFFFFF } else { 0 },
        1 => PICTURE[(y * 4 + x) as usize],
        2 if x == 0 && y % 2 == 0 => 0xFF00FF,
        2 => PICTURE[(y * 4 + x) as usize],
        _ => (x * 15 + 10) << 16 | (y * 15 + 10) << 8 | if x == y { 0x40 } else { 0 },
    }
}

/// Picture `id` (its last digits the bits a pixel) as a DIB, 4 x 4, its
/// colour table in the order the colours come.
fn dib(id: u32) -> Vec<u8> {
    let bits = id % 100;
    let mut table: Vec<Rgb> = if bits == 1 { vec![0, 0xFFFFFF] } else { Vec::new() };
    let mut rows = Vec::new();
    for y in 0..4 {
        let mut row = vec![0u8; (4 * bits as usize).div_ceil(32) * 4];
        for x in 0..4 {
            let colour = pixel(id, x, y);
            if bits <= 8 {
                let index = table.iter().position(|c| *c == colour).unwrap_or_else(|| {
                    table.push(colour);
                    table.len() - 1
                });
                let bit = x * bits;
                row[bit as usize / 8] |= (index as u8) << (8 - bits - bit % 8);
            } else {
                let at = (x * bits / 8) as usize;
                row[at..at + 3].copy_from_slice(&colour.to_le_bytes()[..3]);
                if bits == 32 {
                    row[at + 3] = if x % 2 == 0 { 0xFF } else { 0x80 };
                }
            }
        }
        rows.splice(0..0, row);
    }
    let mut out = Vec::new();
    for value in [40u32, 4, 4, 1 | bits << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(value.to_le_bytes());
    }
    if bits <= 8 {
        table.resize(1 << bits, 0);
        out.extend(table.iter().flat_map(|c| c.to_le_bytes()));
    }
    out.extend(rows);
    out
}

/// LoadImageA(module or none, name, IMAGE_BITMAP, cx, cy, flags): the
/// bitmap's picture.
fn load(ctx: &ApiContext, memory: &mut Sparse, args: [u32; 6]) -> Option<Surface> {
    let bitmap = dispatch(ctx, memory, &ImportName::ByName("LoadImageA".into()), &args, 0).unwrap().value;
    let shared = ctx.shared.borrow();
    shared.gdi.bitmap_surface(bitmap).cloned()
}

fn rows(picture: &Surface) -> String {
    (0..picture.height).map(|y| format!(" |{}", (0..picture.width).map(|x| format!(" {:06X}", picture.get(x, y).unwrap() & 0xFF_FFFF)).collect::<String>())).collect()
}

/// Every kept line, pixel by pixel.
#[test]
fn bitmaps_load_at_the_size_and_in_the_colours_windows_gives() {
    let root = crate::win32::crt::TestDir::drive("load2554").kept();
    let mut checked = 0;
    for line in WINDOWS.lines().filter(|l| l.starts_with("load ") || l.starts_with("file ")) {
        let (head, answer) = line.split_once(": ").unwrap();
        let words: Vec<&str> = head.split(' ').collect();
        let id: u32 = words[1].parse().unwrap();
        let (cx, cy) = words[2].split_once('x').unwrap();
        let (cx, cy, flags) = (cx.parse().unwrap(), cy.parse().unwrap(), u32::from_str_radix(words[3], 16).unwrap());
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let there = if id == 999 { 124 } else { id };
        let picture = if words[0] == "load" {
            resource_module(&mut memory, MODULE, 2, there, &dib(there));
            load(&ctx, &mut memory, [MODULE, id, 0, cx, cy, flags])
        } else {
            let data = dib(id);
            let table = if id % 100 <= 8 { 4 << (id % 100) } else { 0 };
            let mut file = b"BM".to_vec();
            for value in [14 + data.len() as u32, 0, 14 + 40 + table] {
                file.extend(value.to_le_bytes());
            }
            file.extend(data);
            std::fs::write(root.join("npp.bmp"), &file).unwrap();
            memory.write_bytes(PATH, b"C:\\npp.bmp\0").unwrap();
            load(&ctx, &mut memory, [0, PATH, 0, cx, cy, flags | 0x10])
        };
        match picture {
            None => assert!(answer.starts_with("none"), "{line}"),
            Some(picture) => {
                let (_, want) = answer.split_once(" |").unwrap_or_else(|| panic!("{line}: a bitmap"));
                assert_eq!(rows(&picture), format!(" |{want}"), "{head}");
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 20, "every line replayed");
}

/// What Notepad++ asks for at 125 % (#2554): a picture of 16 x 16 at 20 x
/// 20 is 20 x 20, its last row and column the picture's.
#[test]
fn a_toolbar_picture_of_16_fills_20() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let mut data = Vec::new();
    for value in [40u32, 16, 16, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
        data.extend(value.to_le_bytes());
    }
    data.extend([0x20, 0x40, 0x60].repeat(16 * 16));
    resource_module(&mut memory, MODULE, 2, 7, &data);
    let picture = load(&ctx, &mut memory, [MODULE, 7, 0, 20, 20, 0x1020]).unwrap();
    assert_eq!((picture.width, picture.height), (20, 20));
    assert!(picture.pixels.iter().all(|p| *p == 0x604020), "no black band");
}

/// A 32-bit one keeps its alpha, blended as its colours are (the probe's
/// columns: 0xFF and 0x80 by turns), whatever the flags; one of 24 bits
/// has none.
#[test]
fn a_32_bit_bitmap_keeps_its_alpha() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    resource_module(&mut memory, MODULE, 2, 132, &dib(132));
    for (side, want) in [(0, vec![0xFF, 0x80, 0xFF, 0x80]), (5, vec![0xFF, 0x9F, 0xBF, 0xDF, 0x80])] {
        let picture = load(&ctx, &mut memory, [MODULE, 132, 0, side, side, 0x1020]).unwrap();
        assert!(picture.alpha);
        let alphas: Vec<u32> = (0..picture.width).map(|x| picture.get(x, 1).unwrap() >> 24).collect();
        assert_eq!(alphas, want, "{side}");
    }
    let mut memory = Sparse::new(4);
    resource_module(&mut memory, MODULE, 2, 124, &dib(124));
    assert!(!load(&ctx, &mut memory, [MODULE, 124, 0, 5, 5, 0x1020]).unwrap().alpha);
}

/// A size no surface can have is no bitmap (#350), a resource's too.
#[test]
fn a_size_too_large_is_no_bitmap() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    resource_module(&mut memory, MODULE, 2, 124, &dib(124));
    assert!(load(&ctx, &mut memory, [MODULE, 124, 0, 0x1_0000, 0x1_0000, 0]).is_none());
    assert_eq!(ctx.shared.borrow().last_error, 8, "ERROR_NOT_ENOUGH_MEMORY");
}
