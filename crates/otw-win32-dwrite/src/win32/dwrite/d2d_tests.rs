//! Direct2D's factory, WIC bitmap render targets and brushes (#2003),
//! against what Windows answered `d2d2003.cpp` (`testdata/d2d2003-windows.txt`,
//! Server 2025 and 2022 alike): the slots MSVC calls and the IIDs,
//! D2D1CreateFactory, which bitmap and pixel formats a target takes,
//! a target's defaults, BeginDraw and EndDraw out of turn, and what one
//! glyph drawn as cairo draws it leaves in the bitmap. The bitmap is the
//! program's, reached through its vtable as Windows reaches it. The
//! glyph is Liberation Sans' "H" (Arial's metrics), so its box may be a
//! pixel off Windows' Arial.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::{self, Sparse};

const WINDOWS: &str = include_str!("testdata/d2d2003-windows.txt");

/// The rest of Windows' line starting `start`.
fn windows(start: &str) -> &'static str {
    WINDOWS.lines().find_map(|l| l.strip_prefix(start)).unwrap_or_else(|| panic!("no line {start:?}"))
}

/// The value of `key=` in Windows' line starting `start`.
fn value(start: &str, key: &str) -> String {
    let line = windows(start);
    let at = line.find(&format!("{key}=")).unwrap_or_else(|| panic!("no {key} in {line:?}"));
    line[at + key.len() + 1..].split(' ').next().unwrap().to_string()
}

fn hr(start: &str, key: &str) -> u64 {
    u64::from_str_radix(&value(start, key), 16).unwrap()
}

// ── A 64-bit program with its own IWICBitmap ──

const OUT: u64 = 0x100;
const IID: u64 = 0x200;
const PROPS: u64 = 0x300;
const COLOR: u64 = 0x380;
const MATRIX: u64 = 0x3C0;
const RUN: u64 = 0x400;
const GLYPHS: u64 = 0x480;
const OFFSETS: u64 = 0x4C0;
const ADVANCES: u64 = 0x500;
/// The program's bitmap and its lock: each its vtable's address.
const BITMAP: u64 = 0x1000;
const LOCK: u64 = 0x1100;
const BITMAP_VTABLE: u64 = 0x2000;
const LOCK_VTABLE: u64 = 0x2100;
const BITMAP_METHODS: u64 = 0x7000_0000;
const LOCK_METHODS: u64 = 0x7100_0000;
/// Its pixels.
const PIXELS: u64 = 0x10_0000;

struct Program {
    m: Sparse,
    width: u32,
    height: u32,
    format: [u8; 16],
    stride: u32,
    refs: i32,
    locks: i32,
    xmm: [u64; 4],
    xmm0: u64,
}

impl GuestMemory for Program {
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
        8
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.xmm0 = bits;
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let arg = |i: usize| args.get(i).copied().unwrap_or(0);
        let put = |m: &mut Sparse, at: u64, v: u32| m.write_u32(at as u32, v);
        match func {
            f if f == BITMAP_METHODS + 1 => self.refs += 1,
            f if f == BITMAP_METHODS + 2 => self.refs -= 1,
            f if f == BITMAP_METHODS + 3 => {
                put(&mut self.m, arg(1), self.width)?;
                put(&mut self.m, arg(2), self.height)?;
            }
            f if f == BITMAP_METHODS + 4 => self.m.write_bytes(arg(1) as u32, &self.format)?,
            f if f == BITMAP_METHODS + 8 => {
                assert_eq!((arg(1), arg(2) & 2), (0, 2), "the whole bitmap, for writing");
                self.locks += 1;
                crate::win32::nt6::typeinfo::write_ptr(&mut self.m, arg(3), LOCK);
            }
            f if f == LOCK_METHODS + 2 => self.locks -= 1,
            f if f == LOCK_METHODS + 4 => put(&mut self.m, arg(1), self.stride)?,
            f if f == LOCK_METHODS + 5 => {
                put(&mut self.m, arg(1), self.stride * self.height)?;
                crate::win32::nt6::typeinfo::write_ptr(&mut self.m, arg(2), PIXELS);
            }
            _ => panic!("the program has no method at {func:#x}"),
        }
        Some(0)
    }
}

fn program(format: &str, width: u32, height: u32) -> (ApiContext, Program) {
    let (ctx, m) = testing::x64();
    let format = guid(format);
    let bpp = if format == guid(WIC_8BPP_ALPHA) { 1 } else { 4 };
    let mut p = Program { m, width, height, format, stride: width * bpp, refs: 1, locks: 0, xmm: [0; 4], xmm0: 0 };
    let ptr = |p: &mut Program, at: u64, v: u64| crate::win32::nt6::typeinfo::write_ptr(p, at, v);
    ptr(&mut p, BITMAP, BITMAP_VTABLE);
    ptr(&mut p, LOCK, LOCK_VTABLE);
    for slot in 0..12 {
        ptr(&mut p, BITMAP_VTABLE + slot * 8, BITMAP_METHODS + slot);
        ptr(&mut p, LOCK_VTABLE + slot * 8, LOCK_METHODS + slot);
    }
    (ctx, p)
}

