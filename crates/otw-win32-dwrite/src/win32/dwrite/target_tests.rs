//! Bitmap render targets (#1980), against what Windows' DirectWrite
//! answered `bmp1980.cpp` (Server 2025, run 51633784626; Server 2022 the
//! same but for IDWriteBitmapRenderTarget2, which it does not answer;
//! `testdata/bmp1980-windows.txt`): the vtable slots and IIDs, a new
//! target's DC, DIB and defaults, the setters' errors, Resize, and
//! DrawGlyphRun's black boxes and what it does to the pixels, from
//! 32-bit, x64 and ARM64 code. The glyphs are Liberation Sans' (Arial's
//! metrics), so a black box may be a pixel off Windows' Arial.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::{self, Sparse};

const WINDOWS: &str = include_str!("testdata/bmp1980-windows.txt");

/// The value of `key=` in Windows' line starting `line`.
fn windows(line: &str, key: &str) -> String {
    let text = WINDOWS.lines().find(|l| l.starts_with(line)).unwrap_or_else(|| panic!("no line {line:?}"));
    let at = text.find(&format!(" {key}=")).or_else(|| text.find(&format!(":{key}="))).unwrap_or_else(|| panic!("no {key} in {text:?}"));
    text[at + key.len() + 2..].split(' ').next().unwrap().to_string()
}

fn windows_box(line: &str) -> [i32; 4] {
    let v: Vec<i32> = windows(line, "box").split(',').map(|n| n.parse().unwrap()).collect();
    [v[0], v[1], v[2], v[3]]
}

fn windows_hr(line: &str) -> u64 {
    u64::from_str_radix(&windows(line, "hr"), 16).unwrap()
}

/// A 32-bit process's memory, registers for x64 and ARM64 code's floats.
struct Regs {
    m: Sparse,
    arm64: bool,
    xmm: [u64; 4],
    xmm0: u64,
}

impl GuestMemory for Regs {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn is_arm64(&self) -> bool {
        self.arm64
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.xmm0 = bits;
    }
}

const OUT: u64 = 0x100;
const RECT: u64 = 0x140;
const RUN: u64 = 0x200;
const GLYPHS: u64 = 0x280;

fn f(v: f32) -> u64 {
    u64::from(v.to_bits())
}

