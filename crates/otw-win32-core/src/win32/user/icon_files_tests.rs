//! PNG icon images and `.cur` and `.ani` files (#2111), replayed from
//! Windows:
//! `scripts/windows-oracle/icon2111.c`, run 51758548636 of bkielbasa/otw
//! on Windows Server 2025 and Server 2022 (x64), which printed the same
//! but for the bytes ExA leaves past its module name's NUL; kept as
//! `testdata/icon2111-windows.txt` (Server 2025). The images are the
//! probe's, made up here byte for byte.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icon_loaded_tests::{call, process, BYTES, INFO};
use super::icon_planes::{icon_info, icon_planes, IconPlanes, DI_IMAGE, DI_MASK, DI_NORMAL};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

const MEASURED: &str = include_str!("../testdata/icon2111-windows.txt");
const UNDER: u32 = 0x00_FF00;
const OPS: [(&str, u32); 3] = [("DI_NORMAL", DI_NORMAL), ("DI_MASK", DI_MASK), ("DI_IMAGE", DI_IMAGE)];
/// The probe's points in its 256-pixel PNG image and its 32-pixel cursor.
const PNG_AT: [(i32, i32); 8] = [(32, 32), (160, 32), (32, 96), (160, 96), (32, 160), (160, 160), (32, 224), (160, 224)];
const CUR_AT: [(i32, i32); 6] = [(4, 4), (20, 4), (4, 20), (20, 20), (4, 28), (28, 28)];

/// The lines Windows printed for case `name`, up to the next case.
fn case(name: &str) -> Vec<&'static str> {
    let mut lines = MEASURED.lines().skip_while(|line| *line != format!("{name}: made"));
    assert!(lines.next().is_some(), "{name} measured");
    lines.take_while(|line| line.starts_with(' ')).collect()
}

/// The line of case `name` that starts with `what`.
pub(super) fn line(name: &str, what: &str) -> &'static str {
    case(name).into_iter().find(|line| line.trim_start().starts_with(&format!("{what} "))).unwrap_or_else(|| panic!("{name} {what} measured"))
}

/// Its samples (after the colon), their colours.
fn samples(name: &str, what: &str) -> Vec<u32> {
    line(name, what).split(':').nth(1).unwrap().split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap() & 0xFF_FFFF).collect()
}

