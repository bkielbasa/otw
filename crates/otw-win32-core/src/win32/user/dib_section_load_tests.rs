//! LoadImage and CopyImage with LR_CREATEDIBSECTION (#2882), replaying
//! `testdata/dib2882-windows.txt` (`dib2882.c`, run 52601030027, Windows
//! Server 2025).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::dispatch_with_memory;

const WINDOWS: &str = include_str!("../testdata/dib2882-windows.txt");
const MODULE: u32 = 0x40_0000;
const PATH: u32 = 0x2_0000;

/// The probe's 4 x 3 bitmap of `bits` bits, as a DIB.
fn dib(bits: u32) -> Vec<u8> {
    let colours = if bits <= 8 { 1u32 << bits } else { 0 };
    let stride = (4 * bits).div_ceil(32) * 4;
    let mut out = Vec::new();
    for value in [40u32, 4, 3, 1 | bits << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(value.to_le_bytes());
    }
    for i in 0..colours {
        out.extend([(i * 3 + 3) as u8, (i * 5 + 2) as u8, (i * 7 + 1) as u8, 0]);
    }
    out.extend((0..stride * 3).map(|i| if bits == 1 { 0xA0 ^ i as u8 } else { (0x11 + i * 9) as u8 }));
    out
}

fn value<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!(" {key}=")).unwrap_or_else(|| panic!("{key}: {line}")) + key.len() + 2;
    line[at..].split(' ').next().unwrap()
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
}

/// Each byte equal to Windows', or, of a 32-bit bitmap made larger, up to
/// 2 of 255 off: its blend at steps that are no whole parts of 256 (#2554).
fn close(ours: &[u8], windows: &[u8], blended: bool, line: &str) {
    assert_eq!(ours.len(), windows.len(), "{line}");
    let off = if blended { 2 } else { 0 };
    assert!(ours.iter().zip(windows).all(|(a, b)| a.abs_diff(*b) <= off), "{ours:02x?}\n{windows:02x?}\n{line}");
}

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter_map(|c| (c as char).to_digit(16).map(|d| d as u8)).collect();
    digits.chunks_exact(2).map(|pair| pair[0] << 4 | pair[1]).collect()
}

/// The bitmap as the kept line has it: its DIB section's layout and bytes,
/// or none, and the pixels drawn.
fn check(ctx: &ApiContext, memory: &mut Sparse, bitmap: u32, line: &str) {
    let found = {
        let shared = ctx.shared.borrow();
        match shared.gdi.objects.get(&bitmap) {
            Some(gdi::GdiObject::Bitmap(b)) => (b.surface.clone(), b.dib.clone()),
            _ => panic!("no bitmap: {line}"),
        }
    };
    let (surface, section) = found;
    assert_eq!(format!("{}x{}", surface.width, surface.height), value(line, "size"), "{line}");
    let drawn: String = (0..3.min(surface.height))
        .flat_map(|y| (0..4.min(surface.width)).map(move |x| (x, y)))
        .map(|(x, y)| {
            let rgb = surface.get(x, y).unwrap();
            format!("{:06x},", (rgb & 0xFF) << 16 | (rgb & 0xFF00) | (rgb >> 16 & 0xFF))
        })
        .collect();
    let blended = value(line, "scaled") == "1" && value(line, "bits") == "32";
    close(&hex(&drawn), &hex(value(line, "drawn")), blended, line);
    // (The second `bits=`: whether the program has them. The first is the
    // source's depth.)
    let has_bits = line.rsplit_once(" bits=").unwrap().1.split(' ').next().unwrap();
    assert_eq!(u8::from(section.is_some()).to_string(), has_bits, "{line}");
    let Some(section) = section else { return };
    assert_eq!(section.bpp.to_string(), value(line, "bpp"), "{line}");
    assert_eq!(section.height.to_string(), value(line, "height"), "{line}");
    let stride = (section.width as usize * usize::from(section.bpp)).div_ceil(32) * 4;
    assert_eq!(stride.to_string(), value(line, "stride"), "{line}");
    if section.bpp <= 8 {
        assert_eq!(section.colors.len().to_string(), value(line, "used"), "{line}");
    }
    let masks = section.masks.map_or("0,0,0".to_owned(), |(r, g, b)| format!("{r:x},{g:x},{b:x}"));
    assert_eq!(masks, value(line, "masks"), "{line}");
    let mut bytes = memory.read_bytes(section.bits, (stride * section.height as usize).min(64)).unwrap();
    let mut want = hex(value(line, "data"));
    want.truncate(bytes.len());
    if section.bpp == 16 {
        // The bit 5-5-5 leaves unused.
        for pixel in bytes.chunks_mut(2).chain(want.chunks_mut(2)) {
            pixel[1] &= 0x7F;
        }
    }
    close(&bytes, &want, blended, line);
}

#[test]
fn bitmaps_load_and_copy_into_dib_sections_as_on_windows() {
    let root = crate::win32::crt::TestDir::drive("load2882").kept();
    let mut checked = 0;
    for line in WINDOWS.lines() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let bits: u32 = value(line, "bits").parse().unwrap();
        let data = dib(bits);
        resource_module(&mut memory, MODULE, 2, bits, &data);
        let section = if value(line, "section") == "1" { 0x2000 } else { 0 };
        let scaled = value(line, "scaled") == "1";
        let (cx, cy) = if scaled { (8, 6) } else { (0, 0) };
        let bitmap = if line.starts_with("load ") {
            if value(line, "file") == "1" {
                let offset = 14 + 40 + if bits <= 8 { 4 << bits } else { 0 };
                let mut file = b"BM".to_vec();
                for field in [14 + data.len() as u32, 0, offset] {
                    file.extend(field.to_le_bytes());
                }
                file.extend(&data);
                std::fs::write(root.join("dib.bmp"), &file).unwrap();
                memory.write_bytes(PATH, b"C:\\dib.bmp\0").unwrap();
                call(&ctx, &mut memory, "LoadImageA", &[0, PATH, 0, cx, cy, section | 0x10])
            } else {
                call(&ctx, &mut memory, "LoadImageA", &[MODULE, bits, 0, cx, cy, section])
            }
        } else {
            let source = call(&ctx, &mut memory, "LoadImageA", &[MODULE, bits, 0, 0, 0, section]);
            let flags = u32::from_str_radix(value(line, "flags"), 16).unwrap();
            let copy = call(&ctx, &mut memory, "CopyImage", &[source, 0, cx, cy, flags]);
            assert_ne!(copy, source, "{line}");
            copy
        };
        check(&ctx, &mut memory, bitmap, line);
        checked += 1;
    }
    assert_eq!(checked, WINDOWS.lines().count());
    assert!(checked > 70, "{checked}");
}

/// LR_COPYDELETEORG destroys the source; a handle that is no bitmap fails.
#[test]
fn copy_image_of_a_bitmap_deletes_the_source_when_asked_and_refuses_no_bitmap() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    resource_module(&mut memory, MODULE, 2, 24, &dib(24));
    let source = call(&ctx, &mut memory, "LoadImageA", &[MODULE, 24, 0, 0, 0, 0x2000]);
    let copy = call(&ctx, &mut memory, "CopyImage", &[source, 0, 0, 0, 0x2000 | 0x8]);
    assert!(copy != 0 && !ctx.shared.borrow().gdi.objects.contains_key(&source));
    assert_eq!(call(&ctx, &mut memory, "CopyImage", &[source, 0, 0, 0, 0]), 0);
}
