//! A 64-bit program's GDI structures, strings, point arrays and bits
//! above 4 GiB are read and written whole (#2028): the 64-bit MSYS2
//! runtime's heap is at 0x8_0000_0000, whose low half is 0. Nothing is
//! written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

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

fn int(m: &mut High, at: u64) -> i32 {
    m.read_u32_at(at).unwrap() as i32
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// CreateDCA's driver name at an address with a low half of 0 is a name,
/// not NULL (#2123): with a display device it is answered as the same
/// name elsewhere, not as no driver (the screen).
#[test]
fn create_dc_takes_a_driver_whose_low_half_is_0_as_a_name() {
    let (ctx, mut m) = x64();
    let device = put(&mut m, HEAP + 0x100, b"\\\\.\\DISPLAY1\0");
    let zero_low = put(&mut m, HEAP, b"WINSPOOL\0");
    let elsewhere = put(&mut m, HEAP + 0x200, b"WINSPOOL\0");
    let named = gdi32(&ctx, &mut m, "CreateDCA", &[elsewhere, device, 0, 0]);
    assert_eq!(gdi32(&ctx, &mut m, "CreateDCA", &[zero_low, device, 0, 0]), named, "the name read whole");
    assert_eq!(gdi32(&ctx, &mut m, "CreateICA", &[zero_low, device, 0, 0]), named);
    assert_ne!(gdi32(&ctx, &mut m, "CreateDCA", &[0, device, 0, 0]), 0, "no driver: the display");
    low_half_untouched(&m);
}

/// A 4 by 2, 32 bits a pixel BITMAPINFOHEADER (top-down) at `at`.
fn header(m: &mut High, at: u64) -> u64 {
    let mut bytes = ints(&[40, 4, -2]);
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 24]);
    put(m, at, &bytes)
}

/// CreateDIBSection, SetDIBits and GetDIBits with the BITMAPINFO, the
/// bits and the bits' out above 4 GiB; GetObjectA's BITMAP and the DIB
/// colour table calls' buffers too.
#[test]
fn dib_calls_take_bitmapinfo_and_bits_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let dc = gdi32(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    assert_ne!(dc, 0);
    let info = header(&mut m, HEAP);
    let bits_out = HEAP + 0x100;
    m.write_bytes_at(bits_out, &[0xAA; 8]).unwrap();
    let section = gdi32(&ctx, &mut m, "CreateDIBSection", &[dc, info, 0, bits_out, 0, 0]);
    assert_ne!(section, 0);
    assert_ne!(m.read_u64_at(bits_out), Some(0xAAAA_AAAA_AAAA_AAAA), "the bits' pointer, written whole");
    // GetObjectA's BITMAP (64-bit: 32 bytes, bmWidth at 4, bmHeight at 8).
    let object = HEAP + 0x180;
    assert_eq!(gdi32(&ctx, &mut m, "GetObjectA", &[section, 32, object]), 32);
    assert_eq!((int(&mut m, object + 4), int(&mut m, object + 8)), (4, 2));
    let _ = gdi32(&ctx, &mut m, "SelectObject", &[dc, section]);
    let pixels: Vec<u8> = (0..32u8).map(|i| if i % 4 == 3 { 0 } else { i + 1 }).collect();
    let bits = put(&mut m, HEAP + 0x200, &pixels);
    assert_eq!(gdi32(&ctx, &mut m, "SetDIBits", &[dc, section, 0, 2, bits, info, 0]), 2);
    let back = HEAP + 0x300;
    let info2 = header(&mut m, HEAP + 0x380);
    assert_eq!(gdi32(&ctx, &mut m, "GetDIBits", &[dc, section, 0, 2, back, info2, 0]), 2);
    assert_eq!(m.read_bytes_at(back, 32), Some(pixels));
    assert_eq!(int(&mut m, info2 + 20), 32, "biSizeImage written whole");
    low_half_untouched(&m);
}

