//! A 64-bit program's text calls with their text, advances, RECTs, glyph
//! arrays, outs and GCP_RESULTS above 4 GiB (#2064): the TrueType arms
//! (`intercept`, `font_call`), the bitmap faces' wide text,
//! GetTextExtentExPoint, GetTextMetricsW and GetCharacterPlacement take
//! them whole. Nothing is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const UNTOUCHED: u32 = 0xAAAA_AAAA;

fn gdi32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn ints(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn word(m: &mut High, at: u64) -> u32 {
    m.read_u32_at(at).unwrap()
}

/// A 64-bit process with a memory DC and the region above 4 GiB filled
/// with 0xAA.
fn x64() -> (ApiContext, High, u64) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.write_bytes_at(HEAP, &[0xAA; 0x2000]).unwrap();
    let dc = gdi32(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    let bitmap = gdi32(&ctx, &mut m, "CreateCompatibleBitmap", &[dc, 64, 32]);
    let _ = gdi32(&ctx, &mut m, "SelectObject", &[dc, bitmap]);
    (ctx, m, dc)
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// OTW's own TrueType font (always there: it is built in), selected.
fn truetype(ctx: &ApiContext, m: &mut High, dc: u64) {
    let face = put(m, HEAP + 0x1F00, &wide("OTW Caption Icons"));
    let font = gdi32(ctx, m, "CreateFontW", &[(-16i32) as u32 as u64, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, face]);
    assert_ne!(font, 0);
    let _ = gdi32(ctx, m, "SelectObject", &[dc, font]);
    assert!(crate::win32::ttfont::truetype_dc(ctx, dc as u32).is_some(), "a TrueType font on the DC");
}

#[test]
fn truetype_text_calls_take_their_buffers_above_4_gib_whole() {
    let (ctx, mut m, dc) = x64();
    truetype(&ctx, &mut m, dc);
    let text = put(&mut m, HEAP, &wide("AB"));
    // GetTextMetricsW, the extents.
    let metrics = HEAP + 0x40;
    assert_eq!(gdi32(&ctx, &mut m, "GetTextMetricsW", &[dc, metrics]), 1);
    assert_ne!(word(&mut m, metrics), UNTOUCHED, "tmHeight");
    let size = HEAP + 0x80;
    assert_eq!(gdi32(&ctx, &mut m, "GetTextExtentPoint32W", &[dc, text, 2, size]), 1);
    assert_ne!(word(&mut m, size + 4), UNTOUCHED);
    let (fit, dx, ex_size) = (HEAP + 0x90, HEAP + 0xA0, HEAP + 0xB0);
    assert_eq!(gdi32(&ctx, &mut m, "GetTextExtentExPointW", &[dc, text, 2, 10_000, fit, dx, ex_size]), 1);
    assert_eq!(word(&mut m, fit), 2);
    assert_ne!(word(&mut m, dx + 4), UNTOUCHED, "the second extent");
    assert_eq!(word(&mut m, ex_size + 4), word(&mut m, size + 4));
    // ExtTextOutW's rectangle, text and advances; TextOutW's text.
    let rect = put(&mut m, HEAP + 0xC0, &ints(&[0, 0, 40, 20]));
    let advances = put(&mut m, HEAP + 0xE0, &ints(&[9, 9]));
    assert_eq!(gdi32(&ctx, &mut m, "ExtTextOutW", &[dc, 1, 1, 6, rect, text, 2, advances]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "TextOutW", &[dc, 1, 1, text, 2]), 1);
    // The glyphs of the text, their widths and ABCs, their extent.
    let glyphs = HEAP + 0x100;
    assert_eq!(gdi32(&ctx, &mut m, "GetGlyphIndicesW", &[dc, text, 2, glyphs, 0]), 2);
    assert_ne!(m.read_bytes_at(glyphs, 4), Some(vec![0xAA; 4]));
    let widths = HEAP + 0x110;
    assert_eq!(gdi32(&ctx, &mut m, "GetCharWidthI", &[dc, 0, 2, glyphs, widths]), 1);
    assert_ne!(word(&mut m, widths + 4), UNTOUCHED);
    let abc = HEAP + 0x120;
    assert_eq!(gdi32(&ctx, &mut m, "GetCharABCWidthsI", &[dc, 0, 2, glyphs, abc]), 1);
    assert_ne!(word(&mut m, abc + 20), UNTOUCHED);
    let glyph_size = HEAP + 0x140;
    assert_eq!(gdi32(&ctx, &mut m, "GetTextExtentPointI", &[dc, glyphs, 2, glyph_size]), 1);
    assert_ne!(word(&mut m, glyph_size + 4), UNTOUCHED);
    let floats = HEAP + 0x150;
    assert_eq!(gdi32(&ctx, &mut m, "GetCharWidthFloatW", &[dc, 0x41, 0x42, floats]), 1);
    assert_ne!(word(&mut m, floats + 4), UNTOUCHED);
    // The font's file ("\0\x01\0\0" or "true"), its outline metrics, a
    // glyph's metrics through a MAT2 up there.
    let data = HEAP + 0x160;
    assert_eq!(gdi32(&ctx, &mut m, "GetFontData", &[dc, 0, 0, data, 4]), 4);
    assert_ne!(word(&mut m, data), UNTOUCHED);
    let needed = gdi32(&ctx, &mut m, "GetOutlineTextMetricsW", &[dc, 0, 0]);
    assert!(needed > 200 && needed < 0x800, "{needed}");
    let otm = HEAP + 0x800;
    assert_eq!(gdi32(&ctx, &mut m, "GetOutlineTextMetricsW", &[dc, needed, otm]), needed);
    assert_eq!(u64::from(word(&mut m, otm)), needed, "otmSize");
    let mat = put(&mut m, HEAP + 0x180, &[0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]);
    let gm = HEAP + 0x1A0;
    assert_eq!(gdi32(&ctx, &mut m, "GetGlyphOutlineW", &[dc, 0x41, 0, gm, 0, 0, mat]), 1);
    assert_ne!(word(&mut m, gm + 8), UNTOUCHED, "gmptGlyphOrigin");
    low_half_untouched(&m);
}

#[test]
fn get_character_placement_writes_a_64_bit_gcp_results_arrays_whole() {
    let (ctx, mut m, dc) = x64();
    truetype(&ctx, &mut m, dc);
    let text = put(&mut m, HEAP, &wide("AB"));
    // GCP_RESULTSW of a 64-bit process: lStructSize at 0, lpOutString 8,
    // lpOrder 16, lpDx 24, lpCaretPos 32, lpClass 40, lpGlyphs 48,
    // nGlyphs 56, nMaxFit 60.
    let (out, order, dx, carets, glyphs) = (HEAP + 0x200, HEAP + 0x220, HEAP + 0x240, HEAP + 0x260, HEAP + 0x280);
    let results = HEAP + 0x100;
    let mut gcp = 64u32.to_le_bytes().to_vec();
    gcp.extend([0; 4]);
    for pointer in [out, order, dx, carets, 0, glyphs] {
        gcp.extend(pointer.to_le_bytes());
    }
    gcp.extend(ints(&[2, 0]));
    put(&mut m, results, &gcp);
    let placed = gdi32(&ctx, &mut m, "GetCharacterPlacementW", &[dc, text, 2, 0, results, 0]);
    assert_ne!(placed, 0);
    assert_eq!(m.read_bytes_at(out, 4), Some(wide("AB")[..4].to_vec()), "lpOutString");
    assert_eq!((word(&mut m, order), word(&mut m, order + 4)), (0, 1), "lpOrder");
    assert_eq!(word(&mut m, dx) + word(&mut m, dx + 4), placed as u32 & 0xFFFF, "lpDx adds up to the width");
    assert_eq!(word(&mut m, carets), 0, "the first caret");
    assert_eq!(word(&mut m, results + 60), 2, "nMaxFit at 60");
    assert_eq!(m.read_bytes_at(results + 8, 48), Some(gcp[8..56].to_vec()), "the pointers left whole");
    low_half_untouched(&m);
}

#[test]
fn a_bitmap_faces_wide_text_and_metrics_above_4_gib_are_whole() {
    // The DC's own font: a bitmap face (System). Its wide text, TextOutW
    // and ExtTextOutW's, is read whole; GetTextMetricsW (TEXTMETRICA
    // widened) and GetCharWidthW write whole.
    let (ctx, mut m, dc) = x64();
    let text = put(&mut m, HEAP, &wide("Hi\u{416}"));
    let rect = put(&mut m, HEAP + 0x20, &ints(&[0, 0, 40, 20]));
    let advances = put(&mut m, HEAP + 0x40, &ints(&[8, 8, 8]));
    assert_eq!(gdi32(&ctx, &mut m, "ExtTextOutW", &[dc, 1, 1, 4, rect, text, 3, advances]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "TextOutW", &[dc, 1, 1, text, 3]), 1);
    let metrics = HEAP + 0x80;
    assert_eq!(gdi32(&ctx, &mut m, "GetTextMetricsW", &[dc, metrics]), 1);
    assert!(word(&mut m, metrics) > 0 && word(&mut m, metrics) != UNTOUCHED, "tmHeight");
    assert_eq!(m.read_bytes_at(metrics + 60, 1), Some(vec![0xAA]), "TEXTMETRICW's 60 bytes, nothing past");
    let widths = HEAP + 0xC0;
    assert_eq!(gdi32(&ctx, &mut m, "GetCharWidthW", &[dc, 0x416, 0x417, widths]), 1);
    assert_ne!(word(&mut m, widths + 4), UNTOUCHED);
    let size = HEAP + 0xE0;
    let (fit, extents) = (HEAP + 0xF0, HEAP + 0x100);
    assert_eq!(gdi32(&ctx, &mut m, "GetTextExtentExPointW", &[dc, text, 3, 10_000, fit, extents, size]), 1);
    assert_eq!(word(&mut m, fit), 3);
    assert_ne!(word(&mut m, extents + 8), UNTOUCHED);
    low_half_untouched(&m);
}
