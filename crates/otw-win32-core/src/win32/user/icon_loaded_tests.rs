//! What icons and cursors loaded from icon images draw and give back
//! (#2106), replayed from Windows: `scripts/windows-oracle/icon2106.c`,
//! run 51738112494 of bkielbasa/otw on Windows Server 2025 and Server
//! 2022 (x64), which printed the same; kept as
//! `testdata/icon2106-windows.txt`. The images are the probe's, made up
//! here byte for byte: 16 x 16, the AND mask 1 in columns 8-15, the
//! colour 0x123456 in rows 0-7.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icon_planes::{draw_icon, icon_info, icon_planes, IconPlanes, DI_IMAGE, DI_MASK, DI_NORMAL};
use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext, GuestMemory},
};

const MEASURED: &str = include_str!("../testdata/icon2106-windows.txt");

const SIDE: u32 = 16;
const AREA: u32 = 32;
const BACKGROUND: u32 = 0x00_FF00;
const LIT: u32 = 0x12_3456;
/// The probe's sample points, in the icon's pixels.
const AT: [(u32, u32); 10] = [(2, 2), (10, 2), (2, 10), (10, 10), (6, 6), (14, 6), (6, 14), (14, 14), (2, 4), (10, 4)];
pub(super) const BYTES: u32 = 0x2_0000;
pub(super) const INFO: u32 = 0x3_0000;
const SECTION_BMI: u32 = 0x3_1000;
const SECTION_BITS_AT: u32 = 0x3_2000;
pub(super) const MODULE: u32 = 0x40_0000;
const OPS: [&str; 4] = ["DrawIcon", "DI_NORMAL", "DI_MASK", "DI_IMAGE"];

pub(super) fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// A process of `ptr` bytes a pointer (4 or 8) and its memory.
pub(super) fn process(ptr: u32) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr == 8;
    (ctx, Sparse::new(ptr))
}

/// The lines Windows printed for case `name`, up to the next case.
fn case(name: &str) -> Vec<&'static str> {
    let mut lines = MEASURED.lines().skip_while(|line| *line != format!("{name}: icon made"));
    assert!(lines.next().is_some(), "{name} measured");
    lines.take_while(|line| line.starts_with(' ')).collect()
}

/// The samples of the line of case `name` that starts with `what`.
fn measured(name: &str, what: &str) -> Vec<u32> {
    let line = case(name).into_iter().find(|line| line.trim_start().starts_with(&format!("{what} "))).unwrap_or_else(|| panic!("{name} {what} measured"));
    line.split(':').nth(1).unwrap().split_whitespace().map(|v| u32::from_str_radix(v, 16).unwrap()).collect()
}

/// The probe's icon image (`make` in icon2106.c): a DIB twice as tall,
/// palette for 1, 4 and 8 bits, XOR bits and AND mask bottom-up.
fn image(bits: u32, lit: u32, alpha: bool) -> Vec<u8> {
    let colours = if bits <= 8 { 1usize << bits } else { 0 };
    let stride = ((SIDE * bits).div_ceil(32) * 4) as usize;
    let index = match bits {
        1 => 1,
        4 => 5,
        _ => 200,
    };
    let mut dib: Vec<u8> = [40u32, SIDE, 2 * SIDE].iter().flat_map(|v| v.to_le_bytes()).collect();
    dib.extend(1u16.to_le_bytes());
    dib.extend((bits as u16).to_le_bytes());
    dib.extend([0u8; 24]);
    let mut palette = vec![0u8; colours * 4];
    if colours > 0 {
        palette[index * 4..index * 4 + 3].copy_from_slice(&[lit as u8, (lit >> 8) as u8, (lit >> 16) as u8]);
    }
    dib.extend(palette);
    for y in (0..SIDE).rev() {
        let mut row = vec![0u8; stride];
        let on = y < 8;
        for x in 0..SIDE as usize {
            match bits {
                1 if on => row[x / 8] |= 0x80 >> (x % 8),
                4 if on => row[x / 2] |= if x % 2 == 1 { index as u8 } else { (index as u8) << 4 },
                8 if on => row[x] = index as u8,
                24 | 32 => {
                    let at = x * bits as usize / 8;
                    if on {
                        row[at..at + 3].copy_from_slice(&[lit as u8, (lit >> 8) as u8, (lit >> 16) as u8]);
                    }
                    if bits == 32 {
                        row[at + 3] = if !alpha { 0 } else if y % 8 < 4 { 0xFF } else if y % 8 < 6 { 0x80 } else { 0 };
                    }
                }
                _ => {}
            }
        }
        dib.extend(row);
    }
    for _ in 0..SIDE {
        dib.extend([0x00u8, 0xFF, 0, 0]);
    }
    dib
}

