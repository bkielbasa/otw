//! GDI's text of complex scripts shaped by Uniscribe's engine (#798,
//! `win32::lpk` in the core): what the USP and MIXTEXT guests saw in the
//! headless runner, pinned on memory DCs. TextOutW, ExtTextOutW,
//! DrawTextW and GetTextExtentPoint32W of Arabic and Hebrew give what
//! ScriptStringOut gives; Latin text keeps GDI's own path, a glyph per
//! character at its advance.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::lpk::{self, ETO_IGNORELANGUAGE, ETO_RTLREADING};
use crate::win32::nt6::testing::Sparse;

const W: u32 = 320;
const H: u32 = 48;

fn w(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "GDI32.dll", name, args) as u32
}

fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "USER32.dll", name, args) as u32
}

fn usp(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "USP10.dll", name, args) as u32
}

/// A white memory DC with `face` at -`size` pixels on a transparent
/// background, or None when the fonts folder lacks the face.
fn dc_with(ctx: &ApiContext, memory: &mut Sparse, face: &str, size: i32) -> Option<u32> {
    crate::win32::fonts::db().family_index(face)?;
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, W, H]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, W, H, 0x00FF_0062]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-size).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    Some(hdc)
}

/// Two such DCs (what is drawn, and what it is compared with).
fn pair(ctx: &ApiContext, memory: &mut Sparse, face: &str, size: i32) -> Option<(u32, u32)> {
    Some((dc_with(ctx, memory, face, size)?, dc_with(ctx, memory, face, size)?))
}

fn put(memory: &mut Sparse, at: u32, text: &str) -> u32 {
    let units = w(text);
    let _ = memory.write_bytes(at, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    units.len() as u32
}

fn pixels(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<u32> {
    (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).map(|(x, y)| gdi(ctx, memory, "GetPixel", &[hdc, x, y])).collect()
}

fn inked(pixels: &[u32]) -> bool {
    pixels.iter().any(|&p| p != 0xFFFFFF)
}

/// The leftmost and rightmost inked columns.
fn ink_span(pixels: &[u32]) -> (u32, u32) {
    let columns: Vec<u32> = (0..W).filter(|&x| (0..H).any(|y| pixels[(y * W + x) as usize] != 0xFFFFFF)).collect();
    (columns[0], *columns.last().unwrap())
}

fn extent(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32) -> i32 {
    gdi(ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x1000, len, 0x900]);
    memory.read_u32(0x900).unwrap() as i32
}

/// ScriptStringAnalyse(SSA_GLYPHS | SSA_FALLBACK) of the text at 0x1000,
/// drawn at (4, 8): the analysis' width.
fn script_string_out(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32) -> i32 {
    let hr = usp(ctx, memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS | SSA_FALLBACK, 0, 0, 0, 0, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    let ssa = memory.read_u32(0x800).unwrap();
    assert_eq!(usp(ctx, memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let size = usp(ctx, memory, "ScriptString_pSize", &[ssa]);
    let width = memory.read_u32(size).unwrap() as i32;
    let _ = memory.write_u32(0x800, ssa);
    usp(ctx, memory, "ScriptStringFree", &[0x800]);
    width
}

/// The DC's font linked for `text` and shaped as the language pack
/// shapes a line.
fn line_on(ctx: &ApiContext, hdc: u32, text: &str, rtl: bool) -> lpk::Line {
    let units = w(text);
    let (font, attrs) = ttfont::dc_font(ctx, hdc).unwrap();
    let linked = ttfont::link_on_dc(ctx, &attrs, &font, &units);
    lpk::shape(&linked, &units, rtl, None).expect("shaped")
}

/// Salam in Tahoma: TextOutW draws ScriptStringOut's very pixels — seen
/// with its initial form, lam-alef one ligature, meem — and
/// GetTextExtentPoint32W measures ScriptString_pSize's width (the USP
/// guest's check).
#[test]
fn textoutw_of_arabic_draws_and_measures_as_scriptstringout() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "سلام");
    let line = line_on(&ctx, a, "سلام", false);
    // From the left: meem, lam-alef, seen.init.
    assert_eq!(line.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [449, 848, 775]);
    assert_eq!(line.owners, [3, 1, 0]);
    assert_eq!(line.widths.iter().sum::<i32>(), line.width());
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    let width = script_string_out(&ctx, &mut memory, b, len);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(inked(&pa));
    assert_eq!(pa, pixels(&ctx, &mut memory, b), "TextOutW draws as ScriptStringOut");
    assert_eq!(extent(&ctx, &mut memory, a, len), width);
    assert_eq!(width, line.width());
    // Unshaped (ETO_IGNORELANGUAGE): four letters, wider, other pixels.
    let c = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    gdi(&ctx, &mut memory, "ExtTextOutW", &[c, 4, 8, ETO_IGNORELANGUAGE, 0, 0x1000, len, 0]);
    assert_ne!(pixels(&ctx, &mut memory, c), pa);
}

/// GetTextExtentExPointW gives each character its cluster's share (lam
/// and alef the ligature's), adding up to the line's width; DrawTextW
/// draws the line as TextOutW does.
#[test]
fn extents_and_drawtextw_of_arabic_follow_the_shaped_line() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "سلام");
    let line = line_on(&ctx, a, "سلام", false);
    gdi(&ctx, &mut memory, "GetTextExtentExPointW", &[a, 0x1000, len, 0, 0, 0xB00, 0x900]);
    let ex: Vec<i32> = (0..len).map(|i| memory.read_u32(0xB00 + i * 4).unwrap() as i32).collect();
    let mut sum = 0;
    let want: Vec<i32> = line.widths.iter().map(|w| {
        sum += w;
        sum
    }).collect();
    assert_eq!(ex, want);
    assert_eq!(ex[3], line.width());
    // DrawTextW at (4, 8), one line, not clipped: TextOutW's pixels.
    for (i, v) in [4i32, 8, 300, 40].iter().enumerate() {
        let _ = memory.write_u32(0x980 + i as u32 * 4, *v as u32);
    }
    user(&ctx, &mut memory, "DrawTextW", &[a, 0x1000, len, 0x980, 0x20 | 0x100]);
    gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 8, 0x1000, len]);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(inked(&pa));
    assert_eq!(pa, pixels(&ctx, &mut memory, b), "DrawTextW draws as TextOutW");
}