fn d2d(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn out(m: &mut dyn GuestMemory) -> u64 {
    read_ptr(m, OUT)
}

fn factory(ctx: &ApiContext, m: &mut dyn GuestMemory) -> u64 {
    let _ = m.write_bytes_at(IID, &guid(IID_FACTORY));
    assert_eq!(d2d(ctx, m, "D2D1CreateFactory", &[0, IID, 0, OUT]), S_OK);
    out(m)
}

fn props(m: &mut dyn GuestMemory, format: u32, alpha: u32) {
    let words = [0, format, alpha, 0, 0, 0, 0];
    let bytes: Vec<u8> = words.iter().flat_map(|w: &u32| w.to_le_bytes()).collect();
    let _ = m.write_bytes_at(PROPS, &bytes);
}

/// A target on the program's bitmap: its HRESULT and the target.
fn target(ctx: &ApiContext, m: &mut dyn GuestMemory, factory: u64, format: u32, alpha: u32) -> (u64, u64) {
    props(m, format, alpha);
    crate::win32::nt6::typeinfo::write_ptr(m, OUT, 7);
    let hr = d2d(ctx, m, "D2D_Factory_CreateWicBitmapRenderTarget", &[factory, BITMAP, PROPS, OUT]);
    (hr, out(m))
}

fn colour(m: &mut dyn GuestMemory, c: [f32; 4]) {
    let bytes: Vec<u8> = c.iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = m.write_bytes_at(COLOR, &bytes);
}

fn pixels(p: &mut Program) -> Vec<u8> {
    let size = (p.stride * p.height) as usize;
    p.m.read_bytes(PIXELS as u32, size).unwrap()
}

#[test]
fn the_methods_are_in_windows_slots_and_answer_windows_iids() {
    for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("slot ")) {
        let (name, slot) = line.split_once('=').unwrap();
        let (who, method) = name.split_once(' ').unwrap();
        let kind = match who {
            "factory" => Kind::Factory,
            "target" => Kind::Target,
            "brush" => Kind::Brush,
            _ => panic!("{who}"),
        };
        let slot: usize = slot.parse().unwrap();
        assert_eq!(methods(kind).iter().position(|m| *m == method).map(|i| i + 3), Some(slot), "{name}");
    }
    assert_eq!(value("iid ID2D1Factory", ""), IID_FACTORY);
    for (name, kind) in [("ID2D1Resource", Kind::Target), ("ID2D1RenderTarget", Kind::Target), ("ID2D1Brush", Kind::Brush), ("ID2D1SolidColorBrush", Kind::Brush)] {
        let iid = value(&format!("iid {name}"), "");
        assert!(interfaces(kind).contains(&iid.as_str()), "{name} {iid}");
    }
    assert!(entry_names().contains(&"D2D_Target_DrawGlyphRun".to_string()));
    assert_eq!(arg_count("D2D1CreateFactory"), Some(4));
    assert_eq!(arg_count("D2D_Target_DrawGlyphRun"), Some(10));
}

#[test]
fn d2d1_create_factory_answers_as_windows_does() {
    let (ctx, mut p) = program(WIC_32BPP_PBGRA, 1, 1);
    let create =|p: &mut Program, kind: u64, iid: &str, options: u64| {
        let _ = p.write_bytes_at(IID, &guid(iid));
        crate::win32::nt6::typeinfo::write_ptr(p, OUT, 1);
        let hr = d2d(&ctx, p, "D2D1CreateFactory", &[kind, IID, options, OUT]);
        (hr, out(p) != 0)
    };
    let check = |line: &str, (got, made): (u64, bool)| {
        assert_eq!(got, hr(line, "hr"), "{line}");
        assert_eq!(made, value(line, "out") == "1", "{line}");
    };
    check("create iunknown", create(&mut p, 0, "00000000-0000-0000-c000-000000000046", 0x600));
    // IDWriteFactory's IID: no such interface, and no object.
    check("create other", create(&mut p, 0, "b859ee5a-d838-4b5b-a2e8-1adc7d93db48", 0x600));
    check("create nooptions", create(&mut p, 0, IID_FACTORY, 0));
    check("create badtype", create(&mut p, 7, IID_FACTORY, 0));
    let f = factory(&ctx, &mut p);
    let _ = p.write_bytes_at(IID, &guid("2cd90691-12e2-11dc-9fed-001143a055f9"));
    assert_eq!(d2d(&ctx, &mut p, "D2D_Factory_QueryInterface", &[f, IID, OUT]), hr("factory qi resource", "hr"));
    assert_eq!(out(&mut p), 0);
}