fn dw(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let outcome = super::super::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn gdi(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, m, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// The process's objects: the interop, a face of Liberation Sans, and
/// rendering parameters of the default mode and of the aliased one.
struct World {
    interop: u64,
    face: u64,
    data: std::sync::Arc<fonts::FaceData>,
    params: u64,
    aliased: u64,
}

fn world(ctx: &ApiContext, m: &mut dyn GuestMemory) -> World {
    assert_eq!(dw(ctx, m, "DWriteCreateFactory", &[0, 0, OUT]), S_OK);
    let factory = read_ptr(m, OUT);
    assert_eq!(dw(ctx, m, "DW_Factory_GetGdiInterop", &[factory, OUT]), S_OK);
    let interop = read_ptr(m, OUT);
    let db = fonts::db();
    let family = db.family_index("Liberation Sans").or_else(|| db.family_index("Arial")).expect("Liberation Sans");
    let face = db.best_match(family, 400, 5, 0).expect("its regular face");
    let data = face_data(ctx, db, face);
    let face = u64::from(face_object(ctx, m, SYSTEM, face, 0));
    let params = u64::from(new_object(ctx, m, SYSTEM, Object::Params { gamma: 1.8, contrast: 0.5, cleartype: 1.0, geometry: 1, mode: 0 }));
    let aliased = u64::from(new_object(ctx, m, SYSTEM, Object::Params { gamma: 1.0, contrast: 0.0, cleartype: 0.0, geometry: 0, mode: 1 }));
    World { interop, face, data, params, aliased }
}

fn x86() -> (ApiContext, Regs) {
    let (ctx, m) = testing::x86();
    (ctx, Regs { m, arm64: false, xmm: [0; 4], xmm0: 0 })
}

fn create(ctx: &ApiContext, m: &mut dyn GuestMemory, w: &World, width: u64, height: u64) -> (u64, u64) {
    let hr = dw(ctx, m, "DW_Interop_CreateBitmapRenderTarget", &[w.interop, 0, width, height, OUT]);
    (hr, read_ptr(m, OUT))
}

/// A run of `text`'s glyphs (one per character) at `em`, written at RUN.
fn run(m: &mut dyn GuestMemory, w: &World, text: &str, em: f32) {
    let glyphs: Vec<u8> = text.chars().flat_map(|c| w.data.glyph_index(c as u32).to_le_bytes()).collect();
    let _ = m.write_bytes(GLYPHS as u32, &glyphs);
    let p = m.ptr_size();
    let _ = m.write_bytes(RUN as u32, &[0; 48]);
    crate::win32::nt6::typeinfo::write_ptr(m, RUN, w.face);
    let _ = m.write_u32(RUN as u32 + p, em.to_bits());
    let _ = m.write_u32(RUN as u32 + p + 4, text.chars().count() as u32);
    crate::win32::nt6::typeinfo::write_ptr(m, RUN + u64::from(p) + 8, GLYPHS);
}

fn rect(m: &mut dyn GuestMemory) -> [i32; 4] {
    let b = m.read_bytes(RECT as u32, 16).unwrap();
    std::array::from_fn(|i| i32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()))
}

/// DrawGlyphRun from 32-bit code: its HRESULT and black box.
fn draw(ctx: &ApiContext, m: &mut dyn GuestMemory, target: u64, (x, y): (f32, f32), params: u64, colour: u32) -> (u64, [i32; 4]) {
    let _ = m.write_bytes(RECT as u32, &(-7i32).to_le_bytes().repeat(4));
    let hr = dw(ctx, m, "DW_BitmapTarget_DrawGlyphRun", &[target, f(x), f(y), 0, RUN, params, u64::from(colour), RECT]);
    (hr, rect(m))
}

/// The target's DIB: its bits' address and its pixels.
fn pixels(ctx: &ApiContext, m: &mut dyn GuestMemory, target: u64) -> (u32, Vec<u32>) {
    let t = ctx.shared.borrow().ext.get::<State>().targets.get(&(target as u32)).cloned().unwrap();
    let (_, bits) = t.dib.expect("a DIB");
    let bytes = m.read_bytes(bits, (t.width * t.height * 4) as usize).unwrap();
    (bits, bytes.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
}

fn fill(ctx: &ApiContext, m: &mut dyn GuestMemory, target: u64, value: u32) {
    let (bits, px) = pixels(ctx, m, target);
    let _ = m.write_bytes(bits, &value.to_le_bytes().repeat(px.len()));
}

fn near(got: [i32; 4], want: [i32; 4], by: i32) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= by)
}

#[test]
fn the_targets_and_the_interops_methods_are_in_windows_slots() {
    for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("slot ")) {
        let (name, slot) = line.split_once('=').unwrap();
        let (who, method) = name.split_once(' ').unwrap();
        let slot: usize = slot.parse().unwrap();
        let (kind, ours) = match (who, method) {
            ("interop", m) => (Kind::Interop, m.to_string()),
            ("target" | "target1" | "target2", m) => (Kind::BitmapTarget, m.to_string()),
            // IDWriteGdiInterop1 and IDWriteBitmapRenderTarget3 are not served.
            _ => continue,
        };
        assert_eq!(methods(kind).iter().position(|m| *m == ours).map(|i| i + 3), Some(slot), "{name}");
    }
    for (name, kind) in [("IDWriteGdiInterop", Kind::Interop), ("IDWriteBitmapRenderTarget", Kind::BitmapTarget), ("IDWriteBitmapRenderTarget1", Kind::BitmapTarget), ("IDWriteBitmapRenderTarget2", Kind::BitmapTarget)] {
        let iid = windows(&format!("iid {name}"), name);
        assert!(interfaces(kind).contains(&iid.as_str()), "{name} {iid}");
    }
    // A 32-bit caller's stack slots (`this` too) and its FLOAT getter.
    for (name, slots) in [("DrawGlyphRun", 8), ("GetMemoryDC", 1), ("SetPixelsPerDip", 2), ("Resize", 3), ("GetBitmapData", 2)] {
        assert_eq!(arg_count32(&format!("DW_BitmapTarget_{name}")), Some(slots), "{name}");
    }
    assert_eq!(arg_count32("DW_Interop_CreateBitmapRenderTarget"), Some(5));
    assert!(native32("DW_BitmapTarget_GetPixelsPerDip").is_some());
    assert!(native32("DW_BitmapTarget_GetMemoryDC").is_none());
}