/// Hebrew is drawn right to left: its glyphs reversed, its widths in
/// the characters' order. In a left-to-right paragraph Latin before it
/// stays on the left; ETO_RTLREADING makes the paragraph right to left,
/// and the Hebrew run comes first from the left.
#[test]
fn hebrew_runs_are_reordered_by_their_bidi_levels() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Tahoma", 24) else { return };
    // The letters' glyphs, of the font linked to Tahoma that has them.
    let (font, attrs) = ttfont::dc_font(&ctx, a).unwrap();
    let linked = ttfont::link_on_dc(&ctx, &attrs, &font, &w("שלום"));
    let line = line_on(&ctx, a, "שלום", false);
    let mut reversed: Vec<u16> = linked.glyphs.iter().map(|g| g.glyph).collect();
    reversed.reverse();
    assert_eq!(line.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), reversed);
    assert_eq!(line.owners, [3, 2, 1, 0]);
    // "ab שלום": a b space, then the Hebrew from its end.
    let ltr = line_on(&ctx, a, "ab שלום", false);
    assert_eq!(ltr.owners, [0, 1, 2, 6, 5, 4, 3]);
    let rtl = line_on(&ctx, a, "ab שלום", true);
    assert_eq!(rtl.owners, [6, 5, 4, 3, 2, 0, 1]);
    // Drawn so: ExtTextOutW with ETO_RTLREADING and TA_RTLREADING alike.
    let len = put(&mut memory, 0x1000, "ab שלום");
    gdi(&ctx, &mut memory, "ExtTextOutW", &[a, 4, 8, ETO_RTLREADING, 0, 0x1000, len, 0]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[b, lpk::TA_RTLREADING]);
    gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 8, 0x1000, len]);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(inked(&pa));
    assert_eq!(pa, pixels(&ctx, &mut memory, b));
    let c = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    gdi(&ctx, &mut memory, "TextOutW", &[c, 4, 8, 0x1000, len]);
    assert_ne!(pixels(&ctx, &mut memory, c), pa, "the left-to-right paragraph is ordered otherwise");
}

/// Latin text keeps GDI's path (Windows' TextOutW makes no ligature and
/// does not kern it): "office AV" in Carlito, whose GSUB has ffi and
/// whose GPOS kerns AV, draws a glyph per character at its advance, as
/// with ETO_IGNORELANGUAGE, and measures the advances' sum.
#[test]
fn latin_text_keeps_gdis_path() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Carlito", 24) else { return };
    let len = put(&mut memory, 0x1000, "office AV");
    assert!(!lpk::needs_shaping(&w("office AV")));
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[b, 4, 8, ETO_IGNORELANGUAGE, 0, 0x1000, len, 0]);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(inked(&pa));
    assert_eq!(pa, pixels(&ctx, &mut memory, b));
    let (font, _) = ttfont::dc_font(&ctx, a).unwrap();
    let advances: i32 = "office AV".chars().map(|c| font.char_advance(c as u32)).sum();
    assert_eq!(extent(&ctx, &mut memory, a, len), advances);
}

/// A combining acute is put on its base by GPOS: its glyph has no
/// advance and an offset back, where the unshaped mark would sit after
/// its base.
#[test]
fn a_combining_mark_sits_on_its_base() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "DejaVu Sans", 32) else { return };
    let line = line_on(&ctx, a, "a\u{301}", false);
    assert_eq!(line.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [68, 690]);
    assert_eq!(line.advances[1], 0);
    assert_ne!(line.offsets[1], (0, 0));
    // The cluster's advance shared by its two characters.
    assert_eq!(line.widths.iter().sum::<i32>(), line.advances[0]);
    let len = put(&mut memory, 0x1000, "a\u{301}");
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    script_string_out(&ctx, &mut memory, b, len);
    let pa = pixels(&ctx, &mut memory, a);
    assert_eq!(pa, pixels(&ctx, &mut memory, b), "TextOutW draws as ScriptStringOut");
    assert_eq!(extent(&ctx, &mut memory, a, len), line.advances[0]);
}

/// lpDx gives each character's width to its cluster: lam and alef's
/// together are the ligature's advance.
#[test]
fn lpdx_widths_go_to_the_clusters() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let units = w("سلام");
    let (font, attrs) = ttfont::dc_font(&ctx, a).unwrap();
    let linked = ttfont::link_on_dc(&ctx, &attrs, &font, &units);
    let line = lpk::shape(&linked, &units, false, Some(&[20, 10, 10, 30])).unwrap();
    // From the left: meem (30), lam-alef (10 + 10), seen (20).
    assert_eq!(line.advances, [30, 20, 20]);
    assert_eq!(line.width(), 70);
}