/// Case `name`'s image: its depth, colour and alpha.
pub(super) fn image_of(name: &str) -> Vec<u8> {
    match name {
        "mono" => image(1, 0xFF_FFFF, false),
        "pal1" => image(1, LIT, false),
        "pal4" | "cur4" | "file4" => image(4, LIT, false),
        "pal8" => image(8, LIT, false),
        "rgb24" => image(24, LIT, false),
        "zero32" => image(32, LIT, false),
        _ => image(32, LIT, true),
    }
}

/// As the probe loads case `name` with CreateIconFromResourceEx (a
/// cursor's bytes with its hot spot, 3, 5, in front).
fn loaded(ctx: &ApiContext, memory: &mut Sparse, name: &str) -> u32 {
    let mut bytes = image_of(name);
    let icon = name != "cur4";
    if !icon {
        bytes.splice(0..0, [3u8, 0, 5, 0]);
    }
    memory.write_bytes(BYTES, &bytes);
    call(ctx, memory, "USER32.dll", "CreateIconFromResourceEx", &[BYTES, bytes.len() as u32, icon as u32, 0x0003_0000, 0, 0, 0])
}

/// A memory DC with a 32 x 32 32-bit top-down DIB section selected and
/// where its bits are.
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
    let bits = memory.read_ptr(SECTION_BITS_AT).unwrap() as u32;
    (dc, bits)
}

/// What DrawIcon (`op`) or DrawIconEx 16 x 16 with `op`'s flags draws of
/// `icon` onto the background: the ten samples, their colours.
fn drawn(ctx: &ApiContext, memory: &mut Sparse, icon: u32, op: &str) -> Vec<u32> {
    let (dc, bits) = canvas(ctx, memory);
    for n in 0..AREA * AREA {
        memory.write_u32(bits + 4 * n, BACKGROUND);
    }
    let (size, flags, scale) = match op {
        "DrawIcon" => ((32, 32), DI_NORMAL, 2),
        "DI_NORMAL" => ((16, 16), DI_NORMAL, 1),
        "DI_MASK" => ((16, 16), DI_MASK, 1),
        _ => ((16, 16), DI_IMAGE, 1),
    };
    assert!(draw_icon(ctx, memory, dc, 0, 0, icon, size, flags), "{icon:x}: planes kept");
    AT.iter().map(|&(x, y)| memory.read_u32(bits + 4 * (y * scale * AREA + x * scale)).unwrap() & 0xFF_FFFF).collect()
}

/// The colours of Windows' samples (its DIB section also got the alpha
/// byte of an alpha icon's pixels, which OTW's drawing does not write).
fn colours(values: Vec<u32>) -> Vec<u32> {
    values.into_iter().map(|v| v & 0xFF_FFFF).collect()
}

const DEPTHS: [&str; 7] = ["mono", "pal1", "pal4", "pal8", "rgb24", "zero32", "alpha32"];

