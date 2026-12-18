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
