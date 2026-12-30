//! An SS_BITMAP static and a bitmap with alpha (#2994: the icon of
//! PrusaSlicer's message box was a black square), replayed from Windows
//! Server 2025 (`scripts/windows-oracle/stat2994.c`, run 52690278880,
//! kept as `testdata/stat2994-windows.txt`; Server 2022 the same).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const ORACLE: &str = include_str!("../testdata/stat2994-windows.txt");

/// The probe's columns of pixels, 0xAARRGGBB.
const MIXED: [u32; 8] = [0x0000_0000, 0x8080_0000, 0xFF00_00FF, 0x00C8_C800, 0x80FF_FFFF, 0x0164_6464, 0xFF00_0000, 0x401E_140A];
const RAMP: [u32; 8] = [0x8001_0203, 0x807F_7F7F, 0x80FF_FFFF, 0x7FC8_6432, 0xFEFF_FFFF, 0x03FF_8001, 0xC864_3219, 0x00FF_FFFF];

const HWND: u32 = 0x400;
const SS_BITMAP: u32 = 0x5000_000E; // WS_CHILD | WS_VISIBLE | SS_BITMAP

/// The hexadecimal words of the line beginning `key` of SS_BITMAP's `case`.
fn windows(case: &str, key: &str) -> Vec<u32> {
    let line = ORACLE
        .lines()
        .skip_while(|l| !l.starts_with(&format!("  {case}:")))
        .find_map(|l| l.trim_start().strip_prefix(key))
        .expect("the case in Windows' output");
    line.split_whitespace().map(|w| u32::from_str_radix(w, 16).unwrap()).collect()
}

fn setup(themed: bool, style: u32, size: (i32, i32)) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    shared.uxtheme.themed = themed;
    shared.gui.windows.push(crate::win32::GuestWindow {
        hwnd: HWND,
        class: "Static".into(),
        style,
        width: size.0,
        height: size.1,
        ..Default::default()
    });
    drop(shared);
    (ctx, Sparse::new(4))
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    gdi::dispatch(ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value
}

/// A top-down 32-bit (or 24-bit) DIB section, its pixels written into
/// its bits after it was made, as a program does.
fn section(ctx: &ApiContext, memory: &mut Sparse, bpp: u16, width: u32, pixels: &[u32]) -> u32 {
    let height = pixels.len() as u32 / width;
    let header: Vec<u8> = [40u32, width, (-(height as i32)) as u32]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .chain([1u16, bpp].iter().flat_map(|v| v.to_le_bytes()))
        .chain([0u8; 24])
        .collect();
    memory.write_bytes(0x2_0000, &header);
    let bitmap = gdi(ctx, memory, "CreateDIBSection", &[0, 0x2_0000, 0, 0x2_0100, 0, 0]);
    let bits = memory.read_u32(0x2_0100).unwrap();
    let bytes = usize::from(bpp / 8);
    let stride = (width as usize * bytes).next_multiple_of(4);
    for (i, pixel) in pixels.iter().enumerate() {
        let at = i / width as usize * stride + i % width as usize * bytes;
        memory.write_bytes(bits + at as u32, &pixel.to_le_bytes()[..bytes]);
    }
    bitmap
}

/// Give the static `bitmap`; what STM_GETIMAGE then answers.
fn give(ctx: &ApiContext, memory: &mut Sparse, bitmap: u32) -> u32 {
    static_proc(ctx, memory, HWND, STM_SETIMAGE, 0, bitmap);
    static_proc(ctx, memory, HWND, STM_GETIMAGE, 0, 0)
}

/// The static painted into a memory bitmap of `size`, its pixels' colours.
fn painted(ctx: &ApiContext, memory: &mut Sparse, size: (i32, i32)) -> Vec<u32> {
    let target = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(size.0, size.1, 24), dib: None }));
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    gdi(ctx, memory, "SelectObject", &[hdc, target]);
    let window = ctx.shared.borrow().gui.window(HWND).cloned().unwrap();
    paint_static_bitmap(ctx, memory, &window, hdc);
    let shared = ctx.shared.borrow();
    shared.gdi.bitmap_surface(target).unwrap().pixels.iter().map(|&p| p & 0xFF_FFFF).collect()
}