/// #2106: a loaded icon of each depth draws as Windows draws it: where
/// its mask is 1 the destination XOR the colour (0x00FF00 under 0x123456:
/// 0x12CB56; a monochrome one's white inverts it), DI_MASK the mask,
/// DI_IMAGE the colour; a 32-bit one with all alpha 0 by its mask, one
/// with alpha by its alpha, straight colours premultiplied (0x09992B at
/// 0x80). For a 32-bit and a 64-bit program alike.
#[test]
fn loaded_icons_of_every_depth_draw_their_planes_as_windows_does() {
    for ptr in [4, 8] {
        for name in DEPTHS.iter().chain(&["cur4"]) {
            for op in OPS {
                let (ctx, mut memory) = process(ptr);
                let icon = loaded(&ctx, &mut memory, name);
                assert_ne!(icon, 0, "{name}");
                assert_eq!(drawn(&ctx, &mut memory, icon, op), colours(measured(name, op)), "{name} {op} ({ptr}-byte pointers)");
            }
        }
    }
}

/// What GetIconInfo gave back of case `name` on Windows: fIcon, the hot
/// spot, the mask's size and the colour bitmap's (None: NULL).
fn measured_info(name: &str) -> (u32, (u32, u32), (i32, i32), Option<(i32, i32, u16)>) {
    let line = case(name).into_iter().find(|line| line.trim_start().starts_with("GetIconInfo")).unwrap();
    let words: Vec<&str> = line.split_whitespace().collect();
    let pair = |text: &str, by: char| {
        let (a, b) = text.split_once(by).unwrap();
        (a.parse::<i32>().unwrap(), b.parse::<i32>().unwrap())
    };
    let hot = pair(words[4], ',');
    let colour = (words[10] != "NULL").then(|| {
        let (w, h) = pair(words[10], 'x');
        (w, h, words[11].parse().unwrap())
    });
    assert_eq!(words[7], "1", "a 1-bit mask");
    (words[2].parse().unwrap(), (hot.0 as u32, hot.1 as u32), pair(words[6], 'x'), colour)
}

/// GetIconInfo of a loaded icon gives back the planes it was loaded with
/// (icon2106.c): a 1-bit mask and a 32-bit colour bitmap of 0x00RRGGBB
/// (an alpha one's straight, alpha and all); a black-and-white 1-bit one
/// no colour bitmap and a mask twice as tall, AND above XOR; an icon's
/// hot spot its centre, a cursor's its own. ICONINFO as each width lays
/// it out.
#[test]
fn get_icon_info_of_a_loaded_icon_gives_back_its_planes() {
    for ptr in [4u32, 8] {
        for name in DEPTHS.iter().chain(&["cur4"]) {
            let (ctx, mut memory) = process(ptr);
            let icon = loaded(&ctx, &mut memory, name);
            assert!(icon_info(&ctx, &mut memory, icon, u64::from(INFO), None), "{name}");
            let (is_icon, hot, mask_size, colour_size) = measured_info(name);
            assert_eq!(memory.read_u32(INFO), Some(is_icon), "{name} fIcon");
            assert_eq!((memory.read_u32(INFO + 4).unwrap(), memory.read_u32(INFO + 8).unwrap()), hot, "{name} hot spot");
            let at = if ptr == 8 { 16 } else { 12 };
            let mask = memory.read_ptr(INFO + at).unwrap() as u32;
            let colour = memory.read_ptr(INFO + at + ptr).unwrap() as u32;
            let mask = crate::win32::gdi::bitmap_argb(&ctx, &mut memory, mask).unwrap();
            assert_eq!(((mask.width, mask.height), mask.bits_per_pixel), (mask_size, 1), "{name} mask");
            let got = |surface: &crate::win32::gfx::Surface, rows_from: u32| AT.iter().map(|&(x, y)| surface.get(x as i32, (y + rows_from) as i32).unwrap()).collect::<Vec<u32>>();
            assert_eq!(colours(got(&mask, 0)), measured(name, "mask"), "{name} mask");
            if mask.height == 2 * SIDE as i32 {
                assert_eq!(colours(got(&mask, SIDE)), measured(name, "mask+16"), "{name} XOR plane");
            }
            match colour_size {
                None => assert_eq!(colour, 0, "{name}: no colour bitmap"),
                Some((w, h, bits)) => {
                    let colour = crate::win32::gdi::bitmap_argb(&ctx, &mut memory, colour).unwrap();
                    assert_eq!((colour.width, colour.height, colour.bits_per_pixel), (w, h, bits), "{name} colour");
                    assert_eq!(got(&colour, 0), measured(name, "colour"), "{name} colour");
                }
            }
        }
    }
}