/// A bitmap face (the System font) draws Arabic as TrueType, shaped
/// (`gdi::mixed`): the Latin around it stays the face's, the Arabic
/// three glyphs from the right; its characters' widths add up to the
/// line's, and a caption cut to fit keeps a prefix of the characters.
#[test]
fn a_bitmap_faces_arabic_is_shaped_in_truetype() {
    let (ctx, _memory) = crate::win32::nt6::testing::x86();
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let face = gfx::pick_face(13, false);
    let system = LogFont { height: 16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"System".to_vec() };
    let lf = gdi::mixed::fallback_logfont(face, &system);
    let units = w("ab سلام.txt");
    let mixed = gdi::mixed::layout(&ctx, face, &lf, 0, &units);
    let (_, widths) = mixed.shaped.as_ref().expect("shaped");
    assert_eq!(widths.len(), units.len());
    assert_eq!(widths.iter().sum::<i32>(), mixed.width());
    // a b space, the Arabic from its end, then ".txt".
    let bitmap = |k: usize| matches!(mixed.pieces[k], gdi::mixed::Piece::Bitmap(_));
    assert_eq!(mixed.starts, [0, 1, 2, 6, 4, 3, 7, 8, 9, 10]);
    assert!([0, 1, 2, 6, 7, 8, 9].iter().all(|&k| bitmap(k)), "the face's own characters");
    assert!([3, 4, 5].iter().all(|&k| !bitmap(k)), "the Arabic is TrueType");
    // Unshaped, it is a piece per character in their order.
    let plain = gdi::mixed::layout_as(&ctx, face, &lf, 0, &units, false);
    assert!(plain.shaped.is_none());
    assert_eq!(plain.pieces.len(), units.len());
}

/// ScriptStringOut on a raster font's DC still draws its glyphs as they
/// are (Uniscribe's order), not shaped again by GDI.
#[test]
fn raster_glyphs_are_not_shaped_twice() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let a = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    gdi(&ctx, &mut memory, "SelectObject", &[a, system]);
    let (units, _) = raster_units(&[0x645, 0x627, 0x644, 0x633], &[8, 8, 8, 8]);
    let plain = gdi::mixed::layout_on_dc_as(&ctx, a, &units, false).unwrap().0;
    assert!(plain.shaped.is_none());
    assert_eq!(plain.starts, [0, 1, 2, 3]);
    let len = put(&mut memory, 0x1000, "سلام");
    script_string_out(&ctx, &mut memory, a, len);
    assert!(inked(&pixels(&ctx, &mut memory, a)));
}

/// The line's ink spans what its width says: the first glyph at the
/// origin, the last ending near the width (no glyph lost or doubled).
#[test]
fn a_shaped_line_is_drawn_where_it_is_measured() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "سلام عليكم");
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    let width = extent(&ctx, &mut memory, a, len);
    let (left, right) = ink_span(&pixels(&ctx, &mut memory, a));
    assert!(left >= 4 && left <= 8, "{left}");
    assert!((right as i32 - (4 + width)).abs() <= 3, "{right} against {}", 4 + width);
}

/// A window's caption, laid out under the process's lock (Notepad++'s
/// title with a file named in Arabic): shaped too, its characters'
/// widths in their order for cutting it to fit.
#[test]
fn a_caption_in_arabic_is_shaped_under_the_lock() {
    let (ctx, _memory) = crate::win32::nt6::testing::x86();
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let face = gfx::pick_face(13, false);
    let units = w("سلام.txt - Notepad++");
    let line = ttfont::FaceLine::new_in(&ctx.shared.borrow(), face, &units);
    let ttfont::FaceLine::Mixed(mixed) = &line else { panic!("laid out with TrueType") };
    let (_, widths) = mixed.shaped.as_ref().expect("shaped");
    assert_eq!(&mixed.starts[..3], [3, 1, 0], "meem, lam-alef, seen from the left");
    assert_eq!(widths.iter().sum::<i32>(), line.width(face));
    assert_eq!(mixed.unit_advances(), *widths);
}

/// GDI's lines with explicit bidi codes are resolved by Unicode's full
/// algorithm (#799's `bidi`, through `itemize_with`): an RLO ... PDF
/// override draws its Latin letters right to left in a left-to-right
/// paragraph, and an RLE embedding puts Hebrew and the digits after it
/// at the embedding's level.
#[test]
fn explicit_bidi_codes_in_a_gdi_line_take_the_full_algorithm() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let line = line_on(&ctx, a, "x\u{202E}abc\u{202C}y", false);
    let letters: Vec<usize> = line.owners.iter().copied().filter(|&o| (2..=4).contains(&o)).collect();
    assert_eq!(letters, [4, 3, 2], "the override reverses abc");
    assert_eq!(line.owners.first(), Some(&0));
    assert_eq!(line.owners.last(), Some(&6));
    // Without the override: in logical order.
    let plain = line_on(&ctx, a, "x\u{200F}abc", false);
    let letters: Vec<usize> = plain.owners.iter().copied().filter(|&o| (2..=4).contains(&o)).collect();
    assert_eq!(letters, [2, 3, 4]);
}