/// The probe's PNG image: 256 x 256 RGBA, 0x123456 on the left half and
/// 0xBF7F3F on the right, alpha 0xFF, 0x80, 0x40 and 0 in four bands of
/// rows; its deflate stream of stored blocks.
fn png() -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..256u32 {
        raw.push(0u8);
        for x in 0..256u32 {
            let colour: u32 = if x < 128 { 0x12_3456 } else { 0xBF_7F3F };
            let alpha = [0xFFu8, 0x80, 0x40, 0][(y / 64) as usize];
            raw.extend([(colour >> 16) as u8, (colour >> 8) as u8, colour as u8, alpha]);
        }
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (n, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(n + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend(*block);
    }
    zlib.extend((b << 16 | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        out.extend((body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(body);
        let crc = crate::archive::crc32::crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    };
    let mut header = [256u32.to_be_bytes(), 256u32.to_be_bytes()].concat();
    header.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &zlib);
    chunk(b"IEND", &[]);
    out
}

/// The probe's cursor image: 32 x 32, 4 bits (`mono`: 1 bit, black and
/// white), the AND mask 1 in columns 16-31, 0x123456 (entry 5) in rows
/// 0-15, black in 16-23, white (entry 15) in 24-31.
fn cursor_dib(mono: bool) -> Vec<u8> {
    let bits: u32 = if mono { 1 } else { 4 };
    let stride = ((32 * bits).div_ceil(32) * 4) as usize;
    let mut dib: Vec<u8> = [40u32, 32, 64].iter().flat_map(|v| v.to_le_bytes()).collect();
    dib.extend(1u16.to_le_bytes());
    dib.extend((bits as u16).to_le_bytes());
    dib.extend([0u8; 24]);
    let mut palette = vec![0u8; 4 << bits];
    if mono {
        palette[4..7].copy_from_slice(&[0xFF; 3]);
    } else {
        palette[20..23].copy_from_slice(&[0x56, 0x34, 0x12]);
        palette[60..63].copy_from_slice(&[0xFF; 3]);
    }
    dib.extend(palette);
    for y in (0..32).rev() {
        let index: u8 = match (y, mono) {
            (0..16, true) | (16..24, _) => 0,
            (0..16, false) => 5,
            (_, true) => 1,
            _ => 15,
        };
        let mut row = vec![0u8; stride];
        for x in 0..32usize {
            if mono {
                row[x / 8] |= index << (7 - x % 8);
            } else {
                row[x / 2] |= if x % 2 == 1 { index } else { index << 4 };
            }
        }
        dib.extend(row);
    }
    for _ in 0..32 {
        dib.extend([0u8, 0, 0xFF, 0xFF]);
    }
    dib
}

/// An `.ico` (kind 1) or `.cur` (kind 2, hot spot 3, 5) file of one
/// image `side` square.
fn file_of(kind: u8, image: &[u8], side: u32, bits: u8) -> Vec<u8> {
    let side = if side == 256 { 0 } else { side as u8 };
    let mut file = vec![0, 0, kind, 0, 1, 0, side, side, 0, 0];
    file.extend(if kind == 2 { [3, 0, 5, 0] } else { [1, 0, bits, 0] });
    file.extend((image.len() as u32).to_le_bytes());
    file.extend(22u32.to_le_bytes());
    file.extend(image);
    file
}

/// An `.ani` file of one frame, `cur`.
fn ani_of(cur: &[u8]) -> Vec<u8> {
    let mut body = b"ACON".to_vec();
    body.extend(b"anih");
    body.extend(36u32.to_le_bytes());
    body.extend([36u32, 1, 1, 32, 32, 4, 1, 10, 1].iter().flat_map(|v| v.to_le_bytes()));
    body.extend(b"LIST");
    body.extend(((4 + 8 + cur.len() + (cur.len() & 1)) as u32).to_le_bytes());
    body.extend(b"framicon");
    body.extend((cur.len() as u32).to_le_bytes());
    body.extend(cur);
    if cur.len() % 2 == 1 {
        body.push(0);
    }
    let mut file = b"RIFF".to_vec();
    file.extend((body.len() as u32).to_le_bytes());
    file.extend(body);
    file
}

/// GetIconInfo of `icon` as the probe prints it: fIcon, hot spot, the
/// mask's and the colour bitmap's sizes and depths, and their samples at
/// `points` (a monochrome one's XOR half too).
fn info_of(ctx: &ApiContext, memory: &mut Sparse, icon: u32, points: &[(i32, i32)]) -> Vec<String> {
    assert!(icon_info(ctx, memory, icon, u64::from(INFO), None), "{icon:x}: planes");
    let ptr = memory.ptr_size() as u32;
    let at = if ptr == 8 { 16 } else { 12 };
    let mask = memory.read_ptr(INFO + at).unwrap() as u32;
    let colour = memory.read_ptr(INFO + at + ptr).unwrap() as u32;
    let mask = crate::win32::gdi::bitmap_argb(ctx, memory, mask).unwrap();
    let colour = (colour != 0).then(|| crate::win32::gdi::bitmap_argb(ctx, memory, colour).unwrap());
    let size = |s: &crate::win32::gfx::Surface| format!("{}x{} {} bpp", s.width, s.height, s.bits_per_pixel);
    let mut lines = vec![format!(
        "GetIconInfo fIcon {} hot {},{} mask {} colour {}",
        memory.read_u32(INFO).unwrap(),
        memory.read_u32(INFO + 4).unwrap(),
        memory.read_u32(INFO + 8).unwrap(),
        size(&mask),
        colour.as_ref().map_or("NULL".into(), size)
    )];
    let down = |s: &crate::win32::gfx::Surface, side: i32| (side / s.width).max(1);
    let side = if points == PNG_AT { 256 } else { 32 };
    let take = |s: &crate::win32::gfx::Surface, rows_from: i32| points.iter().map(|&(x, y)| s.get(x / down(s, side), y / down(s, side) + rows_from).unwrap() & 0xFF_FFFF).collect::<Vec<u32>>();
    lines.push(format!("mask {:?}", take(&mask, 0)));
    if colour.is_none() {
        lines.push(format!("mask+h {:?}", take(&mask, mask.height / 2)));
    }
    if let Some(colour) = &colour {
        // (Its alpha byte is kept: compared whole below.)
        let whole: Vec<u32> = points.iter().map(|&(x, y)| colour.get(x / down(colour, side), y / down(colour, side)).unwrap()).collect();
        lines.push(format!("colour {whole:08X?}"));
    }
    lines
}

/// What the probe printed of case `name`'s GetIconInfo, as [`info_of`]
/// says it.
fn measured_info(name: &str) -> Vec<String> {
    let head = line(name, "GetIconInfo").trim().to_string();
    let mut lines = vec![head];
    lines.push(format!("mask {:?}", samples(name, "mask")));
    if case(name).iter().any(|line| line.trim_start().starts_with("mask+h ")) {
        lines.push(format!("mask+h {:?}", samples(name, "mask+h")));
    }
    if case(name).iter().any(|line| line.trim_start().starts_with("colour ")) {
        let whole: Vec<u32> = line(name, "colour").split(':').nth(1).unwrap().split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap()).collect();
        lines.push(format!("colour {whole:08X?}"));
    }
    lines
}

/// What the planes of `icon` draw `size` square at the probe's points of
/// an image `side` square, over the probe's background.
fn drawn(ctx: &ApiContext, icon: u32, points: &[(i32, i32)], size: i32, side: i32, flags: u32) -> Vec<u32> {
    let planes = icon_planes(ctx, icon).expect("planes");
    assert_eq!((planes.width, planes.height), (size, size), "{icon:x}: its size");
    points.iter().map(|&(x, y)| planes.pixel(x * size / side, y * size / side, UNDER, flags) & 0xFF_FFFF).collect()
}

/// #2111: a PNG icon image has planes as Windows gives them: drawn by
/// its alpha, its straight colours premultiplied (0x123456 at 0x80 over
/// 0x00FF00 is 0x09992B), its mask 1 only where the alpha is 0, DI_IMAGE
/// its colours; GetIconInfo a 1-bit mask and a 32-bit colour bitmap of
/// its straight colours and alpha, the icon's size, its hot spot the
/// centre. CreateIconFromResourceEx at 256 and at the default size (32).
#[test]
fn png_icon_images_draw_and_give_back_their_planes_as_windows_does() {
    let png = png();
    let planes = IconPlanes::of_dib(&png).expect("a PNG's planes");
    assert!(planes.alpha && !planes.premultiplied && !planes.mono);
    for (op, flags) in OPS {
        let got: Vec<u32> = PNG_AT.iter().map(|&(x, y)| planes.pixel(x, y, UNDER, flags) & 0xFF_FFFF).collect();
        assert_eq!(got, samples("png-resource-256", op), "{op}");
    }
    for ptr in [4, 8] {
        for (name, size, flags, side) in [("png-resource-256", 256, 0, 256), ("png-resource-0", 0, 0x40, 32)] {
            let (ctx, mut memory) = process(ptr);
            memory.write_bytes(BYTES, &png);
            let icon = call(&ctx, &mut memory, "USER32.dll", "CreateIconFromResourceEx", &[BYTES, png.len() as u32, 1, 0x0003_0000, size, size, flags]);
            assert_ne!(icon, 0, "{name}");
            for (op, flags) in OPS {
                assert_eq!(drawn(&ctx, icon, &PNG_AT, side, 256, flags), samples(name, op), "{name} {op}");
            }
            assert_eq!(info_of(&ctx, &mut memory, icon, &PNG_AT), measured_info(name), "{name} ({ptr}-byte pointers)");
        }
    }
}

/// LoadImage(IMAGE_ICON, LR_LOADFROMFILE) of an `.ico` file whose image
/// is a PNG: its planes at 256 and made 32.
#[test]
fn an_ico_file_of_a_png_image_loads_with_its_planes() {
    let root = crate::win32::crt::TestDir::drive("icon-2111-png").kept();
    std::fs::write(root.join("png.ico"), file_of(1, &png(), 256, 32)).unwrap();
    for (name, size) in [("png-file-256", 256), ("png-file-32", 32)] {
        let (ctx, mut memory) = process(4);
        memory.write_bytes(BYTES, b"C:\\png.ico\0");
        let icon = call(&ctx, &mut memory, "USER32.dll", "LoadImageA", &[0, BYTES, 1, size, size, 0x10]);
        assert_ne!(icon, 0, "{name}");
        for (op, flags) in OPS {
            assert_eq!(drawn(&ctx, icon, &PNG_AT, size as i32, 256, flags), samples(name, op), "{name} {op}");
        }
        assert_eq!(info_of(&ctx, &mut memory, icon, &PNG_AT), measured_info(name), "{name}");
    }
}

/// #2111: LoadCursorFromFile and LoadImage(IMAGE_CURSOR, LR_LOADFROMFILE)
/// of a `.cur` file and of an `.ani` file's first frame keep its planes
/// and hot spot: where the mask is 1 the destination XOR the colour
/// (0x00FF00 under 0x123456: 0x12CB56; white inverts it), GetIconInfo
/// fIcon 0 and the file's hot spot; a black and white one no colour
/// bitmap and a mask twice as tall; LoadImage at 16 its planes made 16,
/// the hot spot with them, rounded (3, 5 is 2, 3).
#[test]
fn cur_and_ani_files_keep_their_planes_and_hot_spot() {
    let root = crate::win32::crt::TestDir::drive("icon-2111-cur").kept();
    let cur = file_of(2, &cursor_dib(false), 32, 4);
    std::fs::write(root.join("c.cur"), &cur).unwrap();
    std::fs::write(root.join("m.cur"), file_of(2, &cursor_dib(true), 32, 1)).unwrap();
    std::fs::write(root.join("a.ani"), ani_of(&cur)).unwrap();
    for ptr in [4, 8] {
        for (name, path, size, api) in [
            ("cur-loadcursorfromfile", "c.cur", 32, "LoadCursorFromFileA"),
            ("cur-loadimage", "c.cur", 0, "LoadImageA"),
            ("cur-loadimage-16", "c.cur", 16, "LoadImageA"),
            ("cur-mono", "m.cur", 32, "LoadCursorFromFileA"),
            ("ani-first", "a.ani", 32, "LoadCursorFromFileA"),
        ] {
            let (ctx, mut memory) = process(ptr);
            memory.write_bytes(BYTES, format!("C:\\{path}\0").as_bytes());
            let cursor = match api {
                "LoadImageA" => call(&ctx, &mut memory, "USER32.dll", api, &[0, BYTES, 2, size, size, 0x10]),
                _ => call(&ctx, &mut memory, "USER32.dll", api, &[BYTES]),
            };
            assert_ne!(cursor, 0, "{name}");
            let side = if size == 16 { 16 } else { 32 };
            for (op, flags) in OPS {
                assert_eq!(drawn(&ctx, cursor, &CUR_AT, side, 32, flags), samples(name, op), "{name} {op}");
            }
            assert_eq!(info_of(&ctx, &mut memory, cursor, &CUR_AT), measured_info(name), "{name} ({ptr}-byte pointers)");
        }
    }
}