/// GetIconInfoEx: the same fields after its cbSize, the bitmaps at 16
/// (and 20 or 24), its resource id and names left empty.
#[test]
fn get_icon_info_ex_lays_the_same_out_after_its_size() {
    for (ptr, wide, bitmaps, size) in [(4u32, true, 16u32, 1068u32), (8, true, 16, 1080), (4, false, 16, 548), (8, false, 16, 560)] {
        let (ctx, mut memory) = process(ptr);
        let icon = loaded(&ctx, &mut memory, "cur4");
        memory.write_bytes(INFO, &vec![0xAA; size as usize]);
        memory.write_u32(INFO, size);
        assert!(icon_info(&ctx, &mut memory, icon, u64::from(INFO), Some(wide)));
        assert_eq!(memory.read_u32(INFO), Some(size), "cbSize left");
        assert_eq!([memory.read_u32(INFO + 4), memory.read_u32(INFO + 8), memory.read_u32(INFO + 12)], [Some(0), Some(3), Some(5)]);
        assert_ne!(memory.read_ptr(INFO + bitmaps).unwrap(), 0, "the mask");
        assert_ne!(memory.read_ptr(INFO + bitmaps + ptr).unwrap(), 0, "the colour bitmap");
        let names = INFO + bitmaps + 2 * ptr;
        let names_len = 2 + 2 * 260 * if wide { 2 } else { 1 };
        assert!(memory.read_bytes(names, names_len).unwrap().iter().all(|&b| b == 0), "no resource id or names");
    }
    let (ctx, mut memory) = process(4);
    assert!(!icon_info(&ctx, &mut memory, 0x1234, u64::from(INFO), None), "no such icon");
}

/// A module at MODULE whose resources are `resources` (type, id, bytes),
/// one language each.
pub(super) fn module_with(memory: &mut Sparse, resources: &[(u32, u32, Vec<u8>)]) {
    let base = MODULE;
    memory.write_u32(base + 0x3c, 0x80);
    memory.write_bytes(base + 0x80, b"PE\0\0");
    let optional = base + 0x98;
    memory.write_bytes(optional, &0x10bu16.to_le_bytes());
    memory.write_u32(optional + 92, 16);
    memory.write_u32(optional + 96 + 16, 0x1000);
    let root = base + 0x1000;
    let count = resources.len() as u32;
    let directory = |memory: &mut Sparse, at: u32, entries: u32| memory.write_bytes(at + 12, &[0, 0, entries as u8, 0]);
    directory(memory, root, count);
    let mut next = 16 + 8 * count;
    let mut data_at = 0x4000u32;
    for (n, (kind, id, data)) in resources.iter().enumerate() {
        let (names, languages, entry) = (next, next + 24, next + 48);
        next += 64;
        memory.write_u32(root + 16 + 8 * n as u32, *kind);
        memory.write_u32(root + 20 + 8 * n as u32, 0x8000_0000 | names);
        directory(memory, root + names, 1);
        memory.write_u32(root + names + 16, *id);
        memory.write_u32(root + names + 20, 0x8000_0000 | languages);
        directory(memory, root + languages, 1);
        memory.write_u32(root + languages + 16, 0x409);
        memory.write_u32(root + languages + 20, entry);
        memory.write_u32(root + entry, data_at);
        memory.write_u32(root + entry + 4, data.len() as u32);
        memory.write_bytes(base + data_at, data);
        data_at += (data.len() as u32).next_multiple_of(0x1000);
    }
}

