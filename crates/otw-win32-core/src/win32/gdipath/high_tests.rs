//! A 64-bit program's path with its points, counts, types, text and
//! advances above 4 GiB (#2064): the path's arms read them whole, and
//! GetPath, the world transform calls and CombineTransform write and read
//! their arrays and XFORMs whole. Nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn gdi32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn ints(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// GetPath's points and types, read through buffers up there.
fn path_of(ctx: &ApiContext, m: &mut High, dc: u64) -> Vec<(i32, i32, u8)> {
    let n = gdi32(ctx, m, "GetPath", &[dc, 0, 0, 0]);
    assert!(n < 0x1000, "a path: {n:#x}");
    let (points, types) = (HEAP + 0x1000, HEAP + 0x3000);
    assert_eq!(gdi32(ctx, m, "GetPath", &[dc, points, types, n]), n);
    (0..n).map(|i| (m.read_u32_at(points + 8 * i).unwrap() as i32, m.read_u32_at(points + 8 * i + 4).unwrap() as i32, m.read_bytes_at(types + i, 1).unwrap()[0])).collect()
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn a_paths_figures_and_text_above_4_gib_are_read_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let dc = gdi32(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    let bitmap = gdi32(&ctx, &mut m, "CreateCompatibleBitmap", &[dc, 64, 64]);
    let _ = gdi32(&ctx, &mut m, "SelectObject", &[dc, bitmap]);
    // PT_MOVETO 6, PT_LINETO 2, PT_CLOSEFIGURE 1.
    let points = put(&mut m, HEAP, &ints(&[1, 2, 30, 4, 20, 40]));
    let counts = put(&mut m, HEAP + 0x40, &ints(&[3]));
    let types = put(&mut m, HEAP + 0x60, &[6, 2, 2]);
    assert_eq!(gdi32(&ctx, &mut m, "BeginPath", &[dc]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "Polyline", &[dc, points, 3]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "PolyPolygon", &[dc, points, counts, 1]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "PolyDraw", &[dc, points, types, 3]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "PolylineTo", &[dc, points, 3]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "EndPath", &[dc]), 1);
    let path = path_of(&ctx, &mut m, dc);
    let figure = [(1, 2, 6), (30, 4, 2), (20, 40, 2)];
    assert_eq!(path[..3], figure, "Polyline's");
    assert_eq!(path[3..6], [(1, 2, 6), (30, 4, 2), (20, 40, 3)], "PolyPolygon's, closed");
    assert_eq!(path[6..9], figure, "PolyDraw's");
    assert_eq!(path[path.len() - 3..], [(1, 2, 2), (30, 4, 2), (20, 40, 2)], "PolylineTo's");
    // Text in a path: its glyphs' outlines, from text and advances up there.
    let text = put(&mut m, HEAP + 0x80, &[b'H', 0, b'i', 0]);
    let dx = put(&mut m, HEAP + 0xA0, &ints(&[9, 9]));
    assert_eq!(gdi32(&ctx, &mut m, "AbortPath", &[dc]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "BeginPath", &[dc]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "ExtTextOutW", &[dc, 0, 0, 0, 0, text, 2, dx]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "EndPath", &[dc]), 1);
    assert!(!path_of(&ctx, &mut m, dc).is_empty(), "the glyphs' outlines");
    // The world transform: set, read back and combined, all up there.
    assert_eq!(gdi32(&ctx, &mut m, "SetGraphicsMode", &[dc, 2]), 1);
    let xform = put(&mut m, HEAP + 0x100, &floats(&[2.0, 0.0, 0.0, 3.0, 5.0, 7.0]));
    assert_eq!(gdi32(&ctx, &mut m, "SetWorldTransform", &[dc, xform]), 1);
    let back = HEAP + 0x140;
    assert_eq!(gdi32(&ctx, &mut m, "GetWorldTransform", &[dc, back]), 1);
    assert_eq!(m.read_bytes_at(back, 24), Some(floats(&[2.0, 0.0, 0.0, 3.0, 5.0, 7.0])));
    let combined = HEAP + 0x180;
    assert_eq!(gdi32(&ctx, &mut m, "CombineTransform", &[combined, xform, back]), 1);
    assert_eq!(m.read_bytes_at(combined, 24), Some(floats(&[4.0, 0.0, 0.0, 9.0, 15.0, 28.0])));
    low_half_untouched(&m);
}