#[test]
fn the_static_keeps_windows_premultiplied_copy_of_a_bitmap_with_alpha() {
    for (case, columns) in [("dib32 mixed alpha", MIXED), ("dib32 ramp", RAMP)] {
        let (ctx, mut memory) = setup(true, SS_BITMAP, (8, 1));
        let bitmap = section(&ctx, &mut memory, 32, 8, &columns);
        let copy = give(&ctx, &mut memory, bitmap);
        assert_ne!(copy, bitmap, "{case}");
        let copy = gdi::bitmap_argb(&ctx, &mut memory, copy).unwrap();
        assert_eq!((copy.pixels.clone(), copy.bits_per_pixel), (windows(case, "bits"), 32), "{case}");

        // Blended onto the probe's green brush, stretched to 16 columns.
        let mut screen = gfx::Surface::new(16, 1, 32);
        screen.pixels.fill(0x00_FF00);
        blend_over(&mut screen, &gfx::Region::from_rect(Rect::new(0, 0, 16, 1)), &copy, Rect::new(0, 0, 16, 1));
        let shown: Vec<u32> = screen.pixels.iter().map(|&p| p & 0xFF_FFFF).collect();
        assert_eq!(shown, windows(case, "screen"), "{case}");
    }
}

#[test]
fn only_version_6_copies_and_only_a_32_bit_bitmap_with_some_alpha() {
    let opaque: Vec<u32> = MIXED.iter().map(|p| p | 0xFF00_0000).collect();
    let clear: Vec<u32> = MIXED.iter().map(|p| p & 0x00FF_FFFF).collect();
    for (themed, bpp, pixels, copied) in [(true, 32, &opaque[..], true), (true, 32, &clear[..], false), (true, 24, &clear[..], false), (false, 32, &MIXED[..], false)] {
        let (ctx, mut memory) = setup(themed, SS_BITMAP, (8, 1));
        let bitmap = section(&ctx, &mut memory, bpp, 8, pixels);
        assert_eq!(give(&ctx, &mut memory, bitmap) != bitmap, copied, "themed {themed}, {bpp} bits");
    }
}

#[test]
fn a_dib_sections_bits_are_the_picture_and_stretch_over_the_static() {
    // (No alpha anywhere: kept as given, copied as it is.)
    for themed in [false, true] {
        let (ctx, mut memory) = setup(themed, SS_BITMAP, (2, 1));
        let bitmap = section(&ctx, &mut memory, 32, 2, &[0x00FF_0000, 0x0000_00FF]);
        give(&ctx, &mut memory, bitmap);
        assert_eq!(painted(&ctx, &mut memory, (2, 1)), [0xFF_0000, 0x00_00FF]);
        // A static resized after it was given its bitmap.
        ctx.shared.borrow_mut().gui.window_mut(HWND).unwrap().width = 4;
        assert_eq!(painted(&ctx, &mut memory, (4, 1)), [0xFF_0000, 0xFF_0000, 0x00_00FF, 0x00_00FF]);
    }
}

#[test]
fn around_and_through_a_copy_shows_the_statics_brush() {
    let face = sys_color(15) & 0xFF_FFFF;
    let (ctx, mut memory) = setup(true, SS_BITMAP, (2, 1));
    let bitmap = section(&ctx, &mut memory, 32, 2, &[0x0000_0000, 0xFF12_3456]);
    give(&ctx, &mut memory, bitmap);
    assert_eq!(painted(&ctx, &mut memory, (2, 1)), [face, 0x12_3456]);

    // SS_CENTERIMAGE: version 6 shows the brush around the picture,
    // version 5 the colour of the picture's top-left pixel.
    for (themed, around) in [(true, face), (false, 0xAB_CDEF)] {
        let (ctx, mut memory) = setup(themed, SS_BITMAP | 0x200, (3, 1));
        let bitmap = section(&ctx, &mut memory, 24, 1, &[0x00AB_CDEF]);
        give(&ctx, &mut memory, bitmap);
        assert_eq!(painted(&ctx, &mut memory, (3, 1)), [around, 0xAB_CDEF, around]);
    }
}