/// GDI's lines with an opening bracket take the full algorithm too, with
/// rule N0 (#806): `itemize_with` at the paragraph's level has a
/// SCRIPT_CONTROL without fUseStandardBidi. In a right-to-left paragraph
/// "אב xy (abc) ג" keeps ')' with "abc" (level 2), so the Latin run is
/// drawn whole, ')' right after 'c'; without N0 it would sit at level 1,
/// left of "xy".
#[test]
fn a_gdi_lines_brackets_are_paired_by_rule_n0() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let text = "\u{5d0}\u{5d1} xy (abc) \u{5d2}";
    let items = itemize_with(&w(text), &Controls::at_level(1));
    let at = |pos: usize| items.iter().rev().find(|it| it.pos <= pos).unwrap().analysis.level();
    assert_eq!(at(10), 2, "')' takes the Latin run's level");
    let line = line_on(&ctx, a, text, true);
    let index = |owner: usize| line.owners.iter().position(|&o| o == owner).unwrap();
    assert_eq!(index(10), index(9) + 1, "')' right after 'c': {:?}", line.owners);
    assert!(index(3) < index(10));
    assert_eq!(line.owners.first(), Some(&12));
}

/// A RECT at 0x980.
fn rect(memory: &mut Sparse, r: [i32; 4]) {
    for (i, v) in r.iter().enumerate() {
        let _ = memory.write_u32(0x980 + i as u32 * 4, *v as u32);
    }
}

const DT_RIGHT: u32 = 0x2;
const DT_SINGLELINE: u32 = 0x20;
const DT_NOCLIP: u32 = 0x100;
const DT_RTLREADING: u32 = 0x20000;

/// DrawTextW with DT_RTLREADING (#809) lays its line out in a right to
/// left paragraph, as TextOutW does after SetTextAlign(TA_RTLREADING):
/// "ab שלום" with the Hebrew first from the left. Without it the line is
/// ordered otherwise. DT_RIGHT still puts the line's end at the
/// rectangle's right: the reading order does not change the alignment.
#[test]
fn drawtextw_rtlreading_draws_a_right_to_left_paragraph() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "ab שלום");
    rect(&mut memory, [4, 8, 300, 40]);
    user(&ctx, &mut memory, "DrawTextW", &[a, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_RTLREADING]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[b, lpk::TA_RTLREADING]);
    gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 8, 0x1000, len]);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(inked(&pa));
    assert_eq!(pa, pixels(&ctx, &mut memory, b), "DrawTextW(DT_RTLREADING) draws as TextOutW with TA_RTLREADING");
    let c = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    user(&ctx, &mut memory, "DrawTextW", &[c, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP]);
    assert_ne!(pixels(&ctx, &mut memory, c), pa, "left to right it is ordered otherwise");
    // DT_RIGHT: the ink ends at the rectangle's right.
    let d = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    user(&ctx, &mut memory, "DrawTextW", &[d, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_RTLREADING | DT_RIGHT]);
    let (left, right) = ink_span(&pixels(&ctx, &mut memory, d));
    assert!(right <= 300 && right >= 296, "{right}");
    assert!(left > 100, "{left}");
}

/// The same on a bitmap face's DC (the System font): DrawTextW with
/// DT_RTLREADING draws as ExtTextOutW with ETO_RTLREADING, and
/// TextOutW with TA_RTLREADING alike.
#[test]
fn drawtextw_rtlreading_on_a_bitmap_face() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    let dcs: Vec<u32> = (0..4).map(|_| dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap()).collect();
    for &dc in &dcs {
        gdi(&ctx, &mut memory, "SelectObject", &[dc, system]);
    }
    let len = put(&mut memory, 0x1000, "ab שלום");
    rect(&mut memory, [4, 8, 300, 40]);
    user(&ctx, &mut memory, "DrawTextW", &[dcs[0], 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_RTLREADING]);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[dcs[1], 4, 8, ETO_RTLREADING, 0, 0x1000, len, 0]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[dcs[2], lpk::TA_RTLREADING]);
    gdi(&ctx, &mut memory, "TextOutW", &[dcs[2], 4, 8, 0x1000, len]);
    gdi(&ctx, &mut memory, "TextOutW", &[dcs[3], 4, 8, 0x1000, len]);
    let pa = pixels(&ctx, &mut memory, dcs[0]);
    assert!(inked(&pa));
    assert_eq!(pa, pixels(&ctx, &mut memory, dcs[1]));
    assert_eq!(pa, pixels(&ctx, &mut memory, dcs[2]));
    assert_ne!(pa, pixels(&ctx, &mut memory, dcs[3]));
}

/// GCP_RESULTSW at 0x3000 (32-bit): lpOutString 0x3100, lpOrder 0x3200,
/// lpDx 0x3300, lpCaretPos 0x3400, lpClass 0x3500, lpGlyphs 0x3600,
/// nGlyphs `room`. GetCharacterPlacementW of the text at 0x1000.
fn character_placement(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32, room: u32) -> u32 {
    let fields = [36, 0x3100, 0x3200, 0x3300, 0x3400, 0x3500, 0x3600, room, 0];
    for (i, v) in fields.iter().enumerate() {
        let _ = memory.write_u32(0x3000 + i as u32 * 4, *v);
    }
    gdi(ctx, memory, "GetCharacterPlacementW", &[hdc, 0x1000, len, 0, 0x3000, flags])
}