#[test]
fn a_new_target_is_a_memory_dc_with_a_zeroed_top_down_32_bit_dib() {
    let (ctx, mut m) = x86();
    let w = world(&ctx, &mut m);
    let (hr, target) = create(&ctx, &mut m, &w, 2, 2);
    assert_eq!(hr, windows_hr("create 2x2"));
    let dc = dw(&ctx, &mut m, "DW_BitmapTarget_GetMemoryDC", &[target]) as u32;
    assert_ne!(dc, 0);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetMemoryDC", &[target]) as u32, dc, "the same DC each time");
    // A memory DC (OBJ_MEMDC) in GM_ADVANCED, otherwise as a new one is.
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[dc]).to_string(), windows("2x2: dc type", "type"));
    assert_eq!(gdi(&ctx, &mut m, "GetGraphicsMode", &[dc]).to_string(), windows("2x2: dc type", "graphicsmode"));
    assert_eq!(gdi(&ctx, &mut m, "GetMapMode", &[dc]).to_string(), windows("2x2: dc type", "mapmode"));
    assert_eq!(gdi(&ctx, &mut m, "GetBkMode", &[dc]).to_string(), windows("2x2: dc type", "bkmode"));
    // Its bitmap: a DIB section of 2x2, 32 bits, BI_RGB (DIBSECTION, 84
    // bytes in a 32-bit process).
    let bitmap = gdi(&ctx, &mut m, "GetCurrentObject", &[dc, 7]);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectW", &[bitmap, 84, 0x400]), 84);
    let ds = m.read_bytes(0x400, 84).unwrap();
    let at = |o: usize| i32::from_le_bytes(ds[o..o + 4].try_into().unwrap());
    assert_eq!((at(4), at(8).abs()), (2, 2));
    assert_eq!(u16::from_le_bytes([ds[18], ds[19]]).to_string(), windows("2x2: dc=1", "bpp"));
    assert_eq!(at(40), 0, "BI_RGB");
    let (bits, px) = pixels(&ctx, &mut m, target);
    assert_eq!(at(20) as u32, bits, "bmBits are the target's pixels");
    assert_eq!(px.iter().filter(|&&p| p != 0).count().to_string(), windows("2x2: pixels", "nonzero"));
    // Top-down: the first row in memory is the top one.
    let _ = m.write_u32(bits, 0x0012_3456);
    assert_eq!(gdi(&ctx, &mut m, "GetPixel", &[dc, 0, 0]), 0x0056_3412);
    // Its defaults: 1 pixel per DIP, no transform, its size, ClearType.
    assert_eq!(windows("2x2: ppd", "ppd"), "1");
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetPixelsPerDip", &[target]) as u32, 1.0f32.to_bits(), "in EAX for RESULT_FLOAT_THIS");
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetCurrentTransform", &[target, 0x300]), S_OK);
    let identity: Vec<u8> = IDENTITY.iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(m.read_bytes(0x300, 24).unwrap(), identity);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetSize", &[target, 0x320]), S_OK);
    assert_eq!((m.read_u32(0x320), m.read_u32(0x324)), (Some(2), Some(2)));
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetTextAntialiasMode", &[target]).to_string(), windows("antialias default", "default"));
    // IDWriteBitmapRenderTarget1 and 2 are the same object.
    for iid in interfaces(Kind::BitmapTarget) {
        let _ = m.write_bytes(0x340, &guid_bytes(iid));
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_QueryInterface", &[target, 0x340, OUT]), S_OK);
        assert_eq!(read_ptr(&mut m, OUT), target);
    }
    // GetBitmapData: the size and the DIB's own bits.
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetBitmapData", &[target, 0x360]), S_OK);
    assert_eq!((m.read_u32(0x360), m.read_u32(0x364), m.read_u32(0x368)), (Some(2), Some(2), Some(bits)));
    // The last Release takes the DC and the DIB with it.
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_Release", &[target]), 0);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[dc]), 0);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[bitmap]), 0);
    assert!(ctx.shared.borrow().ext.get::<State>().targets.is_empty());
}