/// Each bitmap format and asked-for pixel format Windows was given: what
/// it answered, and the format a target reports.
#[test]
fn a_target_takes_the_pixel_formats_windows_takes() {
    let wic = |name: &str| match name {
        "a8" => WIC_8BPP_ALPHA,
        "pbgra" => WIC_32BPP_PBGRA,
        "bgr" => WIC_32BPP_BGR,
        "bgra" => "6fddc324-4e03-4bfe-b185-3d77768dc90f",
        _ => panic!("{name}"),
    };
    let asked = |name: &str| match name {
        "a8-premul" => (A8, PREMULTIPLIED),
        "a8-straight" => (A8, STRAIGHT),
        "unknown" => (0, 0),
        "bgra-premul" => (BGRA, PREMULTIPLIED),
        "bgra-ignore" => (BGRA, IGNORE),
        _ => panic!("{name}"),
    };
    let mut seen = 0;
    for line in WINDOWS.lines().filter(|l| l.starts_with("target ")) {
        let pair = line.split(' ').nth(1).unwrap();
        let (bitmap, pixel) = pair.split_once('/').unwrap();
        let (ctx, mut p) = program(wic(bitmap), 8, 8);
        let f = factory(&ctx, &mut p);
        let (format, alpha) = asked(pixel);
        let start = format!("target {pair} ");
        let (got, t) = target(&ctx, &mut p, f, format, alpha);
        assert_eq!(got, hr(&start, "hr"), "{pair}");
        assert_eq!(t != 0, value(&start, "out") == "1", "{pair}");
        seen += 1;
        if got != S_OK {
            assert_eq!(p.refs, 1, "{pair}: no reference kept");
            continue;
        }
        // GetPixelFormat and GetPixelSize return structures (x64: where
        // they go after `this`).
        assert_eq!(d2d(&ctx, &mut p, "D2D_Target_GetPixelFormat", &[t, OUT]), OUT);
        let pf = p.read_bytes(OUT as u32, 8).unwrap();
        assert_eq!(u32::from_le_bytes(pf[0..4].try_into().unwrap()).to_string(), value(&start, "format"), "{pair}");
        assert_eq!(u32::from_le_bytes(pf[4..8].try_into().unwrap()).to_string(), value(&start, "alpha"), "{pair}");
        d2d(&ctx, &mut p, "D2D_Target_GetPixelSize", &[t, OUT]);
        assert_eq!((p.read_u32(OUT as u32).unwrap(), p.read_u32(OUT as u32 + 4).unwrap()), (8, 8));
        d2d(&ctx, &mut p, "D2D_Target_GetSize", &[t, OUT]);
        assert_eq!(f32::from_bits(p.read_u32(OUT as u32).unwrap()), 8.0);
        d2d(&ctx, &mut p, "D2D_Target_GetDpi", &[t, OUT, OUT + 4]);
        assert_eq!(format!("{},{}", f32::from_bits(p.read_u32(OUT as u32).unwrap()), f32::from_bits(p.read_u32(OUT as u32 + 4).unwrap())), value(&start, "dpi"));
        assert_eq!(d2d(&ctx, &mut p, "D2D_Target_GetAntialiasMode", &[t]).to_string(), value(&start, "aa"));
        assert_eq!(d2d(&ctx, &mut p, "D2D_Target_GetTextAntialiasMode", &[t]).to_string(), value(&start, "textaa"));
        // The target holds the bitmap until its last Release.
        assert_eq!(p.refs, 2, "{pair}");
        assert_eq!(d2d(&ctx, &mut p, "D2D_Target_Release", &[t]), 0);
        assert_eq!(p.refs, 1, "{pair}");
    }
    assert_eq!(seen, 10);
}

#[test]
fn drawing_outside_begin_draw_is_the_wrong_state() {
    let (ctx, mut p) = program(WIC_8BPP_ALPHA, 4, 4);
    let f = factory(&ctx, &mut p);
    let (_, t) = target(&ctx, &mut p, f, 0, 0);
    let begin = |p: &mut Program| d2d(&ctx, p, "D2D_Target_BeginDraw", &[t]);
    let end = |p: &mut Program| d2d(&ctx, p, "D2D_Target_EndDraw", &[t, 0, 0]);
    begin(&mut p);
    let first = end(&mut p);
    let second = end(&mut p);
    begin(&mut p);
    begin(&mut p);
    let nested = end(&mut p);
    let after = end(&mut p);
    let line = "enddraw";
    assert_eq!([first, second, nested, after], [hr(line, "first"), hr(line, "second"), hr(line, "nested"), hr(line, "after")]);
    // Clear before BeginDraw: nothing drawn, and EndDraw says so.
    colour(&mut p, [0.0, 0.0, 0.0, 1.0]);
    d2d(&ctx, &mut p, "D2D_Target_Clear", &[t, COLOR]);
    assert!(pixels(&mut p).iter().all(|&b| b == 0));
    assert_eq!(p.locks, 0);
    // A text antialias mode Direct2D lacks changes nothing.
    d2d(&ctx, &mut p, "D2D_Target_SetTextAntialiasMode", &[t, 9]);
    assert_eq!(d2d(&ctx, &mut p, "D2D_Target_GetTextAntialiasMode", &[t]).to_string(), value("textaa bad", ""));
}