fn u32s(memory: &mut Sparse, at: u32, n: usize) -> Vec<u32> {
    (0..n as u32).map(|i| memory.read_u32(at + i * 4).unwrap()).collect()
}

fn i32s(memory: &mut Sparse, at: u32, n: usize) -> Vec<i32> {
    u32s(memory, at, n).into_iter().map(|v| v as i32).collect()
}

fn u16s(memory: &mut Sparse, at: u32, n: usize) -> Vec<u16> {
    let bytes = memory.read_bytes(at, n * 2).unwrap();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

const GCP_REORDER: u32 = 0x2;
const GCP_GLYPHSHAPE: u32 = 0x10;
const GCP_LIGATE: u32 = 0x20;

/// GetCharacterPlacementW with GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE
/// of salam in Tahoma (#809): the shaped line's three glyphs from the
/// left (meem, lam-alef, seen.init) with their advances, lpOrder the
/// glyph of each character (lam and alef the ligature), the characters
/// reversed in lpOutString, each caret its character's right edge,
/// every class Arabic; the width TextOutW's. Without the glyph flags: a
/// glyph per character, in display order.
#[test]
fn getcharacterplacementw_reorders_and_shapes_arabic() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "سلام");
    let line = line_on(&ctx, a, "سلام", false);
    let value = character_placement(&ctx, &mut memory, a, len, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 16);
    assert_eq!((value & 0xFFFF) as i32, line.width());
    assert_eq!((value & 0xFFFF) as i32, extent(&ctx, &mut memory, a, len));
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 3, "nGlyphs");
    assert_eq!(memory.read_u32(0x3000 + 32).unwrap(), 4, "nMaxFit");
    assert_eq!(u16s(&mut memory, 0x3600, 3), [449, 848, 775]);
    assert_eq!(i32s(&mut memory, 0x3300, 3), line.advances);
    assert_eq!(u32s(&mut memory, 0x3200, 4), [2, 1, 1, 0]);
    assert_eq!(u16s(&mut memory, 0x3100, 4), w("مالس"));
    let carets = i32s(&mut memory, 0x3400, 4);
    assert_eq!(carets[0], line.width(), "seen's right edge is the line's");
    assert_eq!(carets[3], line.advances[0], "meem's right edge");
    assert!(carets[1] > carets[2] && carets[2] > carets[3], "{carets:?}");
    assert_eq!(memory.read_bytes(0x3500, 4).unwrap(), [2, 2, 2, 2]);
    // GCP_REORDER alone: four glyphs, each character's own.
    character_placement(&ctx, &mut memory, a, len, GCP_REORDER, 16);
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 4);
    assert_eq!(u32s(&mut memory, 0x3200, 4), [3, 2, 1, 0]);
    let (font, attrs) = ttfont::dc_font(&ctx, a).unwrap();
    let linked = ttfont::link_on_dc(&ctx, &attrs, &font, &w("سلام"));
    let nominal: Vec<u16> = w("مالس").iter().map(|&u| linked.fonts[0].glyph(u32::from(u))).collect();
    assert_eq!(u16s(&mut memory, 0x3600, 4), nominal);
    let mut widths = line.widths.clone();
    widths.reverse();
    assert_eq!(i32s(&mut memory, 0x3300, 4), widths);
}

/// Latin before Hebrew in a left-to-right paragraph: "ab" keeps its
/// place, the Hebrew is reversed after it; classes Latin, neutral (the
/// space) and Hebrew. With the DC's TA_RTLREADING the Hebrew comes
/// first.
#[test]
fn getcharacterplacementw_orders_mixed_text_by_the_paragraph() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "ab שלום");
    character_placement(&ctx, &mut memory, a, len, GCP_REORDER, 16);
    assert_eq!(u16s(&mut memory, 0x3100, 7), w("ab םולש"));
    assert_eq!(u32s(&mut memory, 0x3200, 7), [0, 1, 2, 6, 5, 4, 3]);
    assert_eq!(memory.read_bytes(0x3500, 7).unwrap(), [1, 1, 3, 2, 2, 2, 2]);
    let carets = i32s(&mut memory, 0x3400, 7);
    assert_eq!(carets[0], 0);
    assert!(carets[3] > carets[6], "shin's caret right of final mem's: {carets:?}");
    gdi(&ctx, &mut memory, "SetTextAlign", &[a, lpk::TA_RTLREADING]);
    character_placement(&ctx, &mut memory, a, len, GCP_REORDER, 16);
    assert_eq!(u16s(&mut memory, 0x3100, 7), w("םולש ab"));
    // nGlyphs as the arrays' room: no more written.
    let _ = memory.write_u32(0x3200 + 8, 0xDEAD);
    character_placement(&ctx, &mut memory, a, len, GCP_REORDER, 2);
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 2);
    assert_eq!(memory.read_u32(0x3200 + 8).unwrap(), 0xDEAD);
}