#[test]
fn a_target_of_no_pixels_has_no_dib_and_one_too_large_is_not_made() {
    let (ctx, mut m) = x86();
    let w = world(&ctx, &mut m);
    for (width, height, line) in [(0, 0, "create 0x0"), (0, 5, "create 0x5")] {
        let (hr, target) = create(&ctx, &mut m, &w, width, height);
        assert_eq!(hr, windows_hr(line));
        assert_ne!(target, 0);
        let dc = dw(&ctx, &mut m, "DW_BitmapTarget_GetMemoryDC", &[target]) as u32;
        // The DC's own 1x1 bitmap, not a DIB section.
        let bitmap = gdi(&ctx, &mut m, "GetCurrentObject", &[dc, 7]);
        assert_ne!(gdi(&ctx, &mut m, "GetObjectW", &[bitmap, 84, 0x400]), 84, "{line}");
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetSize", &[target, 0x320]), S_OK);
        assert_eq!((m.read_u32(0x320), m.read_u32(0x324)), (Some(width as u32), Some(height as u32)));
    }
    let _ = m.write_u32(OUT as u32, 0x1234);
    let (hr, target) = create(&ctx, &mut m, &w, 0x7FFF_FFFF, 0x7FFF_FFFF);
    assert_eq!((hr, target), (windows_hr("create huge"), 0));
}

#[test]
fn the_setters_keep_what_windows_keeps() {
    let (ctx, mut m) = x86();
    let w = world(&ctx, &mut m);
    let (_, target) = create(&ctx, &mut m, &w, 2, 2);
    let ppd = |m: &mut Regs| f32::from_bits(dw(&ctx, m, "DW_BitmapTarget_GetPixelsPerDip", &[target]) as u32);
    // (The probe printed each getter before its setter ran.)
    for (value, line, kept) in [(2.0f32, "ppd set 2", 2.0f32), (0.0, "ppd set 0", 2.0), (-1.0, "ppd set -1", 2.0), (1.5, "ppd set 1.5", 1.5)] {
        let want = u64::from_str_radix(&windows(line, &line[8..]), 16).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetPixelsPerDip", &[target, f(value)]), want, "{line}");
        assert_eq!(ppd(&mut m), kept);
    }
    // Any matrix is kept, a singular one too; none is the identity.
    let put = |m: &mut Regs, v: [f32; 6]| {
        let _ = m.write_bytes(0x300, &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>());
    };
    let get = |m: &mut Regs| {
        assert_eq!(dw(&ctx, m, "DW_BitmapTarget_GetCurrentTransform", &[target, 0x330]), S_OK);
        let b = m.read_bytes(0x330, 24).unwrap();
        std::array::from_fn::<f32, 6, _>(|i| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()))
    };
    for v in [[2.0, 0.5, 0.0, 3.0, 10.0, 20.0], [0.0, 0.0, 0.0, 0.0, 1.0, 1.0]] {
        put(&mut m, v);
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetCurrentTransform", &[target, 0x300]), S_OK);
        assert_eq!(get(&mut m), v);
    }
    assert_eq!(windows("after singular", "transform"), "00000000");
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetCurrentTransform", &[target, 0]), S_OK);
    assert_eq!(get(&mut m), IDENTITY);
    // Antialiasing: ClearType (0) or grayscale (1), nothing else.
    for (mode, line, kept) in [(1u64, "antialias set 1", 1u64), (2, "antialias set 2", 1), (0, "antialias set 0", 0)] {
        let want = u64::from_str_radix(&windows(line, &line[14..]), 16).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetTextAntialiasMode", &[target, mode]), want, "{line}");
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetTextAntialiasMode", &[target]), kept);
    }
}

