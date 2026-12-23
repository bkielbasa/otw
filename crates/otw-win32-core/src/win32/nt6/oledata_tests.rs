//! `oledata` against what Windows answered (`com1607.c` round 2, run
//! 51310164134, Server 2025 64-bit; 32-bit alike but for the
//! METAFILEPICT's size, 16).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, x86, Sparse};

const WINDOWS: &str = include_str!("testdata/com1607-windows.txt");

fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"))
}

fn k32(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    win32(ctx, m, "KERNEL32.dll", name, args)
}

fn gdi(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    win32(ctx, m, "GDI32.dll", name, args)
}

fn dup(ctx: &ApiContext, m: &mut Sparse, handle: u32, format: u32, flags: u32) -> u32 {
    crate::win32::nt6::testing::call(ctx, m, "OleDuplicateData", &[handle.into(), format.into(), flags.into()]) as u32
}

#[test]
fn global_memory_is_duplicated_moveable_unless_other_flags_are_asked_for() {
    for (ctx, mut m) in [x64(), x86()] {
        let custom = 0xC0F0;
        for (label, alloc, format, flags) in [
            ("text-moveable-0", 2, 1, 0),
            ("text-fixed-0", 0, 1, 0),
            ("text-moveable-moveable", 2, 1, 2),
            ("text-moveable-ddeshare", 2, 1, 0x2002),
            ("text-moveable-zeroinit", 2, 1, 0x40),
            ("custom-moveable-0", 2, custom, 0),
            ("cf0-moveable-0", 2, 0, 0),
            ("hdrop-moveable-0", 2, 15, 0),
        ] {
            let source = k32(&ctx, &mut m, "GlobalAlloc", &[alloc, 10]);
            let data = k32(&ctx, &mut m, "GlobalLock", &[source]);
            m.write_bytes(data, b"abcdefghij").unwrap();
            k32(&ctx, &mut m, "GlobalUnlock", &[source]);
            let copy = dup(&ctx, &mut m, source, format, flags);
            let size = k32(&ctx, &mut m, "GlobalSize", &[copy]);
            let kept = k32(&ctx, &mut m, "GlobalFlags", &[copy]) & !0xFF;
            let at = k32(&ctx, &mut m, "GlobalLock", &[copy]);
            let equal = m.read_bytes(at, 10).unwrap() == b"abcdefghij";
            k32(&ctx, &mut m, "GlobalUnlock", &[copy]);
            let line = format!("dup {label} nonnull={} same={} size={size} flags={kept:04x} fixed={} equal={}", u8::from(copy != 0), u8::from(copy == source), u8::from(at == copy), u8::from(equal));
            assert_eq!(line, windows(&format!("dup {label} ")));
        }
        assert_eq!(dup(&ctx, &mut m, 0, 1, 0), 0);
        assert_eq!(dup(&ctx, &mut m, 0, 2, 0), 0);
    }
}