/// The pixels' inked box, ink and fully inked counts, number of levels;
/// for BGRA (drawn black on white) 255 less green, the pixels whose
/// channels differ, and the alpha bytes' range.
struct Report {
    bbox: [usize; 4],
    ink: usize,
    full: usize,
    levels: usize,
    alpha: (u8, u8),
}

fn report(p: &mut Program) -> Report {
    let bpp = (p.stride / p.width) as usize;
    let bytes = pixels(p);
    let (mut bbox, mut ink, mut full, mut seen, mut alpha) = ([usize::MAX, usize::MAX, 0, 0], 0, 0, std::collections::BTreeSet::new(), (255u8, 0u8));
    for (i, px) in bytes.chunks(bpp).enumerate() {
        let (x, y) = (i % p.width as usize, i / p.width as usize);
        let v = if bpp == 1 { px[0] } else { 255 - px[1] };
        if bpp == 4 {
            alpha = (alpha.0.min(px[3]), alpha.1.max(px[3]));
        }
        if v != 0 {
            ink += 1;
            full += usize::from(v == 255);
            seen.insert(v);
            bbox = [bbox[0].min(x), bbox[1].min(y), bbox[2].max(x + 1), bbox[3].max(y + 1)];
        }
    }
    if ink == 0 {
        bbox = [0; 4];
    }
    Report { bbox, ink, full, levels: seen.len(), alpha }
}

fn windows_box(name: &str) -> [usize; 4] {
    let v: Vec<usize> = value(&format!("draw {name} "), "box").split(',').map(|n| n.parse().unwrap()).collect();
    [v[0], v[1], v[2], v[3]]
}