/// An icon group (RT_GROUP_ICON, 14) of one 16 x 16 image, `RT_ICON` 1,
/// or a cursor group (RT_GROUP_CURSOR, 12) of `RT_CURSOR` 1.
pub(super) fn group(bits: u16, bytes: u32, cursor: bool) -> Vec<u8> {
    let mut group: Vec<u8> = [0u16, if cursor { 2 } else { 1 }, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    if cursor {
        group.extend([16u16, 32, 1, bits].iter().flat_map(|v| v.to_le_bytes()));
    } else {
        group.extend([16u8, 16, 16, 0]);
        group.extend([1u16, bits].iter().flat_map(|v| v.to_le_bytes()));
    }
    group.extend(bytes.to_le_bytes());
    group.extend(1u16.to_le_bytes());
    group
}

/// LoadIcon, LoadImage(IMAGE_ICON) and LoadCursor of a module's own
/// resources keep the image's planes: DrawIcon and DrawIconEx draw them
/// as Windows draws the same image (the destination XOR the colour
/// where the mask is 1), LoadIcon's at the system's size (32).
#[test]
fn icons_and_cursors_of_a_modules_resources_draw_their_planes() {
    let pal4 = image_of("pal4");
    let mut cursor = vec![3u8, 0, 5, 0];
    cursor.extend(&pal4);
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        module_with(&mut memory, &[(14, 1, group(4, pal4.len() as u32, false)), (3, 1, pal4.clone()), (12, 2, group(4, cursor.len() as u32, true)), (1, 1, cursor.clone())]);
        let icon = call(&ctx, &mut memory, "USER32.dll", "LoadIconA", &[MODULE, 1]);
        assert_eq!(icon_planes(&ctx, icon).map(|p| (p.width, p.height)), Some((32, 32)), "LoadIcon: the system's size");
        for op in OPS {
            assert_eq!(drawn(&ctx, &mut memory, icon, op), colours(measured("pal4", op)), "LoadIcon {op}");
        }
        let sized = call(&ctx, &mut memory, "USER32.dll", "LoadImageA", &[MODULE, 1, 1, 16, 16, 0]);
        assert_eq!(icon_planes(&ctx, sized).map(|p| (p.width, p.height)), Some((16, 16)), "LoadImage at 16");
        assert_eq!(drawn(&ctx, &mut memory, sized, "DI_NORMAL"), colours(measured("file4", "DI_NORMAL")));
        let pointer = call(&ctx, &mut memory, "USER32.dll", "LoadCursorA", &[MODULE, 2]);
        assert_eq!(icon_planes(&ctx, pointer).and_then(|p| p.hot), Some((3, 5)), "the cursor's hot spot");
        for op in OPS {
            assert_eq!(drawn(&ctx, &mut memory, pointer, op), colours(measured("cur4", op)), "LoadCursor {op}");
        }
    }
}

/// LoadImage(IMAGE_ICON, LR_LOADFROMFILE) of an `.ico` file: its image,
/// planes and all, as Windows loads it (file4, file32).
#[test]
fn an_ico_file_loads_with_its_planes() {
    let root = crate::win32::crt::TestDir::drive("icon-2106").kept();
    for (name, bits) in [("file4", 4u8), ("file32", 32)] {
        let dib = image_of(name);
        let mut file: Vec<u8> = vec![0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, bits, 0];
        file.extend((dib.len() as u32).to_le_bytes());
        file.extend(22u32.to_le_bytes());
        file.extend(&dib);
        std::fs::write(root.join(format!("{name}.ico")), file).unwrap();
        let (ctx, mut memory) = process(4);
        memory.write_bytes(BYTES, format!("C:\\{name}.ico\0").as_bytes());
        let icon = call(&ctx, &mut memory, "USER32.dll", "LoadImageA", &[0, BYTES, 1, 16, 16, 0x10]);
        assert_ne!(icon, 0, "{name}");
        for op in OPS {
            assert_eq!(drawn(&ctx, &mut memory, icon, op), colours(measured(name, op)), "{name} {op}");
        }
        memory.write_bytes(BYTES, b"C:\\missing.ico\0");
        assert_eq!(call(&ctx, &mut memory, "USER32.dll", "LoadImageA", &[0, BYTES, 1, 16, 16, 0x10]), 0, "no such file");
    }
}