#[test]
fn resize_keeps_the_dc_and_the_pixels_at_the_top_left() {
    let (ctx, mut m) = x86();
    let w = world(&ctx, &mut m);
    let (_, target) = create(&ctx, &mut m, &w, 2, 2);
    let dc = dw(&ctx, &mut m, "DW_BitmapTarget_GetMemoryDC", &[target]) as u32;
    let first = gdi(&ctx, &mut m, "GetCurrentObject", &[dc, 7]);
    fill(&ctx, &mut m, target, 0x1122_3344);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_Resize", &[target, 5, 3]), windows_hr("resize 5x3"));
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetMemoryDC", &[target]) as u32, dc, "same DC");
    let second = gdi(&ctx, &mut m, "GetCurrentObject", &[dc, 7]);
    assert_ne!(second, first, "a new bitmap");
    let (_, px) = pixels(&ctx, &mut m, target);
    assert_eq!(px.len(), 15);
    assert_eq!(px.iter().filter(|&&p| p != 0).count().to_string(), windows("5x3: pixels", "nonzero"));
    assert_eq!(format!("{:08x}", px[0]), windows("5x3: pixels", "first"));
    assert_eq!((px[1], px[5], px[6], px[2], px[10]), (0x1122_3344, 0x1122_3344, 0x1122_3344, 0, 0), "rows 0 and 1, columns 0 and 1");
    // The same size again: nothing.
    fill(&ctx, &mut m, target, 0x5566_7788);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_Resize", &[target, 5, 3]), windows_hr("resize same"));
    assert_eq!(gdi(&ctx, &mut m, "GetCurrentObject", &[dc, 7]), second);
    assert!(pixels(&ctx, &mut m, target).1.iter().all(|&p| p == 0x5566_7788));
    // No pixels: no DIB, the DC's own bitmap again; then a width alone.
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_Resize", &[target, 0, 0]), windows_hr("resize 0x0"));
    let none = gdi(&ctx, &mut m, "GetCurrentObject", &[dc, 7]);
    assert_ne!(gdi(&ctx, &mut m, "GetObjectW", &[none, 84, 0x400]), 84);
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[second]), 0, "the old DIB deleted");
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_Resize", &[target, 4, 0]), windows_hr("resize 4x0"));
    // Too large: E_FAIL, and the size as it was.
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_Resize", &[target, 0x7FFF_FFFF, 0x7FFF_FFFF]), windows_hr("resize huge"));
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetSize", &[target, 0x320]), S_OK);
    assert!(WINDOWS.contains("after huge: ppd=1 transform=00000000 1 0 0 1 0 0 size=00000000 4x0"));
    assert_eq!((m.read_u32(0x320), m.read_u32(0x324)), (Some(4), Some(0)));
    // Back to pixels: a DIB again, zeroed.
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_Resize", &[target, 3, 2]), S_OK);
    assert!(pixels(&ctx, &mut m, target).1.iter().all(|&p| p == 0));
}

/// What a draw did to pixels filled with `fill`: (changed, changed
/// outside the box, equal to the colour as BGR, alpha bytes kept, opaque).
fn changes(px: &[u32], width: i32, fill: u32, colour: u32, b: [i32; 4]) -> (usize, usize, usize, usize, usize) {
    let bgr = ((colour & 0xFF) << 16) | (colour & 0xFF00) | ((colour >> 16) & 0xFF);
    let mut out = (0, 0, 0, 0, 0);
    for (i, &p) in px.iter().enumerate().filter(|(_, &p)| p != fill) {
        let (x, y) = (i as i32 % width, i as i32 / width);
        out.0 += 1;
        out.1 += usize::from(x < b[0] || x >= b[2] || y < b[1] || y >= b[3]);
        out.2 += usize::from(p & 0xFF_FFFF == bgr);
        out.3 += usize::from(p >> 24 == fill >> 24);
        out.4 += usize::from(p >> 24 == 0xFF);
    }
    out
}