/// Points, rectangles, regions, a LOGBRUSH, a LOGFONTA, text metrics,
/// the face name, text and its extent, character widths: all above
/// 4 GiB.
#[test]
fn point_region_font_and_text_calls_take_their_buffers_above_4_gib_whole() {
    let (ctx, mut m) = x64();
    let dc = gdi32(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    let bitmap = gdi32(&ctx, &mut m, "CreateCompatibleBitmap", &[dc, 32, 32]);
    let _ = gdi32(&ctx, &mut m, "SelectObject", &[dc, bitmap]);
    // MoveToEx's previous position.
    let previous = HEAP + 0x100;
    assert_eq!(gdi32(&ctx, &mut m, "MoveToEx", &[dc, 5, 6, 0]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "MoveToEx", &[dc, 7, 8, previous]), 1);
    assert_eq!((int(&mut m, previous), int(&mut m, previous + 4)), (5, 6));
    // LPtoDP in MM_TEXT, a polyline from points up there.
    let points = put(&mut m, HEAP + 0x140, &ints(&[3, 4, 10, 12]));
    assert_eq!(gdi32(&ctx, &mut m, "LPtoDP", &[dc, points, 2]), 1);
    assert_eq!((int(&mut m, points), int(&mut m, points + 12)), (3, 12));
    assert_eq!(gdi32(&ctx, &mut m, "Polyline", &[dc, points, 2]), 1);
    // A region from a RECT, its box and its RGNDATA.
    let rect = put(&mut m, HEAP + 0x200, &ints(&[1, 2, 11, 12]));
    let region = gdi32(&ctx, &mut m, "CreateRectRgnIndirect", &[rect]);
    assert_ne!(region, 0);
    let bounds = HEAP + 0x240;
    assert_ne!(gdi32(&ctx, &mut m, "GetRgnBox", &[region, bounds]), 0);
    assert_eq!(m.read_bytes_at(bounds, 16), Some(ints(&[1, 2, 11, 12])));
    let needed = gdi32(&ctx, &mut m, "GetRegionData", &[region, 0, 0]);
    let data = HEAP + 0x280;
    assert_eq!(gdi32(&ctx, &mut m, "GetRegionData", &[region, needed, data]), needed);
    assert_eq!(int(&mut m, data), 32, "RGNDATAHEADER's dwSize");
    // CreateBrushIndirect's LOGBRUSH and GetObjectA's (64-bit: 16 bytes).
    let logbrush = put(&mut m, HEAP + 0x300, &ints(&[0, 0x00FF00, 0, 0]));
    let brush = gdi32(&ctx, &mut m, "CreateBrushIndirect", &[logbrush]);
    let brush_out = HEAP + 0x340;
    assert_ne!(gdi32(&ctx, &mut m, "GetObjectA", &[brush, 16, brush_out]), 0);
    assert_eq!(int(&mut m, brush_out + 4), 0x00FF00);
    // CreateFontIndirectA's LOGFONTA and GetObjectA's.
    let mut logfont = ints(&[-12, 0, 0, 0, 400]);
    logfont.extend_from_slice(&[0; 8]);
    logfont.extend_from_slice(b"Arial");
    logfont.resize(60, 0);
    let logfont = put(&mut m, HEAP + 0x400, &logfont);
    let font = gdi32(&ctx, &mut m, "CreateFontIndirectA", &[logfont]);
    assert_ne!(font, 0);
    let font_out = HEAP + 0x480;
    assert_eq!(gdi32(&ctx, &mut m, "GetObjectA", &[font, 60, font_out]), 60);
    assert_eq!(m.read_bytes_at(font_out + 28, 6), Some(b"Arial\0".to_vec()));
    // The DC's TEXTMETRICA, face name, a text's extent, ExtTextOutA's
    // rectangle, text and advances, and GetCharWidthA's widths.
    let metrics = HEAP + 0x500;
    assert_eq!(gdi32(&ctx, &mut m, "GetTextMetricsA", &[dc, metrics]), 1);
    assert!(int(&mut m, metrics) > 0, "tmHeight");
    let face = HEAP + 0x580;
    assert!(gdi32(&ctx, &mut m, "GetTextFaceA", &[dc, 32, face]) > 1);
    assert_ne!(m.read_bytes_at(face, 1), Some(vec![0]));
    let text = put(&mut m, HEAP + 0x600, b"Hi");
    let size = HEAP + 0x620;
    assert_eq!(gdi32(&ctx, &mut m, "GetTextExtentPoint32A", &[dc, text, 2, size]), 1);
    assert!(int(&mut m, size) > 0 && int(&mut m, size + 4) > 0);
    let dx = put(&mut m, HEAP + 0x640, &ints(&[5, 5]));
    assert_eq!(gdi32(&ctx, &mut m, "ExtTextOutA", &[dc, 0, 0, 4, rect, text, 2, dx]), 1);
    let widths = HEAP + 0x680;
    assert_eq!(gdi32(&ctx, &mut m, "GetCharWidthA", &[dc, u64::from(b'A'), u64::from(b'B'), widths]), 1);
    assert!(int(&mut m, widths) > 0 && int(&mut m, widths + 4) > 0);
    low_half_untouched(&m);
}