/// ExtTextOutW with ETO_PDY on a shaped line (#809): pairs of (width, 0)
/// draw as lpDx of the widths alone; a rise lifts the glyphs after it.
#[test]
fn exttextoutw_pdy_shapes_the_line() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "سلام");
    let line = line_on(&ctx, a, "سلام", false);
    for (i, &w) in line.widths.iter().enumerate() {
        let _ = memory.write_u32(0x1100 + i as u32 * 8, w as u32);
        let _ = memory.write_u32(0x1104 + i as u32 * 8, 0);
        let _ = memory.write_u32(0x1200 + i as u32 * 4, w as u32);
    }
    gdi(&ctx, &mut memory, "ExtTextOutW", &[a, 4, 8, ttfont::ETO_PDY, 0, 0x1000, len, 0x1100]);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[b, 4, 8, 0, 0, 0x1000, len, 0x1200]);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(inked(&pa));
    assert_eq!(pa, pixels(&ctx, &mut memory, b), "ETO_PDY pairs draw the shaped line");
    // Unshaped it would be other pixels.
    let c = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    gdi(&ctx, &mut memory, "ExtTextOutW", &[c, 4, 8, ETO_IGNORELANGUAGE, 0, 0x1000, len, 0x1200]);
    assert_ne!(pixels(&ctx, &mut memory, c), pa);
    // Meem's rise (the last character, the first glyph from the left)
    // lifts the glyphs right of it.
    let _ = memory.write_u32(0x1104 + 3 * 8, 6);
    let d = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    gdi(&ctx, &mut memory, "ExtTextOutW", &[d, 4, 8, ttfont::ETO_PDY, 0, 0x1000, len, 0x1100]);
    let pd = pixels(&ctx, &mut memory, d);
    let top = |p: &[u32], from: u32| (0..H).find(|&y| (from..W).any(|x| p[(y * W + x) as usize] != 0xFFFFFF)).unwrap();
    let right = 4 + line.advances[0] as u32 + 2;
    assert!(top(&pd, right) < top(&pa, right), "lifted");
}

/// ScriptStringOut of Arabic on a raster font's DC (#810): shaped in the
/// System font's TrueType fallback, as TextOutW draws it on that DC —
/// the same pixels and width, "ab" and ".txt" the face's own.
#[test]
fn scriptstringout_of_arabic_on_a_raster_dc_is_shaped() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    for text in ["سلام", "ab سلام.txt", "שלום x"] {
        let (a, b) = pair(&ctx, &mut memory, "Tahoma", 24).unwrap();
        gdi(&ctx, &mut memory, "SelectObject", &[a, system]);
        gdi(&ctx, &mut memory, "SelectObject", &[b, system]);
        let len = put(&mut memory, 0x1000, text);
        let width = script_string_out(&ctx, &mut memory, a, len);
        gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 8, 0x1000, len]);
        let pa = pixels(&ctx, &mut memory, a);
        assert!(inked(&pa));
        assert_eq!(pa, pixels(&ctx, &mut memory, b), "{text}: ScriptStringOut draws as TextOutW");
        assert_eq!(width, extent(&ctx, &mut memory, b, len), "{text}");
        // Unshaped (the letters one by one) it would be other pixels.
        let c = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
        gdi(&ctx, &mut memory, "SelectObject", &[c, system]);
        gdi(&ctx, &mut memory, "ExtTextOutW", &[c, 4, 8, ETO_IGNORELANGUAGE, 0, 0x1000, len, 0]);
        if text.starts_with('س') {
            assert_ne!(pixels(&ctx, &mut memory, c), pa, "{text}");
        }
    }
}

/// The raster glyphs as pieces: a character the face has its byte, a
/// TrueType glyph (`outline`) of the fonts after the face's links, a
/// blank one nothing.
#[test]
fn raster_glyphs_become_pieces() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    gdi(&ctx, &mut memory, "SelectObject", &[a, system]);
    let font = gdi::mixed::fallback_linked(&ctx, a, &w("\u{633}")).unwrap().fonts.remove(0);
    let glyphs = [LinkedGlyph { font: 0, glyph: 0, visible: true }, LinkedGlyph { font: 0, glyph: 775, visible: true }, LinkedGlyph { font: 0, glyph: 3, visible: false }];
    let laid = RasterLine { fonts: core::slice::from_ref(&font), outline: true, glyphs: &glyphs, codes: &[u32::from(b'a'), 0, 0], advances: &[7, 9, 4], offsets: &[(0, 0), (1, 2), (0, 0)] };
    let (mixed, _) = raster_mixed(&ctx, a, &laid).unwrap();
    assert_eq!(mixed.pieces[0], gdi::mixed::Piece::Bitmap(b'a'));
    assert_eq!(mixed.pieces[1], gdi::mixed::Piece::Outline { font: 0, glyph: 775 });
    assert_eq!(mixed.pieces[2], gdi::mixed::Piece::Nothing);
    assert_eq!(mixed.advances, [7, 9, 4]);
    assert_eq!(mixed.shaped.as_ref().unwrap().0[1], (1, 2));
    let plain = RasterLine { outline: false, ..laid };
    assert_eq!(raster_mixed(&ctx, a, &plain).unwrap().0.pieces[1], gdi::mixed::Piece::Nothing);
}

/// `character_placement` with nMaxExtent `max` and preset classes
/// (lpClass at 0x3500) `classes`.
fn placement_with(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, max: i32, flags: u32, classes: &[u8]) -> u32 {
    let fields = [36, 0x3100, 0x3200, 0x3300, 0x3400, 0x3500, 0x3600, 32, 0];
    for (i, v) in fields.iter().enumerate() {
        let _ = memory.write_u32(0x3000 + i as u32 * 4, *v);
    }
    let _ = memory.write_bytes(0x3500, &[0; 32]);
    let _ = memory.write_bytes(0x3500, classes);
    gdi(ctx, memory, "GetCharacterPlacementW", &[hdc, 0x1000, len, max as u32, 0x3000, flags])
}