#[test]
fn draw_glyph_run_blends_the_colour_into_the_pixels_and_gives_the_ink_box() {
    let (ctx, mut m) = x86();
    let w = world(&ctx, &mut m);
    let (_, target) = create(&ctx, &mut m, &w, 64, 48);
    let colour = 0x00F0_8010; // RGB(0x10, 0x80, 0xF0)
    run(&mut m, &w, "H", 20.0);

    // ClearType (the target's default): the colour channels only.
    fill(&ctx, &mut m, target, 0x8080_8080);
    let (hr, b) = draw(&ctx, &mut m, target, (4.0, 30.0), w.params, colour);
    assert_eq!(hr, windows_hr("H 20 at 4,30 default over grey"));
    assert!(near(b, windows_box("H 20 target grayscale"), 1), "{b:?}");
    let (changed, outside, _, kept, _) = changes(&pixels(&ctx, &mut m, target).1, 64, 0x8080_8080, colour, b);
    assert!(changed > 60, "{changed}");
    assert_eq!((outside, kept), (0, changed), "inside the box, alpha as it was");

    // Grayscale: the alpha too; full coverage is the colour, opaque.
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetTextAntialiasMode", &[target, 1]), S_OK);
    fill(&ctx, &mut m, target, 0x8080_8080);
    let (_, b) = draw(&ctx, &mut m, target, (4.0, 30.0), w.params, colour);
    assert!(near(b, windows_box("H 20 target grayscale over grey"), 1), "{b:?}");
    let (changed, outside, exact, kept, opaque) = changes(&pixels(&ctx, &mut m, target).1, 64, 0x8080_8080, colour, b);
    assert_eq!(windows("H 20 target grayscale over grey: changed", "alpha_kept"), "0");
    assert_eq!((outside, kept), (0, 0));
    assert!(exact > 20 && exact == opaque && exact < changed, "{exact} {opaque} {changed}");
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetTextAntialiasMode", &[target, 0]), S_OK);

    // Aliased rendering parameters: every pixel inked is the colour.
    fill(&ctx, &mut m, target, 0);
    let (_, b) = draw(&ctx, &mut m, target, (4.0, 30.0), w.aliased, colour);
    assert!(near(b, windows_box("H 20 at 4,30 aliased"), 1), "{b:?}");
    let (changed, outside, exact, kept, _) = changes(&pixels(&ctx, &mut m, target).1, 64, 0, colour, b);
    assert_eq!(windows("H 20 at 4,30 aliased: changed", "exact"), windows("H 20 at 4,30 aliased: changed", "changed"));
    assert_eq!((outside, exact, kept), (0, changed, changed));

    // A black box past the bitmap's edge is not clipped; one wholly
    // outside draws nothing.
    fill(&ctx, &mut m, target, 0);
    let (_, b) = draw(&ctx, &mut m, target, (-30.0, 30.0), w.params, colour);
    assert!(near(b, windows_box("H at -30,30 (outside)"), 1), "{b:?}");
    assert!(pixels(&ctx, &mut m, target).1.iter().all(|&p| p == 0));
    let (_, b) = draw(&ctx, &mut m, target, (55.0, 30.0), w.params, colour);
    assert!(near(b, windows_box("H at 55,30 (clipped)"), 1), "{b:?}");
    assert!(b[2] > 64);
    assert!(pixels(&ctx, &mut m, target).1.iter().any(|&p| p != 0));
}