/// One "H" as cairo draws a glyph: em size 1 under a scale of 12, moved
/// by its offset to (2, 13), after a Clear; EndDraw's HRESULT.
fn draw(p: &mut Program, ctx: &ApiContext, format: &str, text_mode: u32, white: bool) -> u64 {
    let f = factory(ctx, p);
    let (dxgi, alpha) = if format == WIC_8BPP_ALPHA { (A8, PREMULTIPLIED) } else { (BGRA, PREMULTIPLIED) };
    let (made, t) = target(ctx, p, f, dxgi, alpha);
    assert_eq!(made, S_OK);
    colour(p, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(d2d(ctx, p, "D2D_Target_CreateSolidColorBrush", &[t, COLOR, 0, OUT]), S_OK);
    let brush = out(p);
    d2d(ctx, p, "D2D_Target_SetTextAntialiasMode", &[t, u64::from(text_mode)]);
    d2d(ctx, p, "D2D_Target_BeginDraw", &[t]);
    colour(p, if white { [1.0; 4] } else { [0.0; 4] });
    d2d(ctx, p, "D2D_Target_Clear", &[t, COLOR]);
    let matrix: Vec<u8> = [12.0f32, 0.0, 0.0, 12.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = p.write_bytes_at(MATRIX, &matrix);
    d2d(ctx, p, "D2D_Target_SetTransform", &[t, MATRIX]);
    // The run: Liberation Sans' "H", em size 1, no advance, its offset.
    let db = fonts::db();
    let family = db.family_index("Liberation Sans").or_else(|| db.family_index("Arial")).expect("Liberation Sans");
    let face = db.best_match(family, 400, 5, 0).expect("its regular face");
    let data = face_data(ctx, db, face);
    let face = u64::from(face_object(ctx, p, SYSTEM, face, 0));
    let _ = p.write_bytes_at(GLYPHS, &data.glyph_index('H' as u32).to_le_bytes());
    let offset: Vec<u8> = [2.0f32 / 12.0, -13.0 / 12.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = p.write_bytes_at(OFFSETS, &offset);
    let _ = p.write_bytes_at(ADVANCES, &0f32.to_le_bytes());
    let _ = p.write_bytes_at(RUN, &[0; 48]);
    crate::win32::nt6::typeinfo::write_ptr(p, RUN, face);
    let _ = p.write_bytes_at(RUN + 8, &1f32.to_le_bytes());
    let _ = p.write_bytes_at(RUN + 12, &1u32.to_le_bytes());
    for (at, value) in [(16, GLYPHS), (24, ADVANCES), (32, OFFSETS)] {
        crate::win32::nt6::typeinfo::write_ptr(p, RUN + at, value);
    }
    // x64: the origin (0, 0) in one register.
    d2d(ctx, p, "D2D_Target_DrawGlyphRun", &[t, 0, RUN, brush, 0]);
    let hr = d2d(ctx, p, "D2D_Target_EndDraw", &[t, OUT, OUT + 8]);
    assert_eq!(p.locks, 0, "each lock released");
    hr
}

fn near(got: [usize; 4], want: [usize; 4]) -> bool {
    got.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= 1)
}

#[test]
fn an_aliased_glyph_in_an_a8_target_is_all_or_nothing() {
    let (ctx, mut p) = program(WIC_8BPP_ALPHA, 16, 16);
    assert_eq!(draw(&mut p, &ctx, WIC_8BPP_ALPHA, TEXT_ALIASED, false), hr("draw a8-aliased ", "end"));
    let r = report(&mut p);
    assert!(near(r.bbox, windows_box("a8-aliased")), "{:?}", r.bbox);
    assert_eq!(value("draw a8-aliased ", "levels"), "1");
    assert_eq!((r.levels, r.full), (1, r.ink));
    assert!(r.ink.abs_diff(value("draw a8-aliased ", "ink").parse().unwrap()) <= 6, "{} inked", r.ink);
}

#[test]
fn grayscale_and_default_text_in_an_a8_target_is_coverage_and_cleartype_is_nothing() {
    for (name, mode) in [("a8-gray", 2), ("a8-default", 0)] {
        let (ctx, mut p) = program(WIC_8BPP_ALPHA, 16, 16);
        assert_eq!(draw(&mut p, &ctx, WIC_8BPP_ALPHA, mode, false), hr(&format!("draw {name} "), "end"));
        let r = report(&mut p);
        assert!(near(r.bbox, windows_box(name)), "{name}: {:?}", r.bbox);
        assert!(r.levels > 1 && r.full > 0 && r.full < r.ink, "{name}: {} levels, {} of {} full", r.levels, r.full, r.ink);
    }
    let (ctx, mut p) = program(WIC_8BPP_ALPHA, 16, 16);
    assert_eq!(draw(&mut p, &ctx, WIC_8BPP_ALPHA, TEXT_CLEARTYPE, false), hr("draw a8-cleartype ", "end"));
    assert_eq!(value("draw a8-cleartype ", "ink"), "0");
    assert_eq!(report(&mut p).ink, 0);
}

/// In a BGRA target: ClearType changes the colour channels only (its
/// alpha bytes stay as Clear left them, so black text on a transparent
/// target leaves nothing); grayscale text is source over.
#[test]
fn text_in_a_bgra_target_is_drawn_over_the_cleared_pixels() {
    for (name, mode) in [("pbgra-cleartype", TEXT_CLEARTYPE), ("pbgra-gray", 2)] {
        let (ctx, mut p) = program(WIC_32BPP_PBGRA, 16, 16);
        let start = format!("draw {name} ");
        assert_eq!(draw(&mut p, &ctx, WIC_32BPP_PBGRA, mode, true), hr(&start, "end"));
        let r = report(&mut p);
        assert!(near(r.bbox, windows_box(name)), "{name}: {:?}", r.bbox);
        assert_eq!(format!("{}-{}", r.alpha.0, r.alpha.1), value(&start, "alpha"), "{name}");
        assert_eq!(&pixels(&mut p)[..4], [0xFF; 4], "{name}: the corner stays white");
    }
    let (ctx, mut p) = program(WIC_32BPP_PBGRA, 16, 16);
    draw(&mut p, &ctx, WIC_32BPP_PBGRA, TEXT_CLEARTYPE, false);
    assert_eq!(value("draw pbgra-cleartype-clear ", "alpha"), "0-0");
    assert!(pixels(&mut p).iter().all(|&b| b == 0));
}

#[test]
fn a_solid_brush_keeps_its_colour_and_opacity() {
    let (ctx, mut p) = program(WIC_32BPP_PBGRA, 2, 2);
    let f = factory(&ctx, &mut p);
    let (_, t) = target(&ctx, &mut p, f, 0, 0);
    colour(&mut p, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(d2d(&ctx, &mut p, "D2D_Target_CreateSolidColorBrush", &[t, COLOR, 0, OUT]), S_OK);
    let brush = out(&mut p);
    assert_eq!(d2d(&ctx, &mut p, "D2D_Brush_GetColor", &[brush, OUT]), OUT);
    let got: Vec<f32> = (0..4).map(|i| f32::from_bits(p.read_u32(OUT as u32 + i * 4).unwrap())).collect();
    assert_eq!(format!("{},{},{},{}", got[0], got[1], got[2], got[3]), value("brush ", "color"));
    d2d(&ctx, &mut p, "D2D_Brush_GetOpacity", &[brush]);
    assert_eq!(f32::from_bits(p.xmm0 as u32).to_string(), value("brush ", "opacity"));
    // Its factory is the target's.
    d2d(&ctx, &mut p, "D2D_Brush_GetFactory", &[brush, OUT]);
    assert_eq!(out(&mut p), f);
}

/// Clear writes premultiplied BGRA (the alpha 255 when it is ignored),
/// or the alpha alone in an A8 target.
#[test]
fn clear_writes_the_colour_in_the_targets_format() {
    let t = |format: u32, alpha: u32| Target {
        factory: 0,
        backing: Backing::Wic(0),
        clips: Vec::new(),
        width: 1,
        height: 1,
        format,
        alpha,
        dpi: (96.0, 96.0),
        transform: IDENTITY,
        antialias: 0,
        text_antialias: 0,
        drawing: true,
        error: 0,
        tags: (0, 0),
    };
    let half_red = [1.0, 0.0, 0.0, 0.5];
    assert_eq!(clear_pixel(&t(BGRA, PREMULTIPLIED), half_red), [0, 0, 128, 128]);
    assert_eq!(clear_pixel(&t(BGRA, IGNORE), half_red), [0, 0, 255, 255]);
    assert_eq!(clear_pixel(&t(A8, PREMULTIPLIED), half_red), [128]);
    assert_eq!(clear_pixel(&t(A8, STRAIGHT), half_red), [128]);
}

// ── The window and compatible targets of a Scintilla program (#2909) ──

const WINDOWS2909: &str = include_str!("testdata/d2d2909-windows.txt");
const ROWS: u64 = 0x600;
const RECT: u64 = 0x640;
const FROM: u64 = 0x680;
const WHITE: [f32; 4] = [1.0; 4];

/// An 8x8 target as the probe's, drawing with a white brush.
struct Canvas {
    ctx: ApiContext,
    p: Program,
    factory: u64,
    target: u64,
    white: u64,
}

impl Canvas {
    fn new(aliased: bool) -> Canvas {
        let (ctx, mut p) = program(WIC_32BPP_PBGRA, 8, 8);
        let factory = factory(&ctx, &mut p);
        let (hr, target) = target(&ctx, &mut p, factory, 0, 0);
        assert_eq!(hr, S_OK);
        let mut canvas = Canvas { ctx, p, factory, target, white: 0 };
        canvas.white = canvas.solid(target);
        canvas.on(target, "BeginDraw", &[]);
        canvas.on(target, "SetAntialiasMode", &[u64::from(aliased)]);
        canvas
    }

    /// Method `method` of the target `this`.
    fn on(&mut self, this: u64, method: &str, args: &[u64]) -> u64 {
        let kind = object(&self.ctx, this).unwrap().kind();
        let args: Vec<u64> = core::iter::once(this).chain(args.iter().copied()).collect();
        d2d(&self.ctx, &mut self.p, &format!("D2D_{kind:?}_{method}"), &args)
    }

    fn solid(&mut self, target: u64) -> u64 {
        colour(&mut self.p, WHITE);
        self.on(target, "CreateSolidColorBrush", &[COLOR, 0, OUT]);
        out(&mut self.p)
    }

    fn floats(&mut self, at: u64, values: &[f32]) -> u64 {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = self.p.write_bytes_at(at, &bytes);
        at
    }

    fn fill(&mut self, rect: [f32; 4], brush: u64) {
        let rect = self.floats(RECT, &rect);
        self.on(self.target, "FillRectangle", &[rect, brush]);
    }

    fn stroke(&mut self, rect: [f32; 4], width: f32) {
        let rect = self.floats(RECT, &rect);
        self.p.xmm[3] = u64::from(width.to_bits());
        self.on(self.target, "DrawRectangle", &[rect, self.white, u64::from(width.to_bits())]);
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32) {
        let point = |p: (f32, f32)| u64::from(p.0.to_bits()) | u64::from(p.1.to_bits()) << 32;
        self.on(self.target, "DrawLine", &[point(from), point(to), self.white, u64::from(width.to_bits())]);
    }

    fn clip(&mut self, rect: [f32; 4]) {
        let aa = self.on(self.target, "GetAntialiasMode", &[]);
        let rect = self.floats(ROWS, &rect);
        self.on(self.target, "PushAxisAlignedClip", &[rect, aa]);
    }

    /// A compatible target of `width` by `height`.
    fn compatible(&mut self, width: f32, height: f32) -> u64 {
        let size = self.floats(ROWS, &[width, height]);
        assert_eq!(self.on(self.target, "CreateCompatibleRenderTarget", &[size, 0, 0, 0, OUT]), S_OK);
        out(&mut self.p)
    }

    /// The probe's 4x3 bitmap: (0, 0), (1, 0) and (0, 1) opaque.
    fn pattern(&mut self) -> u64 {
        let other = self.compatible(4.0, 3.0);
        let white = self.solid(other);
        self.on(other, "BeginDraw", &[]);
        for rect in [[0.0, 0.0, 2.0, 1.0], [0.0, 1.0, 1.0, 2.0]] {
            let rect = self.floats(RECT, &rect);
            self.on(other, "FillRectangle", &[rect, white]);
        }
        assert_eq!(self.on(other, "EndDraw", &[0, 0]), S_OK);
        self.on(other, "GetBitmap", &[OUT]);
        let bitmap = out(&mut self.p);
        self.on(other, "Release", &[]);
        bitmap
    }

    fn tiled(&mut self, extend: u32, rect: [f32; 4]) {
        let bitmap = self.pattern();
        let _ = self.p.write_bytes_at(ROWS, &[extend.to_le_bytes(), extend.to_le_bytes(), [0; 4]].concat());
        self.on(self.target, "CreateBitmapBrush", &[bitmap, ROWS, 0, OUT]);
        let brush = out(&mut self.p);
        self.fill(rect, brush);
    }

    fn placed(&mut self, to: Option<[f32; 4]>, opacity: f32, from: Option<[f32; 4]>) {
        let bitmap = self.pattern();
        let to = to.map_or(0, |r| self.floats(RECT, &r));
        let from = from.map_or(0, |r| self.floats(FROM, &r));
        self.p.xmm[3] = u64::from(opacity.to_bits());
        self.on(self.target, "DrawBitmap", &[bitmap, to, u64::from(opacity.to_bits()), 1, from]);
    }

    /// The alpha of every pixel, as the probe prints it.
    fn alphas(&mut self) -> Vec<u8> {
        assert_eq!(self.on(self.target, "EndDraw", &[0, 0]), S_OK);
        pixels(&mut self.p).chunks(4).map(|px| px[3]).collect()
    }
}

fn drawn(name: &str, c: &mut Canvas) {
    let everything = [0.0, 0.0, 8.0, 8.0];
    let white = c.white;
    match name {
        "fill-whole" => c.fill([1.0, 2.0, 5.0, 4.0], white),
        "fill-half" => c.fill([1.5, 1.5, 4.5, 3.5], white),
        "fill-quarter" => c.fill([1.25, 1.75, 4.75, 3.25], white),
        "fill-empty" => c.fill([3.0, 3.0, 3.0, 6.0], white),
        "fill-swapped" => c.fill([5.0, 4.0, 1.0, 2.0], white),
        "rect-half" => c.stroke([1.5, 1.5, 5.5, 4.5], 1.0),
        "rect-whole" => c.stroke([1.0, 1.0, 5.0, 4.0], 1.0),
        "rect-wide" => c.stroke([2.0, 2.0, 6.0, 6.0], 2.0),
        "line-h-half" => c.line((1.0, 2.5), (6.0, 2.5), 1.0),
        "line-h-whole" => c.line((1.0, 3.0), (6.0, 3.0), 1.0),
        "line-v-half" => c.line((2.5, 1.0), (2.5, 6.0), 1.0),
        "line-diagonal" => c.line((1.0, 1.0), (6.0, 6.0), 1.0),
        "line-wide" => c.line((1.0, 4.0), (6.0, 4.0), 2.0),
        "clip-whole" => {
            c.clip([2.0, 2.0, 5.0, 5.0]);
            c.fill(everything, white);
        }
        "clip-half" => {
            c.clip([1.5, 1.5, 4.5, 4.5]);
            c.fill(everything, white);
        }
        "clip-clear" => {
            c.clip([2.0, 2.0, 5.0, 5.0]);
            colour(&mut c.p, WHITE);
            c.on(c.target, "Clear", &[COLOR]);
            c.on(c.target, "PopAxisAlignedClip", &[]);
        }
        "clip-nested" => {
            c.clip([1.0, 1.0, 5.0, 5.0]);
            c.clip([3.0, 0.0, 8.0, 8.0]);
            c.fill(everything, white);
        }
        "brush-wrap" => c.tiled(1, [1.0, 1.0, 8.0, 7.0]),
        "brush-clamp" => c.tiled(0, [1.0, 0.0, 8.0, 7.0]),
        "brush-default" => c.tiled(0, everything),
        "bitmap-null" => c.placed(None, 1.0, None),
        "bitmap-at" => c.placed(Some([2.0, 3.0, 6.0, 6.0]), 0.5, None),
        "bitmap-part" => c.placed(Some([3.0, 3.0, 5.0, 5.0]), 1.0, Some([0.0, 0.0, 2.0, 2.0])),
        _ => panic!("{name}"),
    }
}

/// Every drawing of the probe leaves each pixel the alpha Windows left (a
/// slanted antialiased line, whose edge pixels Direct2D samples, and a
/// clip's half pixel, within 8 of it).
#[test]
fn drawings_cover_the_pixels_windows_covers() {
    let mut seen = 0;
    for line in WINDOWS2909.lines().filter_map(|l| l.strip_prefix("draw ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let (name, aliased) = (words[0], words[1] == "aliased");
        let wanted: Vec<u8> = words[3..].concat().as_bytes().chunks(2).map(|h| u8::from_str_radix(core::str::from_utf8(h).unwrap(), 16).unwrap()).collect();
        let mut canvas = Canvas::new(aliased);
        drawn(name, &mut canvas);
        let got = canvas.alphas();
        let slack = if !aliased && (name == "line-diagonal" || name == "clip-half") { 8 } else { 0 };
        for (at, (&g, &w)) in got.iter().zip(&wanted).enumerate() {
            assert!(g.abs_diff(w) <= slack, "{name} aliased={aliased} pixel {},{}: {g:02x}, Windows {w:02x}", at % 8, at / 8);
        }
        assert_eq!((got.len(), wanted.len()), (64, 64), "{name}");
        seen += 1;
    }
    assert_eq!(seen, 29);
}

/// The new targets' and the bitmap's slots, IIDs and reports.
#[test]
fn window_and_compatible_targets_report_what_windows_reports() {
    for (who, method, kind) in [
        ("hwnd", "CheckWindowState", Kind::HwndTarget),
        ("hwnd", "Resize", Kind::HwndTarget),
        ("hwnd", "GetHwnd", Kind::HwndTarget),
        ("bitmaptarget", "GetBitmap", Kind::BitmapTarget),
    ] {
        let slot: usize = WINDOWS2909.lines().find_map(|l| l.strip_prefix(&format!("slot {who} {method}="))).unwrap().parse().unwrap();
        let ours: Vec<_> = methods(kind).iter().chain(added(kind)).collect();
        assert_eq!(ours.iter().position(|m| **m == method).map(|i| i + 3), Some(slot), "{method}");
    }
    for (name, kind) in [("ID2D1HwndRenderTarget", Kind::HwndTarget), ("ID2D1BitmapRenderTarget", Kind::BitmapTarget), ("ID2D1Bitmap", Kind::Bitmap)] {
        let iid = WINDOWS2909.lines().find_map(|l| l.strip_prefix(&format!("iid {name}="))).unwrap();
        assert!(interfaces(kind).contains(&iid), "{name}");
    }
    // A window target of no size, as a program that gives none gets, then
    // resized; a compatible one of a size in DIPs that is not whole.
    let mut c = Canvas::new(false);
    let _ = c.p.write_bytes_at(ROWS, &[1u64.to_le_bytes(), 0u64.to_le_bytes(), 0u64.to_le_bytes()].concat());
    props(&mut c.p, 0, 0);
    assert_eq!(c.on(c.factory, "CreateHwndRenderTarget", &[PROPS, ROWS, OUT]), S_OK);
    let window = out(&mut c.p);
    let report = |c: &mut Canvas, target: u64| {
        c.on(target, "GetPixelFormat", &[FROM]);
        let format = (read32(&mut c.p, FROM), read32(&mut c.p, FROM + 4));
        c.on(target, "GetPixelSize", &[FROM]);
        let pixels = (read32(&mut c.p, FROM), read32(&mut c.p, FROM + 4));
        c.on(target, "GetSize", &[FROM]);
        let size = floats::<2>(&mut c.p, FROM).unwrap();
        c.on(target, "GetDpi", &[FROM, FROM + 4]);
        let dpi = floats::<2>(&mut c.p, FROM).unwrap();
        format!("format={} alpha={} pixels={}x{} size={}x{} dpi={}x{}", format.0, format.1, pixels.0, pixels.1, size[0], size[1], (dpi[0] * 1000.0).round() / 1000.0, (dpi[1] * 1000.0).round() / 1000.0)
    };
    let windows = |name: &str| {
        let line = WINDOWS2909.lines().find_map(|l| l.strip_prefix(&format!("target {name} "))).unwrap();
        line.split_once(" aa=").unwrap().0.replace("118.154", "118.154")
    };
    assert_eq!(report(&mut c, window), windows("hwnd-default"));
    let _ = c.p.write_bytes_at(ROWS, &[17u32.to_le_bytes(), 9u32.to_le_bytes()].concat());
    assert_eq!(c.on(window, "Resize", &[ROWS]), S_OK);
    assert_eq!(report(&mut c, window), windows("hwnd-resized"));
    assert_eq!(c.on(window, "CheckWindowState", &[]), 0);
    assert_eq!(c.on(window, "GetHwnd", &[]), 1);
    let sized = c.compatible(8.0, 6.0);
    assert_eq!(report(&mut c, sized), windows("compatible-size"));
    let fraction = c.compatible(2.5, 3.25);
    assert_eq!(report(&mut c, fraction), windows("compatible-fraction"));
}

/// A bitmap made of the program's own pixels is drawn as they are, and
/// goes with its last reference.
#[test]
fn a_bitmap_of_the_programs_pixels_draws_and_goes() {
    let mut c = Canvas::new(true);
    let _ = c.p.write_bytes_at(RECT, &[0x40, 0x80, 0xC0, 0xFF].repeat(4));
    let _ = c.p.write_bytes_at(ROWS, &[BGRA.to_le_bytes(), PREMULTIPLIED.to_le_bytes()].concat());
    assert_eq!(c.on(c.target, "CreateBitmap", &[2 | 2 << 32, RECT, 8, ROWS, OUT]), S_OK);
    let bitmap = out(&mut c.p);
    c.p.xmm[3] = u64::from(1.0f32.to_bits());
    c.on(c.target, "DrawBitmap", &[bitmap, 0, 0, 0, 0]);
    assert_eq!(c.on(c.target, "EndDraw", &[0, 0]), S_OK);
    assert_eq!(pixels(&mut c.p)[..12], [0x40, 0x80, 0xC0, 0xFF, 0x40, 0x80, 0xC0, 0xFF, 0, 0, 0, 0]);
    assert_eq!(c.on(bitmap, "Release", &[]), 0);
    assert!(c.ctx.shared.borrow().ext.get::<State>().buffers.is_empty());
}