#[test]
fn bitmaps_palettes_and_metafiles_are_copied_as_new_objects() {
    for (ctx, mut m) in [x64(), x86()] {
        // A 4 x 3, 32-bit bitmap.
        let bits: Vec<u8> = (1..=12u32).flat_map(u32::to_le_bytes).collect();
        m.write_bytes(0x2000, &bits).unwrap();
        let bitmap = gdi(&ctx, &mut m, "CreateBitmap", &[4, 3, 1, 32, 0x2000]);
        let copy = dup(&ctx, &mut m, bitmap, 2, 0);
        gdi(&ctx, &mut m, "GetObjectW", &[copy, 32, 0x2100]);
        let (w, h, planes_bits) = (m.read_u32(0x2104).unwrap(), m.read_u32(0x2108).unwrap(), m.read_u32(0x2110).unwrap());
        gdi(&ctx, &mut m, "GetBitmapBits", &[copy, 48, 0x2200]);
        let equal = m.read_bytes(0x2200, 48).unwrap() == bits;
        let line = format!(
            "dup bitmap nonnull={} same={} type={} w={w} h={h} bpp={} planes={} equal={}",
            u8::from(copy != 0),
            u8::from(copy == bitmap),
            gdi(&ctx, &mut m, "GetObjectType", &[copy]),
            planes_bits >> 16,
            planes_bits & 0xFFFF,
            u8::from(equal)
        );
        assert_eq!(line, windows("dup bitmap "));
        // A palette of three.
        m.write_bytes(0x3000, &[0, 3, 3, 0, 1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9, 0]).unwrap();
        let palette = gdi(&ctx, &mut m, "CreatePalette", &[0x3000]);
        let copy = dup(&ctx, &mut m, palette, 9, 0);
        m.write_u32(0x3100, 0).unwrap();
        gdi(&ctx, &mut m, "GetObjectW", &[copy, 2, 0x3100]);
        gdi(&ctx, &mut m, "GetPaletteEntries", &[copy, 0, 3, 0x3200]);
        let equal = m.read_bytes(0x3200, 12).unwrap() == [1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9, 0];
        let line = format!(
            "dup palette nonnull={} same={} type={} n={} equal={}",
            u8::from(copy != 0),
            u8::from(copy == palette),
            gdi(&ctx, &mut m, "GetObjectType", &[copy]),
            m.read_u32(0x3100).unwrap() & 0xFFFF,
            u8::from(equal)
        );
        assert_eq!(line, windows("dup palette "));
        // An enhanced metafile: a copy of its records.
        let dc = gdi(&ctx, &mut m, "CreateEnhMetaFileA", &[0, 0, 0, 0]);
        gdi(&ctx, &mut m, "Rectangle", &[dc, 1, 2, 30, 40]);
        let emf = gdi(&ctx, &mut m, "CloseEnhMetaFile", &[dc]);
        let copy = dup(&ctx, &mut m, emf, 14, 0);
        let (size, original) = (gdi(&ctx, &mut m, "GetEnhMetaFileBits", &[copy, 0, 0]), gdi(&ctx, &mut m, "GetEnhMetaFileBits", &[emf, 0, 0]));
        let line = format!("dup emf nonnull={} same={} type={}", u8::from(copy != 0), u8::from(copy == emf), gdi(&ctx, &mut m, "GetObjectType", &[copy]));
        assert!(windows("dup emf ").starts_with(&line), "{line}");
        assert_eq!(size, original);
        // A METAFILEPICT: its metafile copied too.
        let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[0]);
        gdi(&ctx, &mut m, "Rectangle", &[dc, 1, 2, 30, 40]);
        let metafile = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        let x64 = m.ptr_size() == 8;
        let picture = k32(&ctx, &mut m, "GlobalAlloc", &[2, if x64 { 24 } else { 16 }]);
        let at = k32(&ctx, &mut m, "GlobalLock", &[picture]);
        m.write_bytes(at, &[8, 0, 0, 0, 100, 0, 0, 0, 200, 0, 0, 0]).unwrap();
        m.write_ptr(at + if x64 { 16 } else { 12 }, metafile.into()).unwrap();
        k32(&ctx, &mut m, "GlobalUnlock", &[picture]);
        let copy = dup(&ctx, &mut m, picture, 3, 0);
        let size = k32(&ctx, &mut m, "GlobalSize", &[copy]);
        let flags = k32(&ctx, &mut m, "GlobalFlags", &[copy]) & !0xFF;
        let at = k32(&ctx, &mut m, "GlobalLock", &[copy]);
        let (mm, x, y) = (m.read_u32(at).unwrap(), m.read_u32(at + 4).unwrap(), m.read_u32(at + 8).unwrap());
        let new = m.read_ptr(at + if x64 { 16 } else { 12 }).unwrap() as u32;
        let (bits, original) = (gdi(&ctx, &mut m, "GetMetaFileBitsEx", &[new, 0, 0]), gdi(&ctx, &mut m, "GetMetaFileBitsEx", &[metafile, 0, 0]));
        let line = format!(
            "dup mfp nonnull={} same={} size={size} flags={flags:04x} mm={mm} x={x} y={y} samemf={} mftype={}",
            u8::from(copy != 0),
            u8::from(copy == picture),
            u8::from(new == metafile),
            gdi(&ctx, &mut m, "GetObjectType", &[new])
        );
        if x64 {
            assert!(windows("dup mfp ").starts_with(&line), "{line}");
        }
        assert_eq!(bits, original);
    }
}