#[test]
fn the_pixels_per_dip_and_the_transform_move_the_run() {
    let (ctx, mut m) = x86();
    let w = world(&ctx, &mut m);
    let (_, target) = create(&ctx, &mut m, &w, 64, 48);
    run(&mut m, &w, "H", 20.0);
    let (_, plain) = draw(&ctx, &mut m, target, (4.0, 30.0), w.params, 0);
    // 10 DIPs at 2 pixels a DIP, at (2, 15) DIPs: the same pixels.
    assert_eq!(windows_box("H 10 ppd 2"), windows_box("H 20 at 4,30 default"));
    run(&mut m, &w, "H", 10.0);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetPixelsPerDip", &[target, f(2.0)]), S_OK);
    assert_eq!(draw(&ctx, &mut m, target, (2.0, 15.0), w.params, 0).1, plain);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetPixelsPerDip", &[target, f(1.0)]), S_OK);
    // A matrix doubling, then one moving by (10, 5) pixels.
    let put = |m: &mut Regs, v: [f32; 6]| {
        let _ = m.write_bytes(0x300, &v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>());
    };
    put(&mut m, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetCurrentTransform", &[target, 0x300]), S_OK);
    assert_eq!(draw(&ctx, &mut m, target, (2.0, 15.0), w.params, 0).1, plain);
    run(&mut m, &w, "H", 20.0);
    put(&mut m, [1.0, 0.0, 0.0, 1.0, 10.0, 5.0]);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetCurrentTransform", &[target, 0x300]), S_OK);
    let moved = draw(&ctx, &mut m, target, (4.0, 30.0), w.params, 0).1;
    let (a, b) = (windows_box("H 20 transform +10,+5"), windows_box("H 20 at 4,30 default"));
    assert_eq!([a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]], [10, 5, 10, 5]);
    assert_eq!(moved, [plain[0] + 10, plain[1] + 5, plain[2] + 10, plain[3] + 5]);
}

#[test]
fn draw_glyph_run_answers_empty_and_bad_runs_as_windows_does() {
    let (ctx, mut m) = x86();
    let w = world(&ctx, &mut m);
    let (_, target) = create(&ctx, &mut m, &w, 64, 48);
    // No ink: the origin's pixel, as an empty box, and nothing drawn.
    for (text, em, line) in [(" ", 20.0, "space 20"), ("", 20.0, "draw 0 glyphs"), ("H", 0.0, "draw em 0")] {
        run(&mut m, &w, text, em);
        let (hr, b) = draw(&ctx, &mut m, target, (4.0, 30.0), w.params, 0x00FF_FFFF);
        assert_eq!((hr, b), (windows_hr(line), windows_box(line)), "{line}");
        assert!(pixels(&ctx, &mut m, target).1.iter().all(|&p| p == 0), "{line}");
    }
    // No rendering parameters, no face: E_INVALIDARG, the box emptied.
    run(&mut m, &w, "H", 20.0);
    assert_eq!(draw(&ctx, &mut m, target, (4.0, 30.0), 0, 0), (windows_hr("H null params"), windows_box("H null params")));
    crate::win32::nt6::typeinfo::write_ptr(&mut m, RUN, 0);
    assert_eq!(draw(&ctx, &mut m, target, (4.0, 30.0), w.params, 0), (windows_hr("draw null face"), windows_box("draw null face")));
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_DrawGlyphRun", &[target, f(0.0), f(0.0), 0, 0, w.params, 0, RECT]), windows_hr("draw null run"));
    // No box asked for: drawn all the same.
    run(&mut m, &w, "H", 20.0);
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_DrawGlyphRun", &[target, f(4.0), f(30.0), 0, RUN, w.params, 0xFF, 0]), u64::from_str_radix(&windows("draw null box", "hr"), 16).unwrap());
    assert!(pixels(&ctx, &mut m, target).1.iter().any(|&p| p != 0));
    // A target of no pixels: S_OK, and the box left as it was.
    assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_Resize", &[target, 0, 0]), S_OK);
    assert_eq!(draw(&ctx, &mut m, target, (4.0, 30.0), w.params, 0), (windows_hr("H into 0x0"), windows_box("H into 0x0")));
}