/// CopyIcon, CopyImage and DuplicateIcon give another handle that draws
/// alike (icon2106.c); DuplicateIcon's still does once the first is
/// destroyed. CopyImage to a size scales the planes.
#[test]
fn copies_of_a_loaded_icon_are_other_handles_that_draw_alike() {
    let (ctx, mut memory) = process(4);
    let icon = loaded(&ctx, &mut memory, "pal4");
    let copy = call(&ctx, &mut memory, "USER32.dll", "CopyIcon", &[icon]);
    let image = call(&ctx, &mut memory, "USER32.dll", "CopyImage", &[icon, 1, 0, 0, 0]);
    let duplicate = call(&ctx, &mut memory, "SHELL32.dll", "DuplicateIcon", &[0, icon]);
    assert!(![copy, image, duplicate].contains(&icon) && copy != image && image != duplicate);
    call(&ctx, &mut memory, "USER32.dll", "DestroyIcon", &[icon]);
    assert!(icon_planes(&ctx, icon).is_none(), "the first destroyed");
    for (what, handle) in [("copyicon", copy), ("copyimage", image), ("duplicate", duplicate)] {
        for op in ["DI_NORMAL", "DI_MASK"] {
            assert_eq!(drawn(&ctx, &mut memory, handle, op), colours(measured(what, op)), "{what} {op}");
        }
    }
    let big = call(&ctx, &mut memory, "USER32.dll", "CopyImage", &[copy, 1, 32, 32, 0]);
    assert_eq!(icon_planes(&ctx, big).map(|p| (p.width, p.height)), Some((32, 32)));
    // LR_COPYRETURNORG at its own size: the same handle.
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "CopyImage", &[copy, 1, 16, 16, 4]), copy);
}

/// The planes an icon image gives: AND bits as they are, the colours
/// by the palette, monochrome only for a black and white one, a 32-bit
/// one's alpha only when some is set; cut short or a PNG, none.
#[test]
fn planes_of_an_icon_image() {
    let mono = IconPlanes::of_dib(&image_of("mono")).unwrap();
    assert!(mono.mono && !mono.alpha);
    assert_eq!((mono.width, mono.height), (16, 16));
    assert_eq!((mono.and[0], mono.and[8], mono.image[0], mono.image[16 * 8]), (false, true, 0xFF_FFFF, 0));
    assert!(!IconPlanes::of_dib(&image_of("pal1")).unwrap().mono, "1 bit of other colours");
    assert!(!IconPlanes::of_dib(&image_of("zero32")).unwrap().alpha, "all alpha 0: by the mask");
    let alpha = IconPlanes::of_dib(&image_of("alpha32")).unwrap();
    assert!(alpha.alpha && !alpha.premultiplied);
    assert_eq!(alpha.image[4 * 16], 0x8012_3456, "straight");
    assert_eq!(alpha.pixel(0, 4, BACKGROUND, DI_NORMAL), 0x09_992B);
    let dib = image_of("pal8");
    assert!(IconPlanes::of_dib(&dib[..dib.len() - 1]).is_none(), "cut short");
    assert!(IconPlanes::of_dib(b"\x89PNG\r\n\x1a\n").is_none());
    // Scaled by nearest neighbour, a hot spot with it.
    let cursor = IconPlanes { hot: Some((3, 5)), ..IconPlanes::of_dib(&dib).unwrap() };
    let big = cursor.scaled(32, 32);
    assert_eq!((big.width, big.and.len(), big.hot), (32, 1024, Some((6, 10))));
    assert_eq!((big.and[15], big.and[16], big.image[0], big.image[32 * 16]), (false, true, LIT, 0));
}