const MINE: [u8; 16] = [0x07, 0x16, 0x07, 0x16, 0x07, 0x16, 0x07, 0x16, 0x16, 0x07, 0x16, 0x07, 0x16, 0x07, 0x16, 0x07];

/// A compound file of one directory sector whose root entry has `class`.
fn compound(class: [u8; 16]) -> Vec<u8> {
    let mut file = vec![0u8; 1024];
    file[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    file[0x1E] = 9;
    file[0x30..0x34].copy_from_slice(&0u32.to_le_bytes());
    file[512 + 0x50..512 + 0x60].copy_from_slice(&class);
    file
}

#[test]
fn a_files_class_is_its_compound_root_or_its_extensions() {
    let root = crate::win32::crt::TestDir::drive("getclassfile1607").kept();
    let dir = root.join("t");
    std::fs::create_dir_all(&dir).unwrap();
    let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
    crate::win32::registry::set_string(&format!("{classes}\\.bmp"), "", b"Paint.Picture");
    crate::win32::registry::set_string(&format!("{classes}\\Paint.Picture\\CLSID"), "", b"{D3E34B21-9D75-101A-8C3D-00AA001A1652}");
    // .txt's ProgID has no class.
    crate::win32::registry::set_string(&format!("{classes}\\.txt"), "", b"txtfile");
    for name in ["plain.txt", "plain.xyz1607", "plain.bmp", "noext"] {
        std::fs::write(dir.join(name), b"hello").unwrap();
    }
    std::fs::write(dir.join("classed.xyz1607"), compound(MINE)).unwrap();
    std::fs::write(dir.join("unclassed.xyz1607"), compound([0; 16])).unwrap();
    std::fs::write(dir.join("unclassed.bmp"), compound([0; 16])).unwrap();
    let ctx = crate::win32::ApiContext::default();
    for (label, path) in [
        ("missing-txt", "C:\\t\\missing.txt"),
        ("plain-txt", "C:\\t\\plain.txt"),
        ("plain-xyz1607", "C:\\t\\plain.xyz1607"),
        ("plain-bmp", "C:\\t\\plain.bmp"),
        ("plain-noext", "C:\\t\\noext"),
        ("compound-classed-xyz", "C:\\t\\classed.xyz1607"),
        ("compound-unclassed-xyz", "C:\\t\\unclassed.xyz1607"),
        ("compound-unclassed-bmp", "C:\\t\\unclassed.bmp"),
        ("dir", "C:\\t"),
        ("empty", ""),
    ] {
        let (hr, clsid) = class_file(&ctx, path);
        let out: String = clsid.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(format!("cls {label} hr={hr:08x} out={out}"), windows(&format!("cls {label} ")));
    }
    // Through the call: a NULL path, a NULL out.
    let (ctx, mut m) = x64();
    m.write_bytes(0x100, &[0xAA; 16]).unwrap();
    assert_eq!(crate::win32::nt6::testing::call(&ctx, &mut m, "GetClassFile", &[0, 0x100]), MK_E_CANTOPENFILE);
    assert_eq!(m.read_bytes(0x100, 16).unwrap(), [0; 16]);
    assert_eq!(windows("cls null "), "cls null hr=800401ea out=00000000000000000000000000000000");
    assert_eq!(format!("cls nullout hr={:08x}", crate::win32::nt6::testing::call(&ctx, &mut m, "GetClassFile", &[0x200, 0])), windows("cls nullout"));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}