const GCP_DIACRITIC: u32 = 0x100;
const GCP_JUSTIFY: u32 = 0x1_0000;
const GCP_CLASSIN: u32 = 0x8_0000;
const GCP_MAXEXTENT: u32 = 0x10_0000;

/// GCP_CLASSIN (#819): "ab" given GCPCLASS_HEBREW makes "ab של" right
/// to left throughout, and the preset classes stay in lpClass; lpClass[0]'s
/// GCPCLASS_PREBOUNDRTL binds the leading "! " to the Hebrew after it.
/// The USP guest compares both with ScriptStringAnalyse's pbInClass.
#[test]
fn getcharacterplacementw_takes_preset_classes() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "ab של");
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER | GCP_CLASSIN, &[2, 2]);
    assert_eq!(u32s(&mut memory, 0x3200, 5), [4, 3, 2, 1, 0]);
    assert_eq!(memory.read_bytes(0x3500, 5).unwrap(), [2, 2, 3, 2, 2]);
    // Without GCP_CLASSIN the classes are not read.
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER, &[2, 2]);
    assert_eq!(u32s(&mut memory, 0x3200, 5), [0, 1, 2, 4, 3]);
    let len = put(&mut memory, 0x1000, "! של");
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER | GCP_CLASSIN, &[0x40]);
    assert_eq!(u32s(&mut memory, 0x3200, 4), [3, 2, 1, 0]);
    assert_eq!(memory.read_bytes(0x3500, 1).unwrap(), [0x40], "kept as given");
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER | GCP_CLASSIN, &[]);
    assert_eq!(u32s(&mut memory, 0x3200, 4), [0, 1, 3, 2]);
    // Latin alone with Hebrew classes is reordered too.
    let len = put(&mut memory, 0x1000, "abc");
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER | GCP_CLASSIN, &[2, 2, 2]);
    assert_eq!(u32s(&mut memory, 0x3200, 3), [2, 1, 0]);
    assert_eq!(u16s(&mut memory, 0x3100, 3), w("cba"));
}

/// GCP_GLYPHSHAPE without GCP_REORDER (#819): salam already in display
/// order (meem, alef, lam, seen) is shaped as salam reordered is — meem,
/// lam-alef, seen.init — the string itself in lpOutString, lpOrder each
/// character's glyph.
#[test]
fn getcharacterplacementw_shapes_display_order_text() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "مالس");
    let value = placement_with(&ctx, &mut memory, a, len, 0, GCP_GLYPHSHAPE, &[]);
    let line = line_on(&ctx, a, "سلام", false);
    assert_eq!((value & 0xFFFF) as i32, line.width());
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 3);
    assert_eq!(u16s(&mut memory, 0x3600, 3), [449, 848, 775]);
    assert_eq!(i32s(&mut memory, 0x3300, 3), line.advances);
    assert_eq!(u16s(&mut memory, 0x3100, 4), w("مالس"));
    assert_eq!(u32s(&mut memory, 0x3200, 4), [0, 1, 1, 2]);
    // Without the glyph flags: each character where it is.
    placement_with(&ctx, &mut memory, a, len, 0, 0, &[]);
    assert_eq!(u32s(&mut memory, 0x3200, 4), [0, 1, 2, 3]);
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 4);
}

/// GCP_JUSTIFY with GCP_MAXEXTENT (#819): "שלום עולם " widened to 21
/// past its width without the trailing space, which is dropped (nMaxFit
/// 9); the space takes the extra width. Latin "ab cd ef " too.
#[test]
fn getcharacterplacementw_justifies() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    for (text, n, gaps) in [("שלום עולם ", 9, &[4][..]), ("ab cd ef ", 8, &[2, 5][..])] {
        let len = put(&mut memory, 0x1000, text);
        let width = extent(&ctx, &mut memory, a, n);
        let value = placement_with(&ctx, &mut memory, a, len, width + 21, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT, &[]);
        assert_eq!((value & 0xFFFF) as i32, width + 21, "{text}");
        assert_eq!(memory.read_u32(0x3000 + 32).unwrap(), n as u32, "{text}: nMaxFit");
        let dx = i32s(&mut memory, 0x3300, n as usize);
        assert_eq!(dx.iter().sum::<i32>(), width + 21, "{text}");
        // The spaces (display positions `gaps`) took it all.
        let plain = placement_with(&ctx, &mut memory, a, n, 0, GCP_REORDER, &[]);
        assert_eq!(plain & 0xFFFF, width as u32);
        let before = i32s(&mut memory, 0x3300, n as usize);
        let grown: Vec<usize> = (0..n as usize).filter(|&i| dx[i] != before[i]).collect();
        assert_eq!(grown, gaps, "{text}: {dx:?} {before:?}");
    }
    // All spaces: an error.
    let len = put(&mut memory, 0x1000, "   ");
    assert_eq!(placement_with(&ctx, &mut memory, a, len, 100, GCP_JUSTIFY | GCP_MAXEXTENT, &[]), 0);
}