#[test]
fn x64_and_arm64_code_pass_the_origin_in_float_registers() {
    for arm64 in [false, true] {
        let (ctx, m) = testing::x64();
        let mut m = Regs { m, arm64, xmm: [0; 4], xmm0: 0 };
        let w = world(&ctx, &mut m);
        let (hr, target) = create(&ctx, &mut m, &w, 64, 48);
        assert_eq!(hr, S_OK);
        run(&mut m, &w, "H", 20.0);
        // x64: XMM1 and XMM2, the rest where they are; ARM64: S0 and S1,
        // the integers in X1 to X5.
        m.xmm = if arm64 { [f(4.0), f(30.0), 0, 0] } else { [0, f(4.0), f(30.0), 0] };
        let args = if arm64 { vec![target, 0, RUN, w.params, 0xFF, RECT] } else { vec![target, 0, 0, 0, RUN, w.params, 0xFF, RECT] };
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_DrawGlyphRun", &args), S_OK);
        assert!(near(rect(&mut m), windows_box("H 20 target grayscale"), 1), "{:?}", rect(&mut m));
        // SetPixelsPerDip's FLOAT: XMM1 or S0; GetPixelsPerDip's in XMM0.
        m.xmm = if arm64 { [f(1.5), 0, 0, 0] } else { [0, f(1.5), 0, 0] };
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_SetPixelsPerDip", &[target, 0]), S_OK);
        dw(&ctx, &mut m, "DW_BitmapTarget_GetPixelsPerDip", &[target]);
        assert_eq!(m.xmm0, f(1.5));
        // GetBitmapData's pointer is 8 bytes wide.
        assert_eq!(dw(&ctx, &mut m, "DW_BitmapTarget_GetBitmapData", &[target, 0x360]), S_OK);
        assert_eq!(m.read_u64(0x368), Some(u64::from(pixels(&ctx, &mut m, target).0)));
    }
}

#[test]
fn ink_box_and_blend_work_on_rows_of_coverage() {
    // Coverage 3 wide, 2 high at (1, 1): ink in its middle column only.
    let coverage = [0, 255, 0, 0, 128, 0];
    assert_eq!(ink_box(&coverage, 3, 1, 1), Some([2, 1, 3, 3]));
    assert_eq!(ink_box(&[0; 6], 3, 1, 1), None);
    // Blended into a 4x3 DIB: full coverage is the colour (BGR bytes),
    // half is halfway; alpha kept, or blended toward opaque.
    let mut m = Regs { m: Sparse::new(4), arm64: false, xmm: [0; 4], xmm0: 0 };
    let bits = 0x1000u32;
    let _ = m.write_bytes(bits, &0x4000_0000u32.to_le_bytes().repeat(12));
    blend(&mut m, bits, (4, 3), &coverage, 3, (1, 1), 0x0000_00FF, false);
    let px = |m: &mut Regs, i: u32| m.read_u32(bits + i * 4).unwrap();
    assert_eq!(px(&mut m, 4 + 2), 0x40FF_0000, "red, alpha kept");
    assert_eq!(px(&mut m, 8 + 2), 0x4080_0000);
    assert_eq!(px(&mut m, 4 + 1), 0x4000_0000);
    blend(&mut m, bits, (4, 3), &coverage, 3, (1, 1), 0x0000_FF00, true);
    assert_eq!(px(&mut m, 4 + 2), 0xFF00_FF00, "green, opaque");
    assert_eq!(px(&mut m, 8 + 2), 0xA040_8000);
    // Across the DIB's edges: only what is inside written.
    blend(&mut m, bits, (4, 3), &coverage, 3, (-1, 2), 0x00FF_FFFF, false);
    blend(&mut m, bits, (4, 3), &coverage, 3, (3, -5), 0x00FF_FFFF, false);
    assert_eq!(px(&mut m, 8), 0x40FF_FFFF);
    assert_eq!(px(&mut m, 9), 0x4000_0000);
    assert_eq!(m.read_u32(bits + 48), Some(0), "nothing past the last row");
}