/// GCP_DIACRITIC (#819): shin with a dagesh, lamed — without it the
/// dagesh is a zero-width character (its share of shin's cluster goes
/// to shin); with it the two share the cluster.
#[test]
fn getcharacterplacementw_diacritics() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "\u{5e9}\u{5bc}\u{5dc}");
    let width = placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER, &[]) & 0xFFFF;
    let order = u32s(&mut memory, 0x3200, 3);
    let dx = i32s(&mut memory, 0x3300, 3);
    assert_eq!(dx[order[1] as usize], 0, "{dx:?}");
    assert_eq!(dx.iter().sum::<i32>(), width as i32);
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER | GCP_DIACRITIC, &[]);
    let with = i32s(&mut memory, 0x3300, 3);
    assert!(with[order[1] as usize] > 0, "{with:?}");
    assert_eq!(with[order[0] as usize] + with[order[1] as usize], dx[order[0] as usize]);
}

/// The columns of row `y` where two pictures differ: the first and last.
fn differing(a: &[u32], b: &[u32], y: u32) -> Option<(u32, u32)> {
    let xs: Vec<u32> = (0..W).filter(|&x| a[(y * W + x) as usize] != b[(y * W + x) as usize]).collect();
    Some((*xs.first()?, *xs.last()?))
}

/// DrawTextW's prefix underline in a shaped line (#820): "&שלום" draws
/// "שלום" right to left, shin (the prefixed character) the rightmost
/// glyph, and the underline goes under shin — with and without
/// DT_RTLREADING, in Tahoma and on the System font (shaped in its
/// TrueType fallback). Nothing else differs from DT_NOPREFIX's line.
#[test]
fn drawtextw_underlines_the_prefixed_characters_glyph() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Tahoma", 24) else { return };
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    const DT_NOPREFIX: u32 = 0x800;
    for (bitmap, rtl) in [(false, 0), (false, DT_RTLREADING), (true, 0)] {
        let (a, b) = if bitmap {
            let (c, d) = pair(&ctx, &mut memory, "Tahoma", 24).unwrap();
            gdi(&ctx, &mut memory, "SelectObject", &[c, system]);
            gdi(&ctx, &mut memory, "SelectObject", &[d, system]);
            (c, d)
        } else {
            let (c, d) = pair(&ctx, &mut memory, "Tahoma", 24).unwrap();
            let _ = (a, b);
            (c, d)
        };
        let len = put(&mut memory, 0x1000, "שלום");
        let width = extent(&ctx, &mut memory, b, len);
        let shin = extent(&ctx, &mut memory, b, 1);
        // TEXTMETRIC's ascent.
        gdi(&ctx, &mut memory, "GetTextMetricsW", &[b, 0xA00]);
        let ascent = memory.read_u32(0xA04).unwrap();
        rect(&mut memory, [4, 8, 300, 40]);
        user(&ctx, &mut memory, "DrawTextW", &[b, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX | rtl]);
        let len = put(&mut memory, 0x1000, "&שלום");
        user(&ctx, &mut memory, "DrawTextW", &[a, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | rtl]);
        let (pa, pb) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
        let row = 8 + ascent + 1;
        let span = differing(&pa, &pb, row).expect("underlined");
        assert_eq!(span, ((4 + width - shin) as u32, (4 + width - 1) as u32), "bitmap {bitmap} rtl {rtl:#x}: under shin");
        for y in (0..H).filter(|&y| y != row) {
            assert_eq!(differing(&pa, &pb, y), None, "row {y}");
        }
    }
}

/// ExtTextOutW(ETO_PDY) of Hebrew on the System font (#820): the
/// shaped line's clusters take the pairs' x's and rise by their y's —
/// final mem's rise (the leftmost glyph) lifts what is right of it.
#[test]
fn exttextoutw_pdy_rises_on_a_bitmap_face() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Tahoma", 24) else { return };
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    gdi(&ctx, &mut memory, "SelectObject", &[a, system]);
    gdi(&ctx, &mut memory, "SelectObject", &[b, system]);
    let len = put(&mut memory, 0x1000, "שלום");
    gdi(&ctx, &mut memory, "GetTextExtentExPointW", &[b, 0x1000, len, 0, 0, 0x1300, 0x900]);
    let ext = i32s(&mut memory, 0x1300, 4);
    for i in 0..4 {
        let width = ext[i] - if i > 0 { ext[i - 1] } else { 0 };
        let _ = memory.write_u32(0x1100 + i as u32 * 8, width as u32);
        let _ = memory.write_u32(0x1104 + i as u32 * 8, if i == 3 { 5 } else { 0 });
    }
    gdi(&ctx, &mut memory, "ExtTextOutW", &[a, 4, 12, ttfont::ETO_PDY, 0, 0x1000, len, 0x1100]);
    gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 12, 0x1000, len]);
    let (pa, pb) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
    let top = |p: &[u32], x0: u32, x1: u32| (0..H).find(|&y| (x0..x1).any(|x| p[(y * W + x) as usize] != 0xFFFFFF)).unwrap();
    let mem = (ext[3] - ext[2]) as u32;
    let right = (4 + mem + 1, 4 + ext[3] as u32);
    assert_eq!(top(&pa, right.0, right.1) + 5, top(&pb, right.0, right.1), "lifted 5");
    assert_eq!(top(&pa, 4, 4 + mem - 1), top(&pb, 4, 4 + mem - 1), "final mem where it was");
}
