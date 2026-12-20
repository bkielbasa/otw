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

/// GetPixel of each pixel, row by row (read at once, #937).
fn pixels(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<u32> {
    crate::win32::gdi::pixels(ctx, memory, hdc, W as i32, H as i32)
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
    let line = line_on(&ctx, a, "x\u{301}", false);
    assert_eq!(line.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [91, 690]);
    assert_eq!(line.advances[1], 0);
    assert_ne!(line.offsets[1], (0, 0));
    // The cluster's advance shared by its two characters.
    assert_eq!(line.widths.iter().sum::<i32>(), line.advances[0]);
    let len = put(&mut memory, 0x1000, "x\u{301}");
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
const DT_NOPREFIX: u32 = 0x800;

/// The bidi controls in GDI's text (#816), measured on Windows (runs
/// 50312675457 and 50315332375; Tahoma, DejaVu Sans and the System font
/// alike): the Arabic letter mark U+061C, the marks U+200E and U+200F,
/// the embeddings and overrides U+202A to U+202E and the deprecated
/// format characters U+206A to U+206F take no room and draw nothing,
/// whether the font has a glyph for them or not; the isolates U+2066 to
/// U+2069 are ordinary characters there, drawn (a font's glyph, or the
/// missing glyph's box) with their width.
#[test]
fn textoutw_draws_nothing_for_a_bidi_control_but_draws_an_isolate() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    let extent = |ctx: &ApiContext, memory: &mut Sparse, dc: u32, len: u32| {
        gdi(ctx, memory, "GetTextExtentPoint32W", &[dc, 0x1000, len, 0x900]);
        memory.read_u32(0x900).unwrap_or(0)
    };
    for raster in [false, true] {
        let Some((a, b)) = pair(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
        if raster {
            gdi(&ctx, &mut memory, "SelectObject", &[a, system]);
            gdi(&ctx, &mut memory, "SelectObject", &[b, system]);
        }
        // (The face's own text by the A functions: the bitmap face's.)
        let _ = memory.write_bytes(0x1000, b"ab");
        gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[a, 0x1000, 2, 0x900]);
        let ab = memory.read_u32(0x900).unwrap_or(0);
        // "DejaVu Sans: a ALM LRM LRE PDF b draws as ab, width 29 (ab
        // 29)" and "System: ... width 16 (ab 16)" on Windows (the USP
        // guest, run 50410055111; 30 in OTW before #888).
        assert_eq!(ab, if raster { 16 } else { 29 }, "raster: {raster}");
        gdi(&ctx, &mut memory, "TextOutA", &[a, 4, 8, 0x1000, 2]);
        let plain = pixels(&ctx, &mut memory, a);
        assert!(inked(&plain));
        for code in [0x061Cu32, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C, 0x202D, 0x202E, 0x206A, 0x206F] {
            let text = format!("a{}b", char::from_u32(code).unwrap());
            let len = put(&mut memory, 0x1000, &text);
            assert_eq!(extent(&ctx, &mut memory, b, len), ab, "U+{code:04X} has no width (raster: {raster})");
            gdi(&ctx, &mut memory, "PatBlt", &[b, 0, 0, W, H, 0x00FF_0062]);
            gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 8, 0x1000, len]);
            assert!(plain == pixels(&ctx, &mut memory, b), "U+{code:04X} draws nothing (raster: {raster})");
        }
        for code in 0x2066u32..=0x2069 {
            let text = format!("a{}b", char::from_u32(code).unwrap());
            let len = put(&mut memory, 0x1000, &text);
            assert!(extent(&ctx, &mut memory, b, len) > ab, "U+{code:04X} has a width (raster: {raster})");
            gdi(&ctx, &mut memory, "PatBlt", &[b, 0, 0, W, H, 0x00FF_0062]);
            gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 8, 0x1000, len]);
            assert!(plain != pixels(&ctx, &mut memory, b), "U+{code:04X} is drawn (raster: {raster})");
        }
    }
}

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

/// A right-to-left paragraph of Latin text alone (#817), measured on
/// Windows (run 50315332375; Tahoma, DejaVu Sans and the System font
/// alike, and ExtTextOutW's ETO_RTLREADING, the DC's TA_RTLREADING and
/// DrawTextW's DT_RTLREADING alike): "abc." is drawn ".abc", "12." is
/// ".12", ".abc" is "abc."; "abc", "abc. def" and "(abc)" (the brackets
/// change places and are mirrored) are drawn as they are.
#[test]
fn a_right_to_left_paragraph_orders_latin_text_too() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    for raster in [false, true] {
        for (text, drawn) in [("abc.", ".abc"), ("12.", ".12"), (".abc", "abc."), ("abc", "abc"), ("abc. def", "abc. def"), ("(abc)", "(abc)")] {
            // (Letters alone on a bitmap face stay with the face's own
            // path, `ttfont::bitmap_goes_wide`: not this test's.)
            if raster && text == "abc" {
                continue;
            }
            let Some(dcs) = (0..4).map(|_| dc_with(&ctx, &mut memory, "DejaVu Sans", 24)).collect::<Option<Vec<u32>>>() else { return };
            if raster {
                for &dc in &dcs {
                    gdi(&ctx, &mut memory, "SelectObject", &[dc, system]);
                }
            }
            let len = put(&mut memory, 0x1000, text);
            // (What it is drawn as, by TextOutA: the bitmap face's own.)
            let _ = memory.write_bytes(0x1100, drawn.as_bytes());
            rect(&mut memory, [4, 8, 300, 40]);
            gdi(&ctx, &mut memory, "TextOutA", &[dcs[0], 4, 8, 0x1100, drawn.len() as u32]);
            gdi(&ctx, &mut memory, "ExtTextOutW", &[dcs[1], 4, 8, ETO_RTLREADING, 0, 0x1000, len, 0]);
            gdi(&ctx, &mut memory, "SetTextAlign", &[dcs[2], lpk::TA_RTLREADING]);
            gdi(&ctx, &mut memory, "TextOutW", &[dcs[2], 4, 8, 0x1000, len]);
            user(&ctx, &mut memory, "DrawTextW", &[dcs[3], 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX | DT_RTLREADING]);
            let want = pixels(&ctx, &mut memory, dcs[0]);
            assert!(inked(&want));
            for (k, what) in ["ETO_RTLREADING", "TA_RTLREADING", "DT_RTLREADING"].iter().enumerate() {
                assert!(want == pixels(&ctx, &mut memory, dcs[k + 1]), "{what} of {text:?} is drawn {drawn:?} (raster: {raster})");
            }
            for &dc in &dcs {
                gdi(&ctx, &mut memory, "DeleteDC", &[dc]);
            }
        }
    }
}

/// #843 with #817: plain text's paragraph is right to left when exactly
/// one of "the DC is mirrored" (SetLayout's LAYOUT_RTL) and
/// "right-to-left reading" holds. On a mirrored DC the text is ordered
/// once without the flag ("Hi:" is drawn ":Hi") and not at all with
/// ETO_RTLREADING, TA_RTLREADING or DT_RTLREADING, where the language
/// pack's right-to-left paragraph (#817) must not order what
/// `gdi::rtlrun` left alone. Windows Server 2022 and 2025 (the MIRROR
/// guest's runs 50324295889 and 50333635996), Arial and the System font
/// alike. What a string is drawn as is ExtTextOutW's
/// ETO_IGNORELANGUAGE on the same mirrored DC (the characters as they
/// come); DrawText's line, a pixel from TextOut's there (#828), is
/// compared with DrawText's: ":Hi" without the flag reads "Hi:".
#[test]
fn rtl_reading_on_a_mirrored_dc_turns_plain_text_back_and_orders_it_once() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    for raster in [false, true] {
        let Some(dcs) = (0..8).map(|_| dc_with(&ctx, &mut memory, "DejaVu Sans", 24)).collect::<Option<Vec<u32>>>() else { return };
        for &dc in &dcs {
            if raster {
                gdi(&ctx, &mut memory, "SelectObject", &[dc, system]);
            }
            gdi(&ctx, &mut memory, "SetLayout", &[dc, 1]);
        }
        let len = put(&mut memory, 0x1000, "Hi:");
        put(&mut memory, 0x1100, ":Hi");
        rect(&mut memory, [4, 8, 300, 40]);
        // As they come: "Hi:" and ":Hi".
        gdi(&ctx, &mut memory, "ExtTextOutW", &[dcs[0], 4, 8, ETO_IGNORELANGUAGE, 0, 0x1000, len, 0]);
        gdi(&ctx, &mut memory, "ExtTextOutW", &[dcs[1], 4, 8, ETO_IGNORELANGUAGE, 0, 0x1100, len, 0]);
        let (logical, turned) = (pixels(&ctx, &mut memory, dcs[0]), pixels(&ctx, &mut memory, dcs[1]));
        assert!(inked(&logical) && logical != turned);
        // Without the flag: a right-to-left paragraph.
        gdi(&ctx, &mut memory, "ExtTextOutW", &[dcs[2], 4, 8, 0, 0, 0x1000, len, 0]);
        let drawn = pixels(&ctx, &mut memory, dcs[2]);
        assert!(turned == drawn, "ExtTextOutW of \"Hi:\" on a mirrored DC is drawn \":Hi\" (raster: {raster})");
        // With it: left to right again.
        gdi(&ctx, &mut memory, "ExtTextOutW", &[dcs[3], 4, 8, ETO_RTLREADING, 0, 0x1000, len, 0]);
        assert!(logical == pixels(&ctx, &mut memory, dcs[3]), "ETO_RTLREADING on a mirrored DC: \"Hi:\" as it is (raster: {raster})");
        gdi(&ctx, &mut memory, "SetTextAlign", &[dcs[4], lpk::TA_RTLREADING]);
        gdi(&ctx, &mut memory, "ExtTextOutW", &[dcs[4], 4, 8, 0, 0, 0x1000, len, 0]);
        assert!(logical == pixels(&ctx, &mut memory, dcs[4]), "TA_RTLREADING on a mirrored DC: \"Hi:\" as it is (raster: {raster})");
        // DrawText: "Hi:" with DT_RTLREADING is ":Hi" without, and the
        // other way round. (A bitmap face's own text is DrawTextA's:
        // DrawTextW is passed on to it.)
        const FORMAT: u32 = DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX;
        let _ = memory.write_bytes(0x1200, b"Hi:");
        let _ = memory.write_bytes(0x1300, b":Hi");
        let (name, as_it_is, turned_round) = if raster { ("DrawTextA", 0x1200, 0x1300) } else { ("DrawTextW", 0x1000, 0x1100) };
        user(&ctx, &mut memory, name, &[dcs[5], as_it_is, len, 0x980, FORMAT | DT_RTLREADING]);
        user(&ctx, &mut memory, name, &[dcs[6], turned_round, len, 0x980, FORMAT]);
        user(&ctx, &mut memory, name, &[dcs[7], as_it_is, len, 0x980, FORMAT]);
        let read = pixels(&ctx, &mut memory, dcs[5]);
        assert!(inked(&read));
        assert!(read == pixels(&ctx, &mut memory, dcs[6]), "DT_RTLREADING on a mirrored DC: \"Hi:\" as it is (raster: {raster})");
        assert!(read != pixels(&ctx, &mut memory, dcs[7]), "{name} of \"Hi:\" on a mirrored DC is drawn \":Hi\" (raster: {raster})");
        // And which is which: the inked columns of DrawText's lines are
        // ExtTextOutW's (the line itself a pixel aside, #828).
        let columns = |p: &[u32]| {
            let inked: Vec<usize> = (0..W).map(|x| (0..H).filter(|&y| p[(y * W + x) as usize] != 0xFFFFFF).count()).collect();
            let first = inked.iter().position(|&n| n != 0).unwrap_or(0);
            let last = inked.iter().rposition(|&n| n != 0).unwrap_or(0);
            inked[first..=last].to_vec()
        };
        assert_eq!(columns(&read), columns(&logical), "DT_RTLREADING on a mirrored DC: left to right (raster: {raster})");
        assert_eq!(columns(&pixels(&ctx, &mut memory, dcs[7])), columns(&turned), "{name} on a mirrored DC: a right-to-left paragraph (raster: {raster})");
        for &dc in &dcs {
            gdi(&ctx, &mut memory, "DeleteDC", &[dc]);
        }
    }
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

/// GetCharacterPlacementW of salam in Tahoma (#809), as Windows fills
/// GCP_RESULTS (#833, run 50312675457: glyphs 993 1020 947, lpDx
/// 14 17 24, order 2 1 1 0, carets 54 30 30 13, classes 2, with
/// GCP_REORDER alone as with GCP_GLYPHSHAPE | GCP_LIGATE; nGlyphs 3 with
/// the glyph flags, 4 without): the shaped line's three glyphs from the
/// left (meem, lam-alef, seen.init) with their advances, lpOrder the
/// glyph of each character, the characters reversed in lpOutString,
/// each caret its glyph's right edge less one; the width TextOutW's.
#[test]
fn getcharacterplacementw_reorders_and_shapes_arabic() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "سلام");
    let line = line_on(&ctx, a, "سلام", false);
    for (flags, count) in [(GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 3), (GCP_REORDER, 4), (GCP_REORDER | GCP_LIGATE, 3), (GCP_REORDER | 0x100, 4)] {
        let value = character_placement(&ctx, &mut memory, a, len, flags, 16);
        assert_eq!((value & 0xFFFF) as i32, line.width());
        assert_eq!((value & 0xFFFF) as i32, extent(&ctx, &mut memory, a, len));
        assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), count, "nGlyphs with {flags:#x}");
        assert_eq!(memory.read_u32(0x3000 + 32).unwrap(), 4, "nMaxFit");
        assert_eq!(u16s(&mut memory, 0x3600, 3), [449, 848, 775]);
        assert_eq!(i32s(&mut memory, 0x3300, 3), line.advances);
        assert_eq!(u32s(&mut memory, 0x3200, 4), [2, 1, 1, 0]);
        assert_eq!(u16s(&mut memory, 0x3100, 4), w("مالس"));
        let (meem, ligature) = (line.advances[0], line.advances[1]);
        assert_eq!(i32s(&mut memory, 0x3400, 4), [line.width() - 1, meem + ligature - 1, meem + ligature - 1, meem - 1]);
        assert_eq!(memory.read_bytes(0x3500, 4).unwrap(), [2, 2, 2, 2]);
    }
}

/// Latin before Hebrew in a left-to-right paragraph: "ab" keeps its
/// place, the Hebrew is reversed after it; classes Latin (the space
/// too) and Hebrew. With the DC's TA_RTLREADING the Hebrew comes
/// first.
#[test]
fn getcharacterplacementw_orders_mixed_text_by_the_paragraph() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "ab שלום");
    character_placement(&ctx, &mut memory, a, len, GCP_REORDER, 16);
    assert_eq!(u16s(&mut memory, 0x3100, 7), w("ab םולש"));
    assert_eq!(u32s(&mut memory, 0x3200, 7), [0, 1, 2, 6, 5, 4, 3]);
    // Windows' classes (#833, run 50315332375, "ab shalom" in DejaVu
    // Sans): 1 1 1 2 2 2 2, the space Latin like the letters before it.
    assert_eq!(memory.read_bytes(0x3500, 7).unwrap(), [1, 1, 1, 2, 2, 2, 2]);
    let carets = i32s(&mut memory, 0x3400, 7);
    let dx = i32s(&mut memory, 0x3300, 7);
    assert_eq!(carets[..3], [0, dx[0], dx[0] + dx[1]]);
    // Shin, the rightmost glyph: the line's right edge less one.
    assert_eq!(carets[3], dx.iter().sum::<i32>() - 1);
    assert_eq!(carets[6], dx[..4].iter().sum::<i32>() - 1, "final mem's right edge less one");
    gdi(&ctx, &mut memory, "SetTextAlign", &[a, lpk::TA_RTLREADING]);
    character_placement(&ctx, &mut memory, a, len, GCP_REORDER, 16);
    assert_eq!(u16s(&mut memory, 0x3100, 7), w("םולש ab"));
    // nGlyphs as the arrays' room: no more written.
    let _ = memory.write_u32(0x3200 + 8, 0xDEAD);
    character_placement(&ctx, &mut memory, a, len, GCP_REORDER, 2);
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 2);
    assert_eq!(memory.read_u32(0x3200 + 8).unwrap(), 0xDEAD);
}

/// ExtTextOutW with ETO_PDY draws the characters as they come, as
/// ETO_IGNORELANGUAGE does. Windows (#820, #829, run 50315332375, salam
/// in Tahoma and in the System font): ETO_PDY pairs of (width, 0) are
/// pixel for pixel ExtTextOutW(ETO_IGNORELANGUAGE) with lpDx of the
/// widths, and not what lpDx alone draws (shaped and reordered); a rise
/// lifts the characters after it.
#[test]
fn exttextoutw_pdy_draws_the_characters_unshaped() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some((a, b)) = pair(&ctx, &mut memory, "Tahoma", 24) else { return };
    let len = put(&mut memory, 0x1000, "سلام");
    for i in 0..4u32 {
        let _ = memory.write_u32(0x1100 + i * 8, 20);
        let _ = memory.write_u32(0x1104 + i * 8, 0);
        let _ = memory.write_u32(0x1200 + i * 4, 20);
    }
    gdi(&ctx, &mut memory, "ExtTextOutW", &[a, 4, 8, ttfont::ETO_PDY, 0, 0x1000, len, 0x1100]);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[b, 4, 8, ETO_IGNORELANGUAGE, 0, 0x1000, len, 0x1200]);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(inked(&pa));
    assert_eq!(pa, pixels(&ctx, &mut memory, b), "ETO_PDY draws as ETO_IGNORELANGUAGE");
    // Shaped (lpDx alone) it is other pixels.
    let c = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    gdi(&ctx, &mut memory, "ExtTextOutW", &[c, 4, 8, 0, 0, 0x1000, len, 0x1200]);
    assert_ne!(pixels(&ctx, &mut memory, c), pa);
    assert_eq!(lpk::direction(ttfont::ETO_PDY, 0), None);
    assert_eq!(lpk::direction(ttfont::ETO_PDY | lpk::ETO_RTLREADING, lpk::TA_RTLREADING), None);
    // Seen's rise (the first character, the leftmost here) lifts the
    // characters right of it.
    let _ = memory.write_u32(0x1104, 6);
    let d = dc_with(&ctx, &mut memory, "Tahoma", 24).unwrap();
    gdi(&ctx, &mut memory, "ExtTextOutW", &[d, 4, 8, ttfont::ETO_PDY, 0, 0x1000, len, 0x1100]);
    let pd = pixels(&ctx, &mut memory, d);
    let top = |p: &[u32], from: u32| (0..H).find(|&y| (from..W).any(|x| p[(y * W + x) as usize] != 0xFFFFFF)).unwrap();
    assert_eq!(top(&pd, 4 + 22) + 6, top(&pa, 4 + 22), "lifted");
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
    assert_eq!(memory.read_bytes(0x3500, 5).unwrap(), [2, 2, 2, 2, 2]);
    // Without GCP_CLASSIN the classes are not read.
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER, &[2, 2]);
    assert_eq!(u32s(&mut memory, 0x3200, 5), [0, 1, 2, 4, 3]);
    let len = put(&mut memory, 0x1000, "! של");
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER | GCP_CLASSIN, &[0x40]);
    assert_eq!(u32s(&mut memory, 0x3200, 4), [3, 2, 1, 0]);
    assert_eq!(memory.read_bytes(0x3500, 4).unwrap(), [2, 2, 2, 2], "the bound is not a class: Windows writes the characters' (run 50315332375)");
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
    // The carets are left edges and every class 1 (Windows, #833, run
    // 50312675457: order 0 1 1 2, carets 0 14 14 31, classes 1 1 1 1).
    assert_eq!(i32s(&mut memory, 0x3400, 4), [0, line.advances[0], line.advances[0], line.advances[0] + line.advances[1]]);
    assert_eq!(memory.read_bytes(0x3500, 4).unwrap(), [1, 1, 1, 1]);
    // Without the glyph flags the same arrays; nGlyphs the length.
    placement_with(&ctx, &mut memory, a, len, 0, 0, &[]);
    assert_eq!(u32s(&mut memory, 0x3200, 4), [0, 1, 1, 2]);
    assert_eq!(u16s(&mut memory, 0x3600, 3), [449, 848, 775]);
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 4);
}

/// GCP_JUSTIFY with GCP_MAXEXTENT (#819), as Windows widens (#833, runs
/// 50312675457 and 50315332375): the space that ends the string is kept
/// (nMaxFit counts it) and not widened; "ab cd ef " gives the extra to
/// its two other spaces; "שלום עולם ", whose space is a character like
/// its letters, to every glyph but that last space (the rightmost glyph
/// is shin, the last one from the left the space).
#[test]
fn getcharacterplacementw_justifies() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
    for (text, gaps) in [("שלום עולם ", &[0, 1, 2, 3, 4, 5, 6, 7, 8][..]), ("ab cd ef ", &[2, 5][..])] {
        let len = put(&mut memory, 0x1000, text);
        let n = len as usize;
        let width = extent(&ctx, &mut memory, a, len);
        let value = placement_with(&ctx, &mut memory, a, len, width + 21, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT, &[]);
        assert_eq!((value & 0xFFFF) as i32, width + 21, "{text}");
        assert_eq!(memory.read_u32(0x3000 + 32).unwrap(), len, "{text}: nMaxFit");
        let dx = i32s(&mut memory, 0x3300, n);
        assert_eq!(dx.iter().sum::<i32>(), width + 21, "{text}");
        let plain = placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER, &[]);
        assert_eq!(plain & 0xFFFF, width as u32);
        let before = i32s(&mut memory, 0x3300, n);
        let grown: Vec<usize> = (0..n).filter(|&i| dx[i] != before[i]).collect();
        assert_eq!(grown, gaps, "{text}: {dx:?} {before:?}");
    }
    // Arabic with no space is left as it is (Windows: salam alone,
    // GCP_JUSTIFY to 20 more: its width, 55).
    let len = put(&mut memory, 0x1000, "سلام");
    let width = extent(&ctx, &mut memory, a, len);
    let value = placement_with(&ctx, &mut memory, a, len, width + 20, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT, &[]);
    assert_eq!((value & 0xFFFF) as i32, width);
    // GCP_MAXEXTENT narrower than the text: the characters that fit,
    // justified to it ("abcdef" 5 narrower on Windows: nMaxFit 5, the
    // five widened to the extent).
    let len = put(&mut memory, 0x1000, "abcdef");
    let width = extent(&ctx, &mut memory, a, len);
    let five = extent(&ctx, &mut memory, a, 5);
    let value = placement_with(&ctx, &mut memory, a, len, width - 2, GCP_REORDER | GCP_JUSTIFY | GCP_MAXEXTENT, &[]);
    assert_eq!(memory.read_u32(0x3000 + 32).unwrap(), 5);
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 6, "nGlyphs stays the length");
    assert!(five < width - 2);
    assert_eq!((value & 0xFFFF) as i32, width - 2);
    assert_eq!(i32s(&mut memory, 0x3300, 5).iter().sum::<i32>(), width - 2);
}

/// GCP_DIACRITIC changes nothing (Windows, #833, run 50312675457, shin
/// with a dagesh and lamed in Tahoma and DejaVu Sans: the same order,
/// lpDx and carets with the flag as without; a mark's lpDx is its
/// glyph's advance).
#[test]
fn getcharacterplacementw_diacritics() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
    let len = put(&mut memory, 0x1000, "\u{5e9}\u{5bc}\u{5dc}");
    let line = line_on(&ctx, a, "\u{5e9}\u{5bc}\u{5dc}", false);
    let width = placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER, &[]) & 0xFFFF;
    let without = (u32s(&mut memory, 0x3200, 3), i32s(&mut memory, 0x3300, 3), i32s(&mut memory, 0x3400, 3));
    // Lamed, the dagesh (no advance), shin: Windows' order 2 2 0.
    assert_eq!(without.0, [2, 2, 0]);
    assert_eq!(without.1, line.advances);
    assert_eq!(without.1[1], 0);
    assert_eq!(without.1.iter().sum::<i32>(), width as i32);
    assert_eq!(without.2, [width as i32 - 1, width as i32 - 1, line.advances[0] - 1]);
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER | GCP_DIACRITIC, &[]);
    assert_eq!((u32s(&mut memory, 0x3200, 3), i32s(&mut memory, 0x3300, 3), i32s(&mut memory, 0x3400, 3)), without);
}

/// GetCharacterPlacementW of plain text is the shaper's too, and a
/// character the font lacks its blank glyph with no width (Windows,
/// #833, runs 50312675457 and 50315332375, DejaVu Sans: "office" with
/// GCP_GLYPHSHAPE | GCP_LIGATE is glyphs 82 5044 70 72, order
/// 0 1 1 1 2 3; "abc" with no flag 68 69 70, classes 1 1 1; "a", U+65E5,
/// "b" 68 3 69 with lpDx 14 0 15).
#[test]
fn getcharacterplacementw_of_plain_text_and_of_a_character_the_font_lacks() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(a) = dc_with(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
    let len = put(&mut memory, 0x1000, "office");
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, &[]);
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 4);
    assert_eq!(u16s(&mut memory, 0x3600, 4), [82, 5044, 70, 72]);
    assert_eq!(u32s(&mut memory, 0x3200, 6), [0, 1, 1, 1, 2, 3]);
    let dx = i32s(&mut memory, 0x3300, 4);
    assert_eq!(i32s(&mut memory, 0x3400, 6), [0, dx[0], dx[0], dx[0], dx[0] + dx[1], dx[0] + dx[1] + dx[2]]);
    let len = put(&mut memory, 0x1000, "abc");
    placement_with(&ctx, &mut memory, a, len, 0, 0, &[]);
    assert_eq!(u16s(&mut memory, 0x3600, 3), [68, 69, 70]);
    assert_eq!(memory.read_bytes(0x3500, 3).unwrap(), [1, 1, 1]);
    assert_eq!(memory.read_u32(0x3000 + 28).unwrap(), 3);
    let len = put(&mut memory, 0x1000, "a\u{65e5}b");
    let value = placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER, &[]);
    assert_eq!(u16s(&mut memory, 0x3600, 3), [68, 3, 69]);
    let dx = i32s(&mut memory, 0x3300, 3);
    assert_eq!(dx[1], 0);
    assert_eq!((value & 0xFFFF) as i32, dx[0] + dx[2]);
    assert_eq!(i32s(&mut memory, 0x3400, 3), [0, dx[0], dx[0]]);
    // "x" with an acute it has no precomposed form with: a glyph each.
    let len = put(&mut memory, 0x1000, "x\u{301}b");
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER, &[]);
    assert_eq!(u16s(&mut memory, 0x3600, 3), [91, 690, 69]);
    assert_eq!(u32s(&mut memory, 0x3200, 3), [0, 1, 2]);
    // "a" with one: the precomposed glyph, both characters on it.
    let len = put(&mut memory, 0x1000, "a\u{301}b");
    placement_with(&ctx, &mut memory, a, len, 0, GCP_REORDER, &[]);
    assert_eq!(u16s(&mut memory, 0x3600, 2), [163, 69]);
    assert_eq!(u32s(&mut memory, 0x3200, 3), [0, 0, 1]);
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
        // Shin's cell a pixel to the right, as Windows underlines a
        // right-to-left letter (run 50315332375: shin at 48..67 in
        // Tahoma is underlined 49..68).
        assert_eq!(span, ((4 + width - shin + 1) as u32, (4 + width) as u32), "bitmap {bitmap} rtl {rtl:#x}: under shin");
        for y in (0..H).filter(|&y| y != row) {
            assert_eq!(differing(&pa, &pb, y), None, "row {y}");
        }
    }
}

/// ExtTextOutW(ETO_PDY) on the System font (#820), as Windows draws it
/// (#829, run 50315332375): the characters as they come, as
/// ETO_IGNORELANGUAGE draws them with the same widths (salam, and here
/// Hebrew, is not shaped or reordered), and a rise of 5 after a
/// character draws the rest 5 higher ("abcd").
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
    for i in 0..4u32 {
        let _ = memory.write_u32(0x1100 + i * 8, 12);
        let _ = memory.write_u32(0x1104 + i * 8, 0);
        let _ = memory.write_u32(0x1200 + i * 4, 12);
    }
    gdi(&ctx, &mut memory, "ExtTextOutW", &[a, 4, 12, ttfont::ETO_PDY, 0, 0x1000, len, 0x1100]);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[b, 4, 12, ETO_IGNORELANGUAGE, 0, 0x1000, len, 0x1200]);
    let (pa, pb) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
    assert!(inked(&pa));
    assert_eq!(pa, pb, "ETO_PDY draws as ETO_IGNORELANGUAGE");
    // "abcd", a rise of 5 after "a".
    let (c, d) = pair(&ctx, &mut memory, "Tahoma", 24).unwrap();
    gdi(&ctx, &mut memory, "SelectObject", &[c, system]);
    gdi(&ctx, &mut memory, "SelectObject", &[d, system]);
    let len = put(&mut memory, 0x1000, "abcd");
    let _ = memory.write_u32(0x1104, 5);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[c, 4, 12, ttfont::ETO_PDY, 0, 0x1000, len, 0x1100]);
    gdi(&ctx, &mut memory, "ExtTextOutW", &[d, 4, 12, 0, 0, 0x1000, len, 0x1200]);
    let (pc, pd) = (pixels(&ctx, &mut memory, c), pixels(&ctx, &mut memory, d));
    let top = |p: &[u32], x0: u32, x1: u32| (0..H).find(|&y| (x0..x1).any(|x| p[(y * W + x) as usize] != 0xFFFFFF)).unwrap();
    assert_eq!(top(&pc, 4 + 12, 4 + 48) + 5, top(&pd, 4 + 12, 4 + 48), "the rest 5 higher");
    assert_eq!(top(&pc, 4, 4 + 11), top(&pd, 4, 4 + 11), "a where it was");
}

/// ScriptStringAnalyse(SSA_GLYPHS | SSA_FALLBACK | `flags`) of the text
/// at 0x1000: the analysis.
fn analysed(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32) -> u32 {
    let hr = usp(ctx, memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS | SSA_FALLBACK | flags, 0, 0, 0, 0, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    memory.read_u32(0x800).unwrap()
}

/// An analysis' width, logical widths and each character's leading and
/// trailing edge.
fn measures(ctx: &ApiContext, memory: &mut Sparse, ssa: u32, len: u32) -> (i32, Vec<i32>, Vec<(i32, i32)>) {
    let size = usp(ctx, memory, "ScriptString_pSize", &[ssa]);
    let width = memory.read_u32(size).unwrap() as i32;
    assert_eq!(usp(ctx, memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
    let widths = (0..len).map(|i| memory.read_u32(0xA00 + i * 4).unwrap() as i32).collect();
    let mut edge = |cp: u32, trailing: u32| {
        assert_eq!(usp(ctx, memory, "ScriptStringCPtoX", &[ssa, cp, trailing, 0x900]), S_OK);
        memory.read_u32(0x900).unwrap() as i32
    };
    let edges = (0..len).map(|cp| (edge(cp, 0), edge(cp, 1))).collect();
    (width, widths, edges)
}

/// DrawTextW with DT_CALCRECT: the width it gives the rectangle.
fn calc_width(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32) -> i32 {
    const DT_CALCRECT: u32 = 0x400;
    rect(memory, [4, 8, 300, 40]);
    user(ctx, memory, "DrawTextW", &[hdc, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_CALCRECT | flags]);
    memory.read_u32(0x988).unwrap() as i32 - 4
}

/// DrawTextW shapes every line of a TrueType font as Uniscribe does,
/// plain Latin text too (#853). Windows, run 50334625634, DejaVu Sans at
/// 24: DrawTextW of "File" (with DT_NOPREFIX or without) is not
/// TextOutW's pixels (ink 11..48 against 11..50) but
/// ScriptStringOut(SSA_GLYPHS | SSA_FALLBACK)'s, and DT_CALCRECT gives
/// 39 where GetTextExtentPoint32W gives 41: F is kerned to i. "office"
/// is drawn with the ffi ligature (TextOutW: three letters).
#[test]
fn drawtextw_of_latin_text_is_scriptstringouts_kerned_and_ligated() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    for text in ["File", "AV", "To", "office"] {
        let Some((a, b)) = pair(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
        let c = dc_with(&ctx, &mut memory, "DejaVu Sans", 24).unwrap();
        let len = put(&mut memory, 0x1000, text);
        let plain = extent(&ctx, &mut memory, a, len);
        rect(&mut memory, [4, 8, 300, 40]);
        user(&ctx, &mut memory, "DrawTextW", &[a, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX]);
        let shaped = script_string_out(&ctx, &mut memory, b, len);
        gdi(&ctx, &mut memory, "TextOutW", &[c, 4, 8, 0x1000, len]);
        let (pa, pb, pc) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b), pixels(&ctx, &mut memory, c));
        assert!(inked(&pa));
        assert_eq!(pa, pb, "{text}: DrawTextW draws ScriptStringOut's pixels");
        assert_ne!(pa, pc, "{text}: not TextOutW's");
        // Measured as it is drawn.
        assert_eq!(calc_width(&ctx, &mut memory, a, len, DT_NOPREFIX), shaped, "{text}: DT_CALCRECT");
        assert_eq!(calc_width(&ctx, &mut memory, a, len, 0), shaped, "{text}: DT_CALCRECT without DT_NOPREFIX");
        if text != "office" {
            assert!(shaped < plain, "{text}: kerned, {shaped} against GetTextExtentPoint32W's {plain}");
        }
    }
}

/// A hidden prefix is not there for the letters around it (#853): on
/// Windows (run 50334625634, DejaVu Sans) "F&ile" with SSA_HOTKEY is as
/// wide as "File" (39, F kerned to i across the '&': logical widths
/// 12 3 4 6 14) and DrawTextW of it is as wide; "T&o" is 25 as "To";
/// "o&ffice" keeps the ffi ligature, its 23 shared among the '&' and
/// the three letters (14 5 6 6 6 13 14). DrawTextW's pixels are
/// ScriptStringOut's with SSA_HOTKEY.
#[test]
fn a_hidden_prefix_does_not_part_kerned_letters_or_a_ligature() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    for (text, without) in [("F&ile", "File"), ("&File", "File"), ("T&o", "To"), ("A&V", "AV"), ("o&ffice", "office"), ("of&fice", "office"), ("off&ice", "office")] {
        let Some((a, b)) = pair(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
        let len = put(&mut memory, 0x1000, without);
        let ssa = analysed(&ctx, &mut memory, b, len, 0);
        let (width, plain, _) = measures(&ctx, &mut memory, ssa, len);
        let len = put(&mut memory, 0x1000, text);
        let ssa = analysed(&ctx, &mut memory, b, len, SSA_HOTKEY);
        let (hot, widths, edges) = measures(&ctx, &mut memory, ssa, len);
        assert_eq!(hot, width, "{text}: as wide as {without}");
        assert_eq!(calc_width(&ctx, &mut memory, a, len, 0), width, "{text}: DrawTextW's DT_CALCRECT");
        // The prefix is one more character of the cluster after it: the
        // widths of the cluster's characters without it add up to those
        // with it, each ending at floor((k + 1) W / n).
        let amp = text.find('&').unwrap();
        let cluster: Vec<usize> = match without {
            "office" => vec![1, 2, 3],
            _ => vec![amp],
        };
        let w: i32 = cluster.iter().map(|&i| plain[i]).sum();
        let n = cluster.len() as i32 + 1;
        let want: Vec<i32> = (0..n).map(|k| (k + 1) * w / n - k * w / n).collect();
        assert_eq!(widths[cluster[0]..cluster[0] + n as usize], want[..], "{text}: {widths:?}");
        // The underline: from the '&' to the end of the letter after it.
        let (from, to) = (edges[amp].0, edges[amp + 1].1);
        rect(&mut memory, [4, 8, 300, 40]);
        user(&ctx, &mut memory, "DrawTextW", &[a, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP]);
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
        let (pa, pb) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
        assert_eq!(pa, pb, "{text}: DrawTextW draws ScriptStringOut(SSA_HOTKEY)'s pixels");
        // Against the line without the prefix: the underline's row alone.
        let c = dc_with(&ctx, &mut memory, "DejaVu Sans", 24).unwrap();
        let len = put(&mut memory, 0x1000, without);
        user(&ctx, &mut memory, "DrawTextW", &[c, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX]);
        let pc = pixels(&ctx, &mut memory, c);
        gdi(&ctx, &mut memory, "GetTextMetricsW", &[a, 0xA00]);
        let row = 8 + memory.read_u32(0xA04).unwrap() + 1;
        assert_eq!(differing(&pa, &pc, row), Some(((4 + from) as u32, (4 + to - 1) as u32)), "{text}: the underline");
        for y in (0..H).filter(|&y| y != row) {
            assert_eq!(differing(&pa, &pc, y), None, "{text}: row {y}");
        }
    }
}

/// The underline inside a ligature and a marked cluster (#850). Windows,
/// run 50334625634, DejaVu Sans (salam: meem 15, lam-alef 14, seen 20):
/// "s&alam" underlines 10 pixels, 30..39 from x 10 — the '&' and lam of
/// the three characters in lam-alef's 14, a pixel to the right as for
/// every right-to-left letter; "seen lam &alef meem" 9 (26..34);
/// "&salam" seen's whole 20 (40..59); ScriptStringCPtoX has seen 49..29,
/// the '&' 29..24, lam 24..19, alef 19..15. Hebrew's clusters are whole:
/// "&shin dagesh lamed" and "shin &dagesh lamed" both underline shin's
/// 16 (23..38), every character of the cluster at 28..12.
#[test]
fn the_underline_inside_a_ligature_is_the_prefixs_and_the_letters_shares() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    // (text, the cluster's characters with the prefix, whether whole)
    for (text, cluster, whole) in [
        ("\u{633}&\u{644}\u{627}\u{645}", 1..4, false),
        ("\u{633}\u{644}&\u{627}\u{645}", 1..4, false),
        ("&\u{633}\u{644}\u{627}\u{645}", 0..2, false),
        ("&\u{5e9}\u{5bc}\u{5dc}", 0..3, true),
        ("\u{5e9}&\u{5bc}\u{5dc}", 0..3, true),
        ("&\u{628}\u{64e}\u{628}", 0..3, false),
        ("\u{628}&\u{64e}\u{628}", 0..3, false),
    ] {
        let Some((a, b)) = pair(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
        let len = put(&mut memory, 0x1000, text);
        let ssa = analysed(&ctx, &mut memory, b, len, SSA_HOTKEY);
        let (width, widths, edges) = measures(&ctx, &mut memory, ssa, len);
        let amp = text.chars().position(|c| c == '&').unwrap();
        // The cluster: its right edge, width and characters.
        let w: i32 = widths[cluster.clone()].iter().sum();
        let n = cluster.len() as i32;
        let right = edges[cluster.start].0.max(edges[cluster.start].1);
        let left = right - w;
        for (k, i) in cluster.clone().enumerate() {
            let k = k as i32;
            let want = if whole { (right, left) } else { (left + (n - k) * w / n, left + (n - k - 1) * w / n) };
            assert_eq!(edges[i], want, "{text}: character {i} of {edges:?}");
        }
        let (from, to) = (edges[amp + 1].1, edges[amp].0);
        // DrawTextW: ScriptStringOut's pixels, the underline a pixel to
        // the right of those edges.
        rect(&mut memory, [4, 8, 300, 40]);
        user(&ctx, &mut memory, "DrawTextW", &[a, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP]);
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
        let (pa, pb) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
        assert_eq!(pa, pb, "{text}: DrawTextW draws ScriptStringOut(SSA_HOTKEY)'s pixels");
        let c = dc_with(&ctx, &mut memory, "DejaVu Sans", 24).unwrap();
        let stripped: String = text.chars().filter(|&c| c != '&').collect();
        let len = put(&mut memory, 0x1000, &stripped);
        assert_eq!(extent(&ctx, &mut memory, c, len), width, "{text}: as wide as without the prefix");
        user(&ctx, &mut memory, "DrawTextW", &[c, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX]);
        let pc = pixels(&ctx, &mut memory, c);
        gdi(&ctx, &mut memory, "GetTextMetricsW", &[a, 0xA00]);
        let row = 8 + memory.read_u32(0xA04).unwrap() + 1;
        assert_eq!(differing(&pa, &pc, row), Some(((4 + from + 1) as u32, (4 + to) as u32)), "{text}: the underline");
        for y in (0..H).filter(|&y| y != row) {
            assert_eq!(differing(&pa, &pc, y), None, "{text}: row {y}");
        }
    }
}

/// ScriptShape's fZeroWidth and fDiacritic of a combining mark are the
/// font's GDEF's word (#850). Windows, runs 50315332375 and 50334625634:
/// in DejaVu Sans (GDEF class 3 for them) shin dagesh lamed is glyphs
/// 1331 1309 1344 with `zerowidth 0 1 0 diacritic 0 1 0`, beh fatha beh
/// 5258 1399 5259 the same, "x acute" 91 690 `0 1`; in Liberation Sans,
/// whose GDEF classes its acute (707) as a base, "x acute" is `0 0`.
/// The mark is drawn all the same.
#[test]
fn a_mark_is_zero_width_and_a_diacritic_by_the_fonts_gdef() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    for (face, text, glyphs, marks) in [
        ("DejaVu Sans", "\u{5e9}\u{5bc}\u{5dc}", vec![1331u16, 1309, 1344], vec![false, true, false]),
        ("DejaVu Sans", "\u{628}\u{64e}\u{628}", vec![5258, 1399, 5259], vec![false, true, false]),
        ("DejaVu Sans", "x\u{301}", vec![91, 690], vec![false, true]),
        ("Liberation Sans", "x\u{301}", vec![91, 707], vec![false, false]),
    ] {
        let Some((a, b)) = pair(&ctx, &mut memory, face, 24) else { continue };
        let len = put(&mut memory, 0x1000, text);
        // (pwcInChars, cInChars, cMaxItems, control, state, items, &count)
        assert_eq!(usp(&ctx, &mut memory, "ScriptItemize", &[0x1000, len, 8, 0, 0, 0x2000, 0x2100]), S_OK);
        assert_eq!(memory.read_u32(0x2100), Some(1), "{face} {text}: one item");
        // (hdc, psc, chars, cChars, cMaxGlyphs, psa, glyphs, clusters, visattrs, &count)
        let _ = memory.write_u32(0x2200, 0);
        assert_eq!(usp(&ctx, &mut memory, "ScriptShape", &[a, 0x2200, 0x1000, len, 16, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK);
        let n = memory.read_u32(0x2600).unwrap() as usize;
        assert_eq!(u16s(&mut memory, 0x2300, n), glyphs, "{face} {text}");
        let attrs = u16s(&mut memory, 0x2500, n);
        assert_eq!(attrs.iter().map(|a| a & 0x40 != 0).collect::<Vec<_>>(), marks, "{face} {text}: fZeroWidth");
        assert_eq!(attrs.iter().map(|a| a & 0x20 != 0).collect::<Vec<_>>(), marks, "{face} {text}: fDiacritic");
        // Drawn: the string with its mark is not the string without it.
        script_string_out(&ctx, &mut memory, a, len);
        let bare: String = text.chars().filter(|&c| !analyzer::is_mark(c as u32)).collect();
        let len = put(&mut memory, 0x1000, &bare);
        script_string_out(&ctx, &mut memory, b, len);
        assert_ne!(pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b), "{face} {text}: the mark is drawn");
    }
}

/// #866: a label a control draws with DrawText is Uniscribe's line,
/// kerned, and narrower than TextOut's; `gdi::draw_text_line` and its
/// widths are that line for the controls, and TabbedTextOutW and
/// GetTabbedTextExtentW are it too (Windows, LABELS guest, run
/// 50367668728: "AVATAR To office" in DejaVu Sans 16 is 128 wide by
/// DT_CALCRECT and both tabbed functions, 136 by GetTextExtentPoint32W;
/// TabbedTextOutW inks DrawTextW's 127 pixels, TextOutW 135).
#[test]
fn a_controls_draw_text_line_is_kerned_and_the_tabbed_functions_are_it() {
    use crate::win32::gdi as core_gdi;
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let text = "AVATAR To office";
    let units = w(text);
    let Some(hdc) = dc_with(&ctx, &mut memory, "DejaVu Sans", 16) else { return };
    let white = |ctx: &ApiContext, memory: &mut Sparse| {
        gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, W, H, 0x00FF_0062]);
    };
    let n = put(&mut memory, 0x1000, text);
    let extent = extent(&ctx, &mut memory, hdc, n);
    rect(&mut memory, [0, 0, 0, 0]);
    user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x1000, n, 0x980, 0x400 | DT_SINGLELINE | DT_NOPREFIX]); // DT_CALCRECT
    let calc = memory.read_u32(0x988).unwrap() as i32;
    assert!(calc < extent, "DT_CALCRECT {calc}, GetTextExtentPoint32W {extent}");
    let handle = ctx.shared.borrow().gdi.dcs[&hdc].attrs.font;
    assert_eq!(core_gdi::draw_text_line_width(&ctx, hdc, &units), calc);
    assert_eq!(core_gdi::font_draw_text_width(&ctx, handle, &units), Some(calc));
    assert_eq!(ttfont::wide_text_width(&ctx, hdc, &units), extent);
    assert_eq!(ttfont::font_text_width(&ctx, handle, &units), extent);
    assert_eq!(core_gdi::draw_text_line_width(&ctx, hdc, &[]), 0);
    // A check box's, a group box's and a message box's text is sized so.
    assert_eq!(crate::win32::controls::label_extent(&ctx, hdc, &units).0, calc);
    // The tabbed functions measure and draw DrawText's line.
    assert_eq!(user(&ctx, &mut memory, "GetTabbedTextExtentW", &[hdc, 0x1000, n, 0, 0]) & 0xFFFF, calc as u32);
    assert_eq!(user(&ctx, &mut memory, "TabbedTextOutW", &[hdc, 4, 8, 0x1000, n, 0, 0, 0]) & 0xFFFF, calc as u32);
    let tabbed = pixels(&ctx, &mut memory, hdc);
    // A control's line: DrawText's pixels; TextOut's end further right.
    white(&ctx, &mut memory);
    core_gdi::draw_text_line(&ctx, &mut memory, hdc, 4, 8, &units, 0, None);
    let line = pixels(&ctx, &mut memory, hdc);
    white(&ctx, &mut memory);
    rect(&mut memory, [4, 8, W as i32, H as i32]);
    user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x1000, n, 0x980, DT_SINGLELINE | DT_NOPREFIX]);
    let drawn = pixels(&ctx, &mut memory, hdc);
    white(&ctx, &mut memory);
    ttfont::draw_text_in(&ctx, &mut memory, hdc, 4, 8, &units, 0, None);
    let out = pixels(&ctx, &mut memory, hdc);
    assert!(line == drawn, "draw_text_line is DrawTextW's line");
    assert!(tabbed == drawn, "TabbedTextOutW's too");
    // And the A functions' (Windows, #890, run 50469340782: TabbedTextOutA
    // and GetTabbedTextExtentA return DT_CALCRECT's 128 and ink 127
    // pixels as the W ones, where TextOutA inks 135).
    let _ = memory.write_bytes(0x1100, text.as_bytes());
    assert_eq!(user(&ctx, &mut memory, "GetTabbedTextExtentA", &[hdc, 0x1100, n, 0, 0]) & 0xFFFF, calc as u32);
    white(&ctx, &mut memory);
    assert_eq!(user(&ctx, &mut memory, "TabbedTextOutA", &[hdc, 4, 8, 0x1100, n, 0, 0, 0]) & 0xFFFF, calc as u32);
    assert!(pixels(&ctx, &mut memory, hdc) == drawn, "TabbedTextOutA's too");
    assert_eq!(ink_span(&out).1 as i32 - ink_span(&line).1 as i32, extent - calc, "TextOut's line ends that much further");
    // Cut at a rectangle.
    white(&ctx, &mut memory);
    core_gdi::draw_text_line(&ctx, &mut memory, hdc, 4, 8, &units, 0, Some(crate::win32::gfx::Rect::new(0, 0, 40, H as i32)));
    let cut = pixels(&ctx, &mut memory, hdc);
    assert!(ink_span(&cut).1 < 40 && ink_span(&cut).0 == ink_span(&line).0);
    // In a colour of its own, the DC's colour and background mode as
    // they were.
    gdi(&ctx, &mut memory, "SetTextColor", &[hdc, 0x00FF00]);
    gdi(&ctx, &mut memory, "SetBkMode", &[hdc, 2]);
    white(&ctx, &mut memory);
    core_gdi::draw_text_line(&ctx, &mut memory, hdc, 4, 8, &units, 0, None);
    assert!(pixels(&ctx, &mut memory, hdc) == line, "black on a transparent background");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextColor", &[hdc]), 0x00FF00);
    assert_eq!(gdi(&ctx, &mut memory, "GetBkMode", &[hdc]), 2);
    // A bitmap face's line is TextOut's.
    let raster = dc_with(&ctx, &mut memory, "DejaVu Sans", 16).unwrap();
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]); // SYSTEM_FONT
    gdi(&ctx, &mut memory, "SelectObject", &[raster, system]);
    assert_eq!(core_gdi::draw_text_line_width(&ctx, raster, &units), ttfont::wide_text_width(&ctx, raster, &units));
    assert_eq!(core_gdi::font_draw_text_width(&ctx, system, &units), None);
    assert_eq!(crate::win32::controls::label_extent(&ctx, raster, &units).0, ttfont::wide_text_width(&ctx, raster, &units));
    assert!(!core_gdi::draw_text_line_as_set(&ctx, &mut memory, raster, 4, 8, &units, None));
}

/// What `MIXTEXT.EXE test` checked (mixtext.c until #1048; #708,
/// #719), with the same calls on a memory DC, as a 32- and a 64-bit
/// process: in the stock System font, "Segoe UI" (-16) and "MS Shell
/// Dlg" (-11) each of its four lines is as wide for
/// GetTextExtentPoint32W, GetTextExtentExPointW (its last sum; all of
/// it fits) and DrawTextW's DT_CALCRECT; GetCharacterPlacementW's lpDx
/// (in the process's GCP_RESULTS) adds up to the width it returns, which
/// is the extent, or less where the font lacks a character of the line
/// (those have no width there, #833, #852: the shaper's line, so the
/// test is here and not beside the core's `gdi::mixed` tests); and the tabbed line's
/// GetTabbedTextExtentW and TabbedTextOutW are its pieces' extents at
/// the tab stops 90 and 180, one line high.
#[test]
fn mixtext_lines_measure_alike_in_every_text_function() {
    if ["Segoe UI", "DejaVu Sans", "Droid Sans Fallback", "Noto Emoji"].iter().any(|f| crate::win32::fonts::db().family_index(f).is_none()) {
        return;
    }
    let call = |ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, dll, &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} handled")).value
    };
    let gdi = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| call(ctx, memory, "GDI32.dll", name, args);
    let wide = put;
    const TEXTS: [&str; 4] = ["Plain ASCII: Hello", "Żółw ąę 😀 漢字", "Żółw ąę.txt", "box \u{E123} here"];
    const PIECES: [&str; 3] = ["Żółw", "😀 漢字", "x"];
    const STOPS: [i32; 2] = [90, 180];
    for ptr_size in [4u32, 8] {
        // (Text and buffers above 64K: below it a W function takes a
        // pointer for an atom.)
        let (ctx, mut memory) = if ptr_size == 8 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
        let user = |memory: &mut Sparse, name: &str, args: &[u32]| call(&ctx, memory, "USER32.dll", name, args);
        let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[hdc, 64, 64]);
        gdi(&ctx, &mut memory, "SelectObject", &[hdc, bitmap]);
        let create = |memory: &mut Sparse, height: i32, name: &str| {
            wide(memory, 0x2_0200, &format!("{name}\0"));
            // FW_NORMAL, DEFAULT_CHARSET.
            gdi(&ctx, memory, "CreateFontW", &[height as u32, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, 0x2_0200])
        };
        let fonts = [
            ("System", gdi(&ctx, &mut memory, "GetStockObject", &[13])),
            ("Segoe UI", create(&mut memory, -16, "Segoe UI")),
            ("MS Shell Dlg", create(&mut memory, -11, "MS Shell Dlg")),
        ];
        for (font, handle) in fonts {
            assert_ne!(handle, 0, "{font}");
            gdi(&ctx, &mut memory, "SelectObject", &[hdc, handle]);
            let extent_of = |memory: &mut Sparse, text: &str| {
                let n = wide(memory, 0x2_0800, text);
                assert_eq!(gdi(&ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x2_0800, n, 0x2_0700]), 1);
                let size = i32s(memory, 0x2_0700, 2);
                (size[0], size[1])
            };
            for (index, text) in TEXTS.iter().enumerate() {
                let what = format!("{ptr_size}: {font} line {index}");
                let (extent, _) = extent_of(&mut memory, text);
                assert!(extent > 0, "{what}");
                let n = wide(&mut memory, 0x2_0600, text);
                // GetTextExtentExPointW with room for all of it.
                assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentExPointW", &[hdc, 0x2_0600, n, 100_000, 0x2_0780, 0x2_1000, 0x2_0700]), 1, "{what}");
                assert_eq!(i32s(&mut memory, 0x2_0780, 1), [n as i32], "{what}: all of it fits");
                assert_eq!(i32s(&mut memory, 0x2_1000, n as usize)[n as usize - 1], extent, "{what}: GetTextExtentExPointW's last sum");
                // GetCharacterPlacementW: lpDx and nGlyphs where the
                // process's GCP_RESULTS has them.
                let results = 0x2_0900;
                let wide_pointers = ptr_size == 8;
                let size = crate::win32::misc::GCP_RESULTS.size(wide_pointers);
                let mut gcp = vec![0u8; size as usize];
                gcp[0..4].copy_from_slice(&(size as u32).to_le_bytes());
                let (dx_at, count_at) = if wide_pointers { (24, 56) } else { (12, 28) };
                gcp[dx_at..dx_at + 4].copy_from_slice(&0x2_2000u32.to_le_bytes());
                gcp[count_at..count_at + 4].copy_from_slice(&n.to_le_bytes());
                let _ = memory.write_bytes(results, &gcp);
                let _ = memory.write_bytes(0x2_2000, &vec![0u8; n as usize * 4]);
                let placed = gdi(&ctx, &mut memory, "GetCharacterPlacementW", &[hdc, 0x2_0600, n, 0, results, 0]);
                let (gcp_width, gcp_sum) = ((placed & 0xFFFF) as i32, i32s(&mut memory, 0x2_2000, n as usize).iter().sum::<i32>());
                assert_eq!(gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[hdc, 0x2_0600, n, 0x2_3000, 1]), n, "{what}");
                let linked = memory.read_bytes(0x2_3000, n as usize * 2).unwrap().chunks_exact(2).any(|c| c == [0xFF, 0xFF]);
                assert_eq!(gcp_sum, gcp_width, "{what}: lpDx adds up to the width returned");
                if linked {
                    assert!(gcp_width < extent, "{what}: what the font lacks has no width in GetCharacterPlacementW: {gcp_width} of {extent}");
                } else {
                    assert_eq!(gcp_width, extent, "{what}: GetCharacterPlacementW");
                }
                // The lines the fonts lack something of, and those they
                // have whole.
                match index {
                    0 => assert!(!linked, "{what}"),
                    1 | 3 => assert!(linked, "{what}"),
                    _ => {}
                }
                // DrawTextW(DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX).
                let rect: Vec<u8> = [0i32, 0, 1000, 100].iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = memory.write_bytes(0x2_0980, &rect);
                user(&mut memory, "DrawTextW", &[hdc, 0x2_0600, n, 0x2_0980, 0xC20]);
                let rect = i32s(&mut memory, 0x2_0980, 4);
                assert_eq!(rect[2] - rect[0], extent, "{what}: DT_CALCRECT");
            }
            // The tabbed line: each piece after a tab at the first stop
            // past the end of the one before.
            let what = format!("{ptr_size}: {font} tabbed");
            let mut want = 0;
            for (i, piece) in PIECES.iter().enumerate() {
                if i > 0 {
                    want = if want < STOPS[0] { STOPS[0] } else { STOPS[1] };
                }
                want += extent_of(&mut memory, piece).0;
            }
            let (_, height) = extent_of(&mut memory, "X");
            let n = wide(&mut memory, 0x2_0600, &PIECES.join("\t"));
            let _ = memory.write_bytes(0x2_0780, &[STOPS[0].to_le_bytes(), STOPS[1].to_le_bytes()].concat());
            let extent = user(&mut memory, "GetTabbedTextExtentW", &[hdc, 0x2_0600, n, 2, 0x2_0780]);
            assert_eq!(((extent & 0xFFFF) as i32, (extent >> 16) as i32), (want, height), "{what}: GetTabbedTextExtentW");
            assert_eq!(user(&mut memory, "TabbedTextOutW", &[hdc, 0, 0, 0x2_0600, n, 2, 0x2_0780, 0]), extent, "{what}: TabbedTextOutW");
        }
    }
}

/// What DWBIDI.EXE drew (dwbidi.c until #1048; #808, #813): a line
/// put in display order by AnalyzeBidi's resolved levels (rule L2: from
/// the highest level down to the lowest odd one every run at that level
/// or above reversed, brackets at odd levels mirrored, the format
/// characters left out) and drawn as it stands
/// (ExtTextOutW(ETO_IGNORELANGUAGE)) is, pixel for pixel, GDI's
/// ExtTextOutW of the logical text (ETO_RTLREADING for a right-to-left
/// paragraph), which goes through Uniscribe's itemizer. In DejaVu Sans
/// at 20 pixels, for the guest's lines without Arabic (GDI shapes it) or
/// isolates (Uniscribe has them); "abc !" right to left is not among
/// them (the guest left it out too).
#[test]
fn analyze_bidis_order_draws_as_gdi_draws_the_logical_text() {
    const LINES: [(&str, &str, bool); 10] = [
        ("Hebrew ! RLM ltr", "\u{5d0}\u{5d1}\u{5d2}!\u{200f}", false),
        ("Hebrew ! ltr", "\u{5d0}\u{5d1}\u{5d2}!", false),
        ("abc ! LRM rtl", "abc!\u{200e}", true),
        ("a RLE b c PDF d ltr", "a\u{202b}b c\u{202c}d", false),
        ("x RLO abc PDF y ltr", "x\u{202e}abc\u{202c}y", false),
        ("Hebrew LRE Hebrew 1 PDF rtl", "\u{5d0}\u{202a}\u{5d1} 1\u{202c}", true),
        ("LRE a b PDF ltr", "\u{202a}ab\u{202c}", false),
        ("a RLE PDF b rtl", "a\u{202b}\u{202c}b", true),
        ("a (b Hebrew) Hebrew ltr", "a (b \u{5d0}) \u{5d1}", false),
        // (Not UAX #9's "AB(CD[&ef]!)gh": Uniscribe has the inner pair
        // left to right there, DirectWrite right to left; #920.)
        ("Hebrew (Hebrew) abc ltr", "\u{5d0} (\u{5d1}) abc", false),
    ];
    fn visual(text: &[u16], levels: &[u8]) -> Vec<u16> {
        let mut order: Vec<usize> = (0..text.len()).collect();
        let high = levels.iter().copied().max().unwrap_or(0);
        let low_odd = levels.iter().copied().filter(|l| l & 1 == 1).min().unwrap_or(255);
        let mut level = high;
        while level >= low_odd && level > 0 {
            let mut i = 0;
            while i < order.len() {
                if levels[order[i]] < level {
                    i += 1;
                    continue;
                }
                let mut j = i;
                while j < order.len() && levels[order[j]] >= level {
                    j += 1;
                }
                order[i..j].reverse();
                i = j;
            }
            level -= 1;
        }
        let is_format = |c: u16| matches!(c, 0x200e | 0x200f | 0x061c | 0x202a..=0x202e | 0x2066..=0x2069);
        let mirrored = |c: u16| match c as u8 as char {
            _ if c > 0x7f => c,
            '(' => u16::from(b')'),
            ')' => u16::from(b'('),
            '[' => u16::from(b']'),
            ']' => u16::from(b'['),
            _ => c,
        };
        order.iter().filter(|&&i| !is_format(text[i])).map(|&i| if levels[i] & 1 == 1 { mirrored(text[i]) } else { text[i] }).collect()
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    for (name, text, rtl) in LINES {
        let Some((a, b)) = pair(&ctx, &mut memory, "DejaVu Sans", 20) else { return };
        let units = w(text);
        let levels = analyzer::bidi_resolve(&units, rtl, false).levels;
        let shown = visual(&units, &levels);
        let _ = memory.write_bytes(0x1000, &shown.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
        gdi(&ctx, &mut memory, "ExtTextOutW", &[a, 4, 8, ETO_IGNORELANGUAGE, 0, 0x1000, shown.len() as u32, 0]);
        let len = put(&mut memory, 0x1000, text);
        gdi(&ctx, &mut memory, "ExtTextOutW", &[b, 4, 8, if rtl { ETO_RTLREADING } else { 0 }, 0, 0x1000, len, 0]);
        let pa = pixels(&ctx, &mut memory, a);
        assert!(inked(&pa), "{name}");
        assert!(pa == pixels(&ctx, &mut memory, b), "{name}: AnalyzeBidi's order {shown:04x?} does not draw as ExtTextOutW of the logical text");
    }
}

// ── The USP guest (scripts/guests/usp10.c, #718 and the issues after
// it): what USP.EXE and USP32.EXE checked in the headless runner and on
// Windows (scripts/windows-oracle/guests.py: runs 50343763129 and
// 50375896949 pass every check), with the guest's own strings and
// tables, through the calls a program makes. The tests above and in
// `tests`, `state_tests` and `opentype_tests` hold the rest of it. ──

/// The guest's four lines: Polish, Japanese, emoji, and all three.
const USP_LINES: [&str; 4] = ["Zażółć gęślą jaźń", "日本語のテキスト", "Emoji \u{1F600}\u{1F44D} ok", "Żółw 漢字 \u{1F600}"];

fn string_cp_to_x(ctx: &ApiContext, memory: &mut Sparse, ssa: u32, cp: u32, trailing: u32) -> i32 {
    assert_eq!(usp(ctx, memory, "ScriptStringCPtoX", &[ssa, cp, trailing, 0x900]), S_OK);
    memory.read_u32(0x900).unwrap() as i32
}

/// ScriptStringXtoCP: (character, trailing).
fn string_x_to_cp(ctx: &ApiContext, memory: &mut Sparse, ssa: u32, x: i32) -> (i32, i32) {
    assert_eq!(usp(ctx, memory, "ScriptStringXtoCP", &[ssa, x as u32, 0x900, 0x904]), S_OK);
    (memory.read_u32(0x900).unwrap() as i32, memory.read_u32(0x904).unwrap() as i32)
}

/// The guest's `string_line`: each line through
/// ScriptStringAnalyse(SSA_GLYPHS | SSA_FALLBACK) in Segoe UI at 20
/// pixels. pcOutChars is the length; CPtoX grows left to right and the
/// last trailing edge is the width; XtoCP before the start is (-1, 1)
/// and at the width (length, 0); the logical widths add up to the
/// width; a line all in the font is as wide as GetTextExtentPoint32W
/// has it; and ScriptStringOut draws TextOutW's pixels (in OTW every
/// line's, the fallback fonts being GDI's linked ones).
#[test]
fn usp_guest_lines_measure_and_draw_through_scriptstring() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    for (i, text) in USP_LINES.iter().enumerate() {
        let Some((a, b)) = pair(&ctx, &mut memory, "Segoe UI", 20) else { return };
        if crate::win32::fonts::db().family_index("Droid Sans Fallback").is_none() || crate::win32::fonts::db().family_index("Noto Emoji").is_none() {
            return;
        }
        let len = put(&mut memory, 0x1000, text);
        let hr = usp(&ctx, &mut memory, "ScriptStringAnalyse", &[a, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS | SSA_FALLBACK, 0, 0, 0, 0, 0, 0, 0x800]);
        assert_eq!(hr, S_OK, "line {i}");
        let ssa = memory.read_u32(0x800).unwrap();
        assert_ne!(ssa, 0, "line {i}");
        let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
        let width = memory.read_u32(size).unwrap() as i32;
        let out = usp(&ctx, &mut memory, "ScriptString_pcOutChars", &[ssa]);
        assert_eq!(memory.read_u32(out), Some(len), "line {i}: pcOutChars");
        // Whether the font has every character (no fallback fonts).
        assert_eq!(gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[b, 0x1000, len, 0x4000, 1]), len);
        let own = u16s(&mut memory, 0x4000, len as usize).iter().zip(w(text)).all(|(&g, u)| g != 0xFFFF && !(0xD800..0xE000).contains(&u));
        assert_eq!(own, i == 0, "line {i}: the Polish line alone is all in the font");
        if own {
            assert_eq!(width, extent(&ctx, &mut memory, b, len), "line {i}: width is GetTextExtentPoint32W's");
        }
        let mut last = -1;
        for cp in 0..len {
            let (lead, trail) = (string_cp_to_x(&ctx, &mut memory, ssa, cp, 0), string_cp_to_x(&ctx, &mut memory, ssa, cp, 1));
            assert!(lead >= last && trail >= lead, "line {i}: CPtoX grows left to right: {cp} at {lead}-{trail} after {last}");
            last = lead;
            if cp == len - 1 {
                assert_eq!(trail, width, "line {i}: last trailing edge is the width");
            }
        }
        assert_eq!(string_x_to_cp(&ctx, &mut memory, ssa, -1), (-1, 1), "line {i}: XtoCP before the start");
        assert_eq!(string_x_to_cp(&ctx, &mut memory, ssa, width), (len as i32, 0), "line {i}: XtoCP past the end");
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
        assert_eq!(i32s(&mut memory, 0xA00, len as usize).iter().sum::<i32>(), width, "line {i}: logical widths add up to the width");
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
        gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 8, 0x1000, len]);
        let pa = pixels(&ctx, &mut memory, a);
        assert!(inked(&pa), "line {i}");
        assert!(pa == pixels(&ctx, &mut memory, b), "line {i}: ScriptStringOut draws as TextOutW");
        let _ = memory.write_u32(0x800, ssa);
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]), S_OK, "line {i}");
    }
}

/// The guest's `chain_line`: each line through ScriptItemize,
/// ScriptShape, ScriptPlace and ScriptTextOut in the DC's font alone.
/// The item after the last is at the length; each run's advances add up
/// to its ABC, ScriptCPtoX of its end is its width and ScriptXtoCP at
/// its width (length, 0); the Polish line is as wide as
/// GetTextExtentPoint32W has it, without a default glyph, and drawn as
/// TextOutW draws it; Japanese without fallback has default glyphs;
/// ScriptCacheGetHeight is tmHeight, wgDefault 0, and ScriptFreeCache
/// clears the cache.
#[test]
fn usp_guest_lines_go_through_the_item_chain() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    for (i, text) in USP_LINES.iter().enumerate() {
        let Some((a, b)) = pair(&ctx, &mut memory, "Segoe UI", 20) else { return };
        let len = put(&mut memory, 0x1000, text);
        assert_eq!(usp(&ctx, &mut memory, "ScriptItemize", &[0x1000, len, 32, 0, 0, 0x2000, 0x2180]), S_OK, "line {i}");
        let count = memory.read_u32(0x2180).unwrap();
        assert_eq!(memory.read_u32(0x2000 + count * 8), Some(len), "line {i}: the item after the last");
        let _ = memory.write_u32(0x2200, 0);
        let (mut x, mut total, mut glyph_total, mut missing) = (4, 0, 0, 0);
        for k in 0..count {
            let start = memory.read_u32(0x2000 + k * 8).unwrap();
            let run = memory.read_u32(0x2008 + k * 8).unwrap() - start;
            let psa = 0x2004 + k * 8;
            let hr = usp(&ctx, &mut memory, "ScriptShape", &[a, 0x2200, 0x1000 + start * 2, run, 128, psa, 0x5000, 0x5200, 0x5400, 0x5600]);
            if hr != S_OK {
                continue;
            }
            let ng = memory.read_u32(0x5600).unwrap();
            missing += u16s(&mut memory, 0x5000, ng as usize).iter().filter(|&&g| g == 0).count();
            assert_eq!(usp(&ctx, &mut memory, "ScriptPlace", &[a, 0x2200, 0x5000, ng, 0x5400, psa, 0x5800, 0x5C00, 0x6000]), S_OK, "line {i} item {k}");
            let width: i32 = i32s(&mut memory, 0x5800, ng as usize).iter().sum();
            assert_eq!(i32s(&mut memory, 0x6000, 3).iter().sum::<i32>(), width, "line {i} item {k}: advances add up to the ABC");
            assert_eq!(usp(&ctx, &mut memory, "ScriptCPtoX", &[run - 1, 1, run, ng, 0x5200, 0x5400, 0x5800, psa, 0x900]), S_OK);
            assert_eq!(memory.read_u32(0x900).unwrap() as i32, width, "line {i} item {k}: ScriptCPtoX of the run's end");
            assert_eq!(usp(&ctx, &mut memory, "ScriptXtoCP", &[width as u32, run, ng, 0x5200, 0x5400, 0x5800, psa, 0x900, 0x904]), S_OK);
            assert_eq!((memory.read_u32(0x900), memory.read_u32(0x904)), (Some(run), Some(0)), "line {i} item {k}: ScriptXtoCP past the run");
            assert_eq!(usp(&ctx, &mut memory, "ScriptTextOut", &[a, 0x2200, x as u32, 8, 0, 0, psa, 0, 0, 0x5000, ng, 0x5800, 0, 0x5C00]), S_OK, "line {i} item {k}");
            x += width;
            total += width;
            glyph_total += ng;
        }
        assert!(glyph_total > 0, "line {i}: chain glyphs");
        if i == 0 {
            assert_eq!((total, missing), (extent(&ctx, &mut memory, b, len), 0), "Polish chain width is GetTextExtentPoint32W's");
            gdi(&ctx, &mut memory, "TextOutW", &[b, 4, 8, 0x1000, len]);
            let pa = pixels(&ctx, &mut memory, a);
            assert!(inked(&pa));
            assert!(pa == pixels(&ctx, &mut memory, b), "ScriptTextOut draws TextOutW's pixels");
        }
        if i == 1 {
            assert!(missing > 0, "Japanese without fallback: default glyphs");
        }
        gdi(&ctx, &mut memory, "GetTextMetricsW", &[a, 0xA00]);
        let height = memory.read_u32(0xA00).unwrap();
        assert_eq!(usp(&ctx, &mut memory, "ScriptCacheGetHeight", &[a, 0x2200, 0x900]), S_OK);
        assert_eq!(memory.read_u32(0x900), Some(height), "line {i}: ScriptCacheGetHeight");
        let _ = memory.write_u32(0x910, 16);
        assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontProperties", &[a, 0x2200, 0x910]), S_OK);
        assert_eq!(u16s(&mut memory, 0x916, 1), [0], "line {i}: wgDefault");
        assert_eq!(usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]), S_OK);
        assert_eq!(memory.read_u32(0x2200), Some(0), "line {i}: ScriptFreeCache");
    }
}

/// An item as the guest prints it (`items_of`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct GuestItem {
    pos: u32,
    level: u32,
    rtl: bool,
    layout_rtl: bool,
    overridden: bool,
    link_before: bool,
    link_after: bool,
    /// The SCRIPT_ANALYSIS, to shape with.
    analysis: u32,
}

/// ScriptItemize of `text` through the call, with a program's
/// SCRIPT_CONTROL and SCRIPT_STATE bit fields (None: both NULL).
fn guest_items(ctx: &ApiContext, memory: &mut Sparse, text: &str, controls: Option<(u32, u16)>) -> Vec<GuestItem> {
    let len = put(memory, 0x1000, text);
    let (control, state) = match controls {
        Some((control, state)) => {
            let _ = memory.write_u32(0x1F00, control);
            let _ = memory.write_bytes(0x1F10, &state.to_le_bytes());
            (0x1F00, 0x1F10)
        }
        None => (0, 0),
    };
    assert_eq!(usp(ctx, memory, "ScriptItemize", &[0x1000, len, 16, control, state, 0x2000, 0x2180]), S_OK, "{text:?}");
    let count = memory.read_u32(0x2180).unwrap();
    assert_eq!(memory.read_u32(0x2000 + count * 8), Some(len), "{text:?}: the item after the last");
    (0..count)
        .map(|k| {
            let (pos, a) = (memory.read_u32(0x2000 + k * 8).unwrap(), memory.read_u32(0x2004 + k * 8).unwrap());
            GuestItem { pos, level: a >> 16 & 0x1F, rtl: a & 1 << 10 != 0, layout_rtl: a & 1 << 11 != 0, overridden: a & 1 << 21 != 0, link_before: a & 1 << 12 != 0, link_after: a & 1 << 13 != 0, analysis: a }
        })
        .collect()
}

/// The guest's printed form of the items: (position, level, fRTL,
/// fOverrideDirection) each.
fn printed(items: &[GuestItem]) -> Vec<(u32, u32, u32, u32)> {
    items.iter().map(|it| (it.pos, it.level, u32::from(it.rtl), u32::from(it.overridden))).collect()
}

/// The level of the item character `cp` is in.
fn level_at(items: &[GuestItem], cp: u32) -> u32 {
    items.iter().rev().find(|it| it.pos <= cp).unwrap().level
}

// SCRIPT_CONTROL's and SCRIPT_STATE's bit fields.
const C_CONTEXT_DIGITS: u32 = 1 << 16;
const C_INVERT_PRE_BOUND: u32 = 1 << 17;
const C_LINK_BEFORE: u32 = 1 << 19;
const C_LINK_AFTER: u32 = 1 << 20;
const C_NEUTRAL_OVERRIDE: u32 = 1 << 21;
const C_NUMERIC_OVERRIDE: u32 = 1 << 22;
const C_USE_STANDARD_BIDI: u32 = 1 << 25;
const S_OVERRIDE_DIRECTION: u16 = 1 << 5;
const S_INHIBIT_SYM_SWAP: u16 = 1 << 6;
const S_CHAR_SHAPE: u16 = 1 << 7;
const S_DIGIT_SUBSTITUTE: u16 = 1 << 8;
const S_INHIBIT_LIGATE: u16 = 1 << 9;
const S_DISPLAY_ZWG: u16 = 1 << 10;
const S_ARABIC_NUM_CONTEXT: u16 = 1 << 11;

/// Every ScriptItemize check of the guest, through the call: `controls`
/// (#795), `issue799`, `issue806` (#806, #807), #851, #868 and #867.
/// The lines with every item written out are the ones the guest prints
/// on Windows (#829).
#[test]
fn usp_guest_items_are_windows() {
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let zero = Some((0, 0));
    // controls(): numbers beside Hebrew, fOverrideDirection.
    let heb = "\u{5e9} 123.";
    let items = guest_items(&ctx, &mut m, heb, zero);
    assert_eq!(items.len(), 3, "{items:?}");
    assert!(items[1].pos == 2 && items[1].level == 2 && !items[1].rtl && items[1].layout_rtl && items[2].level == 0, "numbers beside Hebrew at level 2: {items:?}");
    let items = guest_items(&ctx, &mut m, heb, Some((0, S_OVERRIDE_DIRECTION)));
    assert_eq!(items.len(), 3, "{items:?}");
    assert!(items[0].level == 0 && !items[0].rtl && items[0].overridden && items[1].layout_rtl, "fOverrideDirection keeps the paragraph's level: {items:?}");
    // fDigitSubstitute with Arabic the default language: two items.
    assert_eq!(guest_items(&ctx, &mut m, "abc 123", Some((1, S_DIGIT_SUBSTITUTE))).len(), 2);

    // issue799: embeddings, overrides, isolates.
    let items = guest_items(&ctx, &mut m, "a\u{202b}b\u{202c}c", zero);
    assert_eq!(printed(&items)[..3], [(0, 0, 0, 0), (1, 0, 1, 0), (2, 2, 0, 0)], "items of a RLE b PDF c");
    assert!(items.iter().all(|it| !it.link_before && !it.link_after));
    assert_eq!((level_at(&items, 2), level_at(&items, 4)), (2, 0), "RLE embeds Latin at level 2");
    let items = guest_items(&ctx, &mut m, "\u{202e}abc\u{202c}", zero);
    assert_eq!(printed(&items)[..2], [(0, 0, 1, 0), (1, 1, 1, 1)], "items of RLO abc PDF");
    let abc = items.iter().rev().find(|it| it.pos <= 1).unwrap();
    assert!(abc.level == 1 && abc.rtl && abc.overridden, "RLO overrides Latin right to left");
    let items = guest_items(&ctx, &mut m, "a \u{2067}b\u{2069} c", zero);
    assert_eq!(printed(&items), [(0, 0, 0, 0)], "RLI and PDI are letters left to right: one item");
    let items = guest_items(&ctx, &mut m, "x\u{2068}\u{5d0}\u{2069}y", zero);
    assert_eq!((level_at(&items, 2), level_at(&items, 4)), (1, 0), "FSI takes the Hebrew's direction");
    // The control's overrides and bounds.
    assert_eq!(level_at(&guest_items(&ctx, &mut m, "\u{5d0} \u{5d1}", zero), 1), 1, "a space between Hebrew letters is right to left");
    assert_eq!(level_at(&guest_items(&ctx, &mut m, "\u{5d0} \u{5d1}", Some((C_NEUTRAL_OVERRIDE, 0))), 1), 0, "fNeutralOverride");
    assert_eq!(level_at(&guest_items(&ctx, &mut m, "\u{5d0} 12", Some((C_NUMERIC_OVERRIDE, 0))), 2), 0, "fNumericOverride: the digits at level 0");
    assert_eq!(level_at(&guest_items(&ctx, &mut m, "!\u{5d0}", Some((C_INVERT_PRE_BOUND, 0))), 0), 1, "fInvertPreBoundDir");
    let items = guest_items(&ctx, &mut m, "ab \u{644}", Some((C_LINK_BEFORE | C_LINK_AFTER, 0)));
    assert!(items.len() >= 2 && items[0].link_before && items.last().unwrap().link_after, "fLinkStringBefore/After link the end items: {items:?}");

    // issue806: rule N0 pairs the brackets in a right-to-left paragraph;
    // fUseStandardBidi does not.
    for (text, cp, what) in [("\u{5d0}\u{5d1} xy (abc) \u{5d2}", 10, "alef bet xy (abc) gimel"), ("\u{5d0} ab [x(y)z] \u{5d1}", 11, "alef ab [x(y)z] bet"), ("\u{5d0}\u{5d1}\u{5d2} book(s)", 13, "HEBREW book(s)")] {
        assert_eq!(level_at(&guest_items(&ctx, &mut m, text, Some((0, 1))), cp), 2, "{what}: character {cp}");
        assert_eq!(level_at(&guest_items(&ctx, &mut m, text, Some((C_USE_STANDARD_BIDI, 1))), cp), 1, "{what} (fUseStandardBidi): character {cp}");
    }
    // #807: fArabicNumContext.
    assert_eq!(level_at(&guest_items(&ctx, &mut m, "12$", Some((0, 1))), 2), 2, "12$: '$' with the European digits");
    assert_eq!(level_at(&guest_items(&ctx, &mut m, "12$", Some((0, 1 | S_ARABIC_NUM_CONTEXT))), 2), 1, "12$ with fArabicNumContext");

    // #851: signs beside numbers, fDigitSubstitute's digits.
    assert_eq!(printed(&guest_items(&ctx, &mut m, "12$", Some((0, 1)))), [(0, 2, 0, 0)], "a currency sign after a number is in the number's item");
    assert_eq!(printed(&guest_items(&ctx, &mut m, "$12", Some((0, 1)))), [(0, 2, 0, 0)], "items of $12 in a right-to-left paragraph");
    assert_eq!(guest_items(&ctx, &mut m, "(12)", Some((0, 1))).len(), 3, "brackets are not");
    assert_eq!(guest_items(&ctx, &mut m, "12$", zero).len(), 2, "a number at level 0 keeps its sign apart");
    let egypt = Some((0x0C01, S_DIGIT_SUBSTITUTE));
    let items = guest_items(&ctx, &mut m, "123 abc", egypt);
    assert_eq!(printed(&items), [(0, 2, 0, 0), (3, 0, 0, 0)], "items of 123 abc with fDigitSubstitute");
    assert!(!items[0].layout_rtl);
    assert_eq!(printed(&guest_items(&ctx, &mut m, "12 34", egypt)), [(0, 2, 0, 0), (2, 0, 0, 0), (3, 2, 0, 0)], "items of 12 34 with fDigitSubstitute");
    let items = guest_items(&ctx, &mut m, "12.5", egypt);
    assert_eq!(printed(&items), [(0, 2, 0, 0)], "items of 12.5 with fDigitSubstitute");
    assert!(!items[0].layout_rtl);

    // #868: letters with a combining mark are an item.
    let places = |m: &mut Sparse, text: &str| guest_items(&ctx, m, text, None).iter().map(|it| it.pos).collect::<Vec<_>>();
    assert_eq!(places(&mut m, "abx\u{301}cd"), [0, 4], "the letters up to a mark are an item, those after it the next");
    assert_eq!(places(&mut m, "ab x\u{301} cd"), [0, 3, 6], "a word with a mark is an item between its neighbours");
    assert_eq!(places(&mut m, "a\u{301} b\u{301}"), [0], "two words with marks are one item");
    assert_eq!(places(&mut m, "a\u{301}b\u{301}c"), [0, 4], "the item runs to the last mark");
    assert_eq!(places(&mut m, "12a\u{301}"), [0, 2], "digits before the letter are not in it");
    assert_eq!(places(&mut m, "ab \u{e9} cd"), [0], "a precomposed letter is no such item");

    // #867: fNumericOverride's digits.
    let numeric = |level: u16| Some((C_NUMERIC_OVERRIDE, level));
    let items = guest_items(&ctx, &mut m, "abc 123", numeric(1));
    assert!(items.len() == 2 && items[0].level == 2 && items[1].pos == 3 && items[1].level == 1 && items[1].rtl, "the space and the digits one item at level 1: {items:?}");
    let items = guest_items(&ctx, &mut m, "123 abc", numeric(1));
    assert!(items.len() == 2 && items[0].level == 1 && items[0].rtl && items[1].pos == 4 && items[1].level == 2, "the digits take the space after them: {items:?}");
    let items = guest_items(&ctx, &mut m, "12.5", numeric(1));
    assert!(items.len() == 3 && items[2].level == 1, "a separator between overridden digits is an item of its own: {items:?}");
    assert_eq!(guest_items(&ctx, &mut m, "\u{633} 12", numeric(1)).len(), 1, "the digits are in an Arabic letter's item");
    let items = guest_items(&ctx, &mut m, "\u{661}\u{662}", numeric(1));
    assert!(items.len() == 1 && items[0].level == 2 && !items[0].rtl, "Arabic-Indic digits stay a number at level 2: {items:?}");
    let items = guest_items(&ctx, &mut m, "\u{5d0} 12", numeric(0));
    assert!(items.len() == 2 && items[1].pos == 1 && items[1].level == 0, "after Hebrew in a left-to-right paragraph: {items:?}");
    let items = guest_items(&ctx, &mut m, "abc 123", numeric(0));
    assert!(items.len() == 2 && items[1].pos == 4, "a left-to-right line keeps its number item: {items:?}");
}

/// ScriptShape of `text` as one item of `analysis` (the guest's
/// `shape_one`): the result, the glyphs and their SCRIPT_VISATTRs.
fn guest_shape(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, text: &str, analysis: u32) -> (u32, Vec<u16>, Vec<u16>) {
    let units = w(text);
    let _ = memory.write_bytes(0x1800, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    let _ = memory.write_u32(0x1FE0, 0);
    let _ = memory.write_u32(0x1FF0, analysis);
    let _ = memory.write_u32(0x5600, 0);
    let hr = usp(ctx, memory, "ScriptShape", &[hdc, 0x1FE0, 0x1800, units.len() as u32, 32, 0x1FF0, 0x5000, 0x5200, 0x5400, 0x5600]);
    let n = memory.read_u32(0x5600).unwrap() as usize;
    let out = (hr, u16s(memory, 0x5000, n), u16s(memory, 0x5400, n));
    usp(ctx, memory, "ScriptFreeCache", &[0x1FE0]);
    out
}

/// ScriptGetCMap of `text` on the DC's font.
fn guest_cmap(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, text: &str) -> Vec<u16> {
    let units = w(text);
    let _ = memory.write_bytes(0x1800, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    let _ = memory.write_u32(0x1FE0, 0);
    usp(ctx, memory, "ScriptGetCMap", &[hdc, 0x1FE0, 0x1800, units.len() as u32, 0, 0x5000]);
    let glyphs = u16s(memory, 0x5000, units.len());
    usp(ctx, memory, "ScriptFreeCache", &[0x1FE0]);
    glyphs
}

/// ScriptBreak of `text` with an item's analysis: each SCRIPT_LOGATTR.
fn guest_break(ctx: &ApiContext, memory: &mut Sparse, text: &str, analysis: u32) -> Vec<u8> {
    let units = w(text);
    let _ = memory.write_bytes(0x1800, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    let _ = memory.write_u32(0x1FF0, analysis);
    assert_eq!(usp(ctx, memory, "ScriptBreak", &[0x1800, units.len() as u32, 0x1FF0, 0x5000]), S_OK);
    memory.read_bytes(0x5000, units.len()).unwrap()
}

/// The guest's checks of ScriptShape's SCRIPT_STATE flags, ScriptBreak
/// by the item's script and the substituted digits (`issue799`,
/// `issue806`, `controls`), in DejaVu Sans, with the glyph numbers the
/// guest prints on Windows and here (the same font file): alef ( bet is
/// 1320 12 1319 with fInhibitSymSwap as without; a bracket that is a
/// right-to-left item is 12, kept 11 by fInhibitSymSwap; Arabic-Indic
/// digits 1410 1411 1412 for 1 2 3 (20 21 22).
#[test]
fn usp_guest_shape_flags_breaks_and_digits_are_windows() {
    const FZEROWIDTH: u16 = 0x40;
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let Some(dc) = dc_with(&ctx, &mut m, "DejaVu Sans", 24) else { return };
    let state = |bits: u16| u32::from(bits) << 16;
    // A bracket among Hebrew letters is mirrored, with fInhibitSymSwap too.
    let brackets = guest_cmap(&ctx, &mut m, dc, "()");
    assert_eq!(brackets, [11, 12]);
    let a = guest_items(&ctx, &mut m, "\u{5d0}(\u{5d1}", None)[0].analysis;
    let (hr, glyphs, _) = guest_shape(&ctx, &mut m, dc, "\u{5d0}(\u{5d1}", a);
    assert_eq!((hr, &glyphs[..]), (S_OK, &[1320, 12, 1319][..]), "Hebrew bracket");
    let (_, glyphs, _) = guest_shape(&ctx, &mut m, dc, "\u{5d0}(\u{5d1}", a | state(S_INHIBIT_SYM_SWAP));
    assert_eq!(glyphs, [1320, 12, 1319], "Hebrew bracket fInhibitSymSwap");
    // A bracket that is a right-to-left item of its own is kept by it.
    let items = guest_items(&ctx, &mut m, "\u{5d0}(\u{5d1}", Some((0, 1)));
    let item = items[usize::from(items.len() > 1)];
    assert!(item.pos == 1 && item.rtl, "right-to-left bracket item: {items:?}");
    assert_eq!(guest_shape(&ctx, &mut m, dc, "(", item.analysis).1, [12]);
    assert_eq!(guest_shape(&ctx, &mut m, dc, "(", item.analysis | state(S_INHIBIT_SYM_SWAP)).1, [11], "with fInhibitSymSwap");
    // fDisplayZWG shows a joiner.
    let a = guest_items(&ctx, &mut m, "a\u{200d}b", None)[0].analysis;
    let (_, glyphs, attrs) = guest_shape(&ctx, &mut m, dc, "a\u{200d}b", a);
    assert!(glyphs.len() == 3 && attrs[1] & FZEROWIDTH != 0, "ZWJ: zero width");
    let (_, glyphs, attrs) = guest_shape(&ctx, &mut m, dc, "a\u{200d}b", a | state(S_DISPLAY_ZWG));
    assert!(glyphs.len() == 3 && attrs[1] & FZEROWIDTH == 0, "with fDisplayZWG");
    // fCharShape changes nothing: presentation forms as they are.
    let a = guest_items(&ctx, &mut m, "\u{fedf}\u{fe8e}", None)[0].analysis;
    let plain = guest_shape(&ctx, &mut m, dc, "\u{fedf}\u{fe8e}", a).1;
    assert!(!plain.is_empty());
    assert_eq!(guest_shape(&ctx, &mut m, dc, "\u{fedf}\u{fe8e}", a | state(S_CHAR_SHAPE)).1, plain, "fCharShape changes nothing");
    // fInhibitLigate changes nothing: lam-alef still.
    let salam = "\u{633}\u{644}\u{627}\u{645}";
    let a = guest_items(&ctx, &mut m, salam, None)[0].analysis;
    assert_eq!(guest_shape(&ctx, &mut m, dc, salam, a).1.len(), 3);
    assert_eq!(guest_shape(&ctx, &mut m, dc, salam, a | state(S_INHIBIT_LIGATE)).1.len(), 3, "fInhibitLigate");
    // ScriptBreak by the item's script (fCharStop 0x04, fInvalid 0x10).
    let ksha = "\u{915}\u{94d}\u{937}";
    let a = guest_items(&ctx, &mut m, ksha, None)[0].analysis;
    let stops: Vec<bool> = guest_break(&ctx, &mut m, ksha, a).iter().map(|la| la & 0x04 != 0).collect();
    assert_eq!(stops, [true, false, false], "Devanagari ksha is one caret stop");
    let thai = guest_items(&ctx, &mut m, "\u{e01}", None)[0].analysis;
    let invalid = |m: &mut Sparse, text: &str| guest_break(&ctx, m, text, thai).iter().map(|la| la & 0x10 != 0).collect::<Vec<bool>>();
    assert!(!invalid(&mut m, " \u{e34}")[1], "a Thai vowel after a space is not invalid");
    assert_eq!(invalid(&mut m, "\u{e34}"), [true], "alone it is");
    assert_eq!(invalid(&mut m, "\u{e01}\u{e34}\u{e34}"), [false, false, true], "and a second one");
    // fDigitSubstitute with Arabic the default language: the number's
    // item shapes Arabic-Indic digits.
    let items = guest_items(&ctx, &mut m, "abc 123", Some((1, S_DIGIT_SUBSTITUTE)));
    assert_eq!(items.len(), 2, "abc 123 is two items");
    let digits = guest_shape(&ctx, &mut m, dc, "123", items[1].analysis).1;
    assert_eq!(digits, [1410, 1411, 1412]);
    assert_eq!(guest_cmap(&ctx, &mut m, dc, "\u{661}\u{662}\u{663}"), digits);
    assert_eq!(guest_cmap(&ctx, &mut m, dc, "123"), [20, 21, 22]);
    // #807: with fContextDigits the first digits of "12 ab 34" in a
    // right-to-left paragraph are European, with fArabicNumContext too.
    for context in [S_ARABIC_NUM_CONTEXT, 0] {
        let items = guest_items(&ctx, &mut m, "12 ab 34", Some((C_CONTEXT_DIGITS, 1 | S_DIGIT_SUBSTITUTE | context)));
        let first = items.iter().rev().find(|it| it.pos == 0).unwrap();
        assert_eq!(guest_shape(&ctx, &mut m, dc, "12", first.analysis).1, [20, 21], "12 ab 34 context {context:#x}");
    }
}

/// The guest's `ot_line`: `text` through ScriptItemize, ScriptShape and
/// ScriptPlace on `hdc`; each item's (fRTL, glyphs, clusters, advances).
fn guest_ot_line(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, text: &str) -> Vec<(bool, Vec<u16>, Vec<u16>, Vec<i32>)> {
    let items = guest_items(ctx, memory, text, None);
    let len = w(text).len() as u32;
    let _ = memory.write_u32(0x2200, 0);
    let mut lines = Vec::new();
    for (k, item) in items.iter().enumerate() {
        let run = items.get(k + 1).map_or(len, |next| next.pos) - item.pos;
        let psa = 0x2004 + k as u32 * 8;
        assert_eq!(usp(ctx, memory, "ScriptShape", &[hdc, 0x2200, 0x1000 + item.pos * 2, run, 64, psa, 0x5000, 0x5200, 0x5400, 0x5600]), S_OK, "{text:?} item {k}");
        let ng = memory.read_u32(0x5600).unwrap();
        assert_eq!(usp(ctx, memory, "ScriptPlace", &[hdc, 0x2200, 0x5000, ng, 0x5400, psa, 0x5800, 0x5C00, 0x6000]), S_OK, "{text:?} item {k}");
        assert_eq!(usp(ctx, memory, "ScriptTextOut", &[hdc, 0x2200, 4, 8, 0, 0, psa, 0, 0, 0x5000, ng, 0x5800, 0, 0x5C00]), S_OK, "{text:?} item {k}");
        lines.push((item.rtl, u16s(memory, 0x5000, ng as usize), u16s(memory, 0x5200, run as usize), i32s(memory, 0x5800, ng as usize)));
    }
    usp(ctx, memory, "ScriptFreeCache", &[0x2200]);
    lines
}

/// The guest's `opentype` lines (#794), as it prints them on Windows and
/// here from the same font files at 32 pixels: salam in DejaVu Sans is
/// one right-to-left item of glyphs 1390 5366 5293 (meem, lam-alef,
/// seen.init), clusters 2 1 1 0; "office AV" in Carlito 111 76 49 59 2 3
/// 40 (the ffi ligature), clusters 0 1 1 1 2 3 4 5 6, A kerned to V; "a"
/// and "A" with a combining acute in DejaVu Sans the precomposed 163 and
/// 131 round the space, clusters 0 0 1 2 2; seen (1377) by `init` is
/// 5293; ScriptPlaceOpenType kerns AV 18 18 and with kern off 19 18.
#[test]
fn usp_guest_opentype_lines_are_windows() {
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let Some(dejavu) = dc_with(&ctx, &mut m, "DejaVu Sans", 32) else { return };
    let Some(carlito) = dc_with(&ctx, &mut m, "Carlito", 32) else { return };
    let salam = guest_ot_line(&ctx, &mut m, dejavu, "\u{633}\u{644}\u{627}\u{645}");
    assert_eq!(salam.len(), 1);
    assert_eq!((salam[0].0, &salam[0].1[..], &salam[0].2[..]), (true, &[1390, 5366, 5293][..], &[2, 1, 1, 0][..]), "salam DejaVu Sans item 0");
    let latin = guest_ot_line(&ctx, &mut m, carlito, "office AV");
    assert_eq!(latin.len(), 1);
    assert_eq!((latin[0].0, &latin[0].1[..], &latin[0].2[..]), (false, &[111, 76, 49, 59, 2, 3, 40][..], &[0, 1, 1, 1, 2, 3, 4, 5, 6][..]), "latin Carlito item 0");
    assert_eq!(latin[0].3, [17, 26, 14, 16, 7, 18, 18], "latin Carlito item 0: advances");
    let acute = guest_ot_line(&ctx, &mut m, dejavu, "a\u{301} A\u{301}");
    assert_eq!((&acute[0].1[..], &acute[0].2[..]), (&[163, 3, 131][..], &[0, 0, 1, 2, 2][..]), "acute DejaVu Sans item 0");
    assert_eq!(acute.last().unwrap().1.len(), 3, "a letter and its one combining mark are the font's precomposed glyph");
    // The tag calls, on DejaVu Sans.
    let tag = |t: &[u8; 4]| u32::from_le_bytes(*t);
    let _ = m.write_u32(0x2200, 0);
    assert_eq!(usp(&ctx, &mut m, "ScriptGetFontScriptTags", &[dejavu, 0x2200, 0, 64, 0x4000, 0x4100]), S_OK);
    assert!(m.read_u32(0x4100).unwrap() > 0, "ScriptGetFontScriptTags");
    let seen = guest_cmap(&ctx, &mut m, dejavu, "\u{633}")[0];
    assert_eq!(usp(&ctx, &mut m, "ScriptSubstituteSingleGlyph", &[dejavu, 0x2200, 0, tag(b"arab"), 0, tag(b"init"), 1, u32::from(seen), 0x4200]), S_OK);
    assert_eq!((seen, u16s(&mut m, 0x4200, 1)), (1377, vec![5293]), "DejaVu Sans seen init");
    usp(&ctx, &mut m, "ScriptFreeCache", &[0x2200]);
    // ScriptPlaceOpenType of AV in Carlito, kerned and with kern off.
    let latn = tag(b"latn");
    let psa = {
        let items = guest_items(&ctx, &mut m, "office", None);
        let _ = m.write_u32(0x1FF0, items[0].analysis);
        0x1FF0
    };
    let len = put(&mut m, 0x1000, "AV");
    let _ = m.write_u32(0x2200, 0);
    let hr = usp(&ctx, &mut m, "ScriptShapeOpenType", &[carlito, 0x2200, psa, latn, 0, 0, 0, 0, 0x1000, len, 16, 0x5200, 0x3400, 0x5000, 0x3500, 0x5600]);
    assert_eq!((hr, m.read_u32(0x5600)), (S_OK, Some(2)));
    let hr = usp(&ctx, &mut m, "ScriptPlaceOpenType", &[carlito, 0x2200, psa, latn, 0, 0, 0, 0, 0x1000, 0x5200, 0x3400, len, 0x5000, 0x3500, 2, 0x5800, 0x5C00, 0x6000]);
    assert_eq!((hr, i32s(&mut m, 0x5800, 2)), (S_OK, vec![18, 18]), "AV ScriptPlaceOpenType");
    // One range of the two characters with `kern` off.
    let _ = m.write_u32(0x3000, tag(b"kern"));
    let _ = m.write_u32(0x3004, 0);
    let _ = m.write_u32(0x3100, 0x3000);
    let _ = m.write_u32(0x3104, 1);
    let _ = m.write_u32(0x3200, 0x3100);
    let _ = m.write_u32(0x3300, 2);
    let hr = usp(&ctx, &mut m, "ScriptPlaceOpenType", &[carlito, 0x2200, psa, latn, 0, 0x3300, 0x3200, 1, 0x1000, 0x5200, 0x3400, len, 0x5000, 0x3500, 2, 0x5800, 0x5C00, 0x6000]);
    assert_eq!((hr, i32s(&mut m, 0x5800, 2)), (S_OK, vec![19, 18]), "kern off: A keeps its own advance");
    let hr = usp(&ctx, &mut m, "ScriptPlaceOpenType", &[carlito, 0x2200, psa, 0, 0, 0x3300, 0x3200, 1, 0x1000, 0x5200, 0x3400, len, 0x5000, 0x3500, 2, 0x5800, 0x5C00, 0x6000]);
    assert_eq!(hr, E_INVALIDARG, "ScriptPlaceOpenType wants a script tag");
}

/// #865's rule as the guest has it written out (`justify_rule`, measured
/// on Windows: oracle run 50362900312, uspprobe's `sj` lines), kept
/// apart from `lpk::justified` to hold ScriptJustify to it: how `dx` is
/// shared among glyphs of classes SCRIPT_JUSTIFY_NONE (0), CHARACTER (2)
/// and BLANK (4).
fn guest_justify_rule(cls: &[i32], adv: &[i32], dx: i32) -> Vec<i32> {
    fn share(out: &mut [i32], takers: &[usize], amount: i32) {
        let count = takers.len() as i32;
        for (k, &taker) in takers.iter().enumerate() {
            out[taker] += amount / count + i32::from(count - k as i32 <= amount % count);
        }
    }
    let n = cls.len();
    let mut out = adv.to_vec();
    if dx == 0 || n == 0 {
        return out;
    }
    if dx < 0 {
        if n < 2 || cls[0] == 0 {
            return out;
        }
        let mut less = vec![0; n];
        share(&mut less, &(0..n).collect::<Vec<_>>(), -dx);
        for i in 0..n {
            out[i] -= less[i];
        }
        return out;
    }
    let blanks: Vec<usize> = (0..n - 1).filter(|&i| cls[i] == 4).collect();
    let chars: Vec<usize> = (0..n - 1).filter(|&i| cls[i] == 2).collect();
    let takers: Vec<usize> = (0..n - 1).filter(|&i| cls[i] == 4 || cls[i] == 2).collect();
    if takers.is_empty() {
        return out;
    }
    let mut dx = dx;
    if !blanks.is_empty() {
        let counted: Vec<i32> = (0..n - 1).filter(|&i| cls[i] != 0).map(|i| adv[i]).collect();
        let average = if counted.is_empty() { 0 } else { counted.iter().sum::<i32>() / counted.len() as i32 };
        let (limit, nb, nc) = (3 * average, blanks.len() as i32, chars.len() as i32);
        if nc == 0 || dx <= limit * nb {
            share(&mut out, &blanks, dx);
            return out;
        }
        for &blank in &blanks {
            out[blank] += limit;
        }
        dx -= limit * nb;
        if dx / nc < (average + 2) / 4 {
            let odd = dx % nc;
            share(&mut out, &takers, dx - odd);
            for k in nc - odd..nc {
                out[chars[k as usize]] += 1;
            }
            return out;
        }
    }
    share(&mut out, &takers, dx);
    out
}

/// ScriptJustify through the call: its result and piJustify.
fn guest_justify(ctx: &ApiContext, memory: &mut Sparse, cls: &[i32], adv: &[i32], dx: i32) -> (u32, Vec<i32>) {
    for (i, (&class, &advance)) in cls.iter().zip(adv).enumerate() {
        // uJustification, fClusterStart.
        let _ = memory.write_bytes(0x5400 + i as u32 * 2, &(class as u16 | 1 << 4).to_le_bytes());
        let _ = memory.write_u32(0x5800 + i as u32 * 4, advance as u32);
    }
    let hr = usp(ctx, memory, "ScriptJustify", &[0x5400, 0x5800, cls.len() as u32, dx as u32, 1, 0x5C00]);
    (hr, i32s(memory, 0x5C00, cls.len()))
}

/// The guest's ScriptJustify checks (#865), all of them: "ab cd" as the
/// System font has it (8 8 4 7 8) made 13, 18, 19 and 40 wider and 7
/// narrower by the rule; by 40 it is 13 13 28 13 8; a narrower line's
/// advances go under 0; and 400 made-up lines (the guest's generator,
/// seed 865) are shared by the rule, S_FALSE and unchanged when no glyph
/// before the last takes width or, narrower, the first has no class.
#[test]
fn usp_guest_script_justify_shares_by_the_measured_rule() {
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let mut as_the_rule = |cls: &[i32], adv: &[i32], dx: i32, what: &str| {
        let (hr, got) = guest_justify(&ctx, &mut m, cls, adv, dx);
        let takers = cls[..cls.len() - 1].iter().filter(|&&c| c == 2 || c == 4).count();
        let nothing = cls.len() >= 2 && if dx > 0 { takers == 0 } else { cls[0] == 0 };
        assert_eq!((hr, got), (if nothing { S_FALSE } else { S_OK }, guest_justify_rule(cls, adv, dx)), "ScriptJustify {what} {cls:?} {adv:?} by {dx}");
    };
    let (ab_cd, widths) = ([2, 2, 4, 2, 2], [8, 8, 4, 7, 8]);
    for step in [13, 18, 19, 40, -7] {
        as_the_rule(&ab_cd, &widths, step, "ab cd");
    }
    // Made-up lines.
    const KINDS: [i32; 6] = [2, 2, 2, 4, 4, 0];
    let mut seed: u32 = 865;
    let mut next = || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        seed
    };
    for line in 0..400 {
        let n = 2 + (next() >> 16) % 8;
        let (mut cls, mut adv) = (Vec::new(), Vec::new());
        for _ in 0..n {
            let seed = next();
            cls.push(KINDS[((seed >> 16) % 6) as usize]);
            adv.push(if line % 3 == 0 { 10 } else { 1 + ((seed >> 20) % 20) as i32 });
        }
        let seed = next();
        let dx = if line % 5 == 4 { -1 - ((seed >> 16) % 30) as i32 } else { 1 + ((seed >> 16) % 150) as i32 };
        as_the_rule(&cls, &adv, dx, "a made-up line");
    }
    assert_eq!(guest_justify(&ctx, &mut m, &ab_cd, &widths, 40).1, [13, 13, 28, 13, 8]);
    assert_eq!(guest_justify(&ctx, &mut m, &ab_cd[..2], &widths[..2], -20).1, [-2, -2], "a narrower line's advances go under 0");
}

/// The guest's `issue853` table: a hidden prefix in each of its fourteen
/// strings (DejaVu Sans at 24 pixels) — the line as wide as without it,
/// DrawTextW's DT_CALCRECT too; the prefix one more character of the
/// cluster after it (`first`, `count` characters, the prefix with them),
/// each ending at floor((k + 1) W / n) of the cluster's width; the
/// edges shared from the cluster's left (its right in Arabic), or every
/// character the whole cluster's in Hebrew; and ScriptStringXtoCP the
/// exact n-th part at every x of a shared cluster, the first character
/// with the characters' count for a whole one's trailing half. Then the
/// far edge of a right-to-left line and a letter with its mark. The
/// edges written out are the guest's lines here and on Windows (#850:
/// meem 15, lam-alef 14, seen 20).
#[test]
fn usp_guest_prefix_clusters_share_their_edges_and_hits() {
    type Edges = &'static [(i32, i32)];
    const SALAM: &str = "\u{633}\u{644}\u{627}\u{645}";
    // (text, the cluster's first character, its count, whole, edges)
    let table: [(&str, usize, usize, bool, Option<Edges>); 14] = [
        ("&File", 0, 2, false, None),
        ("F&ile", 1, 2, false, None),
        ("T&o", 1, 2, false, None),
        ("o&ffice", 1, 4, false, None),
        ("of&fice", 1, 4, false, None),
        ("off&ice", 1, 4, false, None),
        ("s&alam", 1, 2, false, None),
        ("&\u{633}\u{644}\u{627}\u{645}", 0, 2, false, Some(&[(49, 39), (39, 29), (29, 22), (22, 15), (15, 0)])),
        ("\u{633}&\u{644}\u{627}\u{645}", 1, 3, false, Some(&[(49, 29), (29, 24), (24, 19), (19, 15), (15, 0)])),
        ("\u{633}\u{644}&\u{627}\u{645}", 1, 3, false, None),
        ("&\u{5e9}\u{5bc}\u{5dc}", 0, 3, true, None),
        ("\u{5e9}&\u{5bc}\u{5dc}", 0, 3, true, None),
        ("&\u{628}\u{64e}\u{628}", 0, 3, false, Some(&[(31, 28), (28, 26), (26, 24), (24, 0)])),
        ("\u{628}&\u{64e}\u{628}", 0, 3, false, None),
    ];
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let Some(dc) = dc_with(&ctx, &mut m, "DejaVu Sans", 24) else { return };
    // ScriptStringXtoCP at every x of a cluster of `n` characters from
    // `first`, `w` wide, `at` from the string's start (its right end
    // when `rtl`): the n-th part x is in, trailing from its middle on.
    let cluster_hits = |m: &mut Sparse, ssa: u32, first: i32, n: i32, at: i32, w: i32, total: i32, rtl: bool| {
        (i32::from(rtl)..w).all(|g| {
            let x = if rtl { total - at - g } else { at + g };
            let k = g * n / w;
            string_x_to_cp(&ctx, m, ssa, x) == (first + k, i32::from(2 * n * g >= (2 * k + 1) * w))
        })
    };
    for (text, first, count, whole, literal) in table {
        let units = w(text);
        let amp = units.iter().position(|&u| u == u16::from(b'&')).unwrap();
        let rtl = units[amp + 1] >= 0x590;
        let bare: String = text.chars().filter(|&c| c != '&').collect();
        let len = put(&mut m, 0x1000, &bare);
        let plain = analysed(&ctx, &mut m, dc, len, 0);
        let (without, bare_widths, _) = measures(&ctx, &mut m, plain, len);
        let len = put(&mut m, 0x1000, text);
        let ssa = analysed(&ctx, &mut m, dc, len, SSA_HOTKEY);
        let (total, widths, edges) = measures(&ctx, &mut m, ssa, len);
        if let Some(literal) = literal {
            assert_eq!(edges, literal, "{text}: edges");
        }
        assert_eq!(total, without, "{text}: as wide as without the prefix");
        assert_eq!(calc_width(&ctx, &mut m, dc, len, 0), without, "{text}: DT_CALCRECT");
        let cw: i32 = widths[first..first + count].iter().sum();
        assert_eq!(cw, bare_widths[first..first + count - 1].iter().sum::<i32>(), "{text}: the prefix takes its width from the cluster after it");
        let n = count as i32;
        let left = if rtl { edges[first].0 - cw } else { edges[first].0 };
        for i in 0..n {
            let at = first + i as usize;
            assert_eq!(widths[at], (i + 1) * cw / n - i * cw / n, "{text}: character {at}'s logical width");
            let want = match (whole, rtl) {
                (true, true) => (left + cw, left),
                (true, false) => (left, left + cw),
                (false, true) => (left + (n - i) * cw / n, left + (n - i - 1) * cw / n),
                (false, false) => (left + i * cw / n, left + (i + 1) * cw / n),
            };
            assert_eq!(edges[at], want, "{text}: character {at}'s edges");
        }
        if whole {
            assert_eq!(string_x_to_cp(&ctx, &mut m, ssa, left + cw - 1), (first as i32, 0), "{text}: a whole cluster's leading half is its first character");
            let (ch, trailing) = string_x_to_cp(&ctx, &mut m, ssa, left + 1);
            assert!(ch == first as i32 && trailing > 1, "{text}: a whole cluster's trailing half answers its characters' count: {ch}/{trailing}");
        } else {
            let at = if rtl { total - (left + cw) } else { left };
            assert!(cluster_hits(&mut m, ssa, first as i32, n, at, cw, total, rtl), "{text}: ScriptStringXtoCP takes the exact n-th part of a shared cluster");
        }
    }
    // The far edge of a right-to-left line: past the end in Arabic, the
    // last character in Hebrew.
    let len = put(&mut m, 0x1000, SALAM);
    let ssa = analysed(&ctx, &mut m, dc, len, 0);
    assert_eq!(string_x_to_cp(&ctx, &mut m, ssa, 0), (4, 0), "salam: x 0 is past its end");
    let (total, widths, edges) = measures(&ctx, &mut m, ssa, len);
    assert!(cluster_hits(&mut m, ssa, 1, 2, total - edges[1].0, widths[1] + widths[2], total, true), "lam-alef's halves in ScriptStringXtoCP");
    let len = put(&mut m, 0x1000, "\u{5e9}\u{5bc}\u{5dc}");
    let ssa = analysed(&ctx, &mut m, dc, len, 0);
    assert_eq!(string_x_to_cp(&ctx, &mut m, ssa, 0), (2, 1), "shin dagesh lamed: x 0 is its last character's trailing half");
    assert_eq!(string_x_to_cp(&ctx, &mut m, ssa, -1), (3, 0), "x -1 of a Hebrew line is past its end");
    // A letter and its mark are whole too.
    let len = put(&mut m, 0x1000, "x\u{301}");
    let ssa = analysed(&ctx, &mut m, dc, len, 0);
    let (total, widths, edges) = measures(&ctx, &mut m, ssa, len);
    assert_eq!(edges, [(0, total), (0, total)], "a letter and its combining mark have the cluster's edges");
    assert_eq!(string_x_to_cp(&ctx, &mut m, ssa, total - 1), (0, 2), "the cluster's trailing half answers 2 characters");
    assert_eq!(widths, [total / 2, total - total / 2], "its logical widths are halves");
}

/// GetCharacterPlacementW's lines of the guest in DejaVu Sans at 24
/// pixels (#809, #819), as it prints them here and (the glyph numbers,
/// orders, classes and strings) on Windows: salam reordered, shaped and
/// ligated; with GCP_REORDER alone; "ab shin lamed" with Latin preset
/// GCPCLASS_HEBREW; "! shin lamed" with GCPCLASS_PREBOUNDRTL; the
/// justified lines' targets; and the dagesh's cluster.
#[test]
fn usp_guest_character_placement_lines() {
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let Some(dc) = dc_with(&ctx, &mut m, "DejaVu Sans", 24) else { return };
    let len = put(&mut m, 0x1000, "\u{633}\u{644}\u{627}\u{645}");
    let placed = character_placement(&ctx, &mut m, dc, len, GCP_REORDER | GCP_GLYPHSHAPE | GCP_LIGATE, 16);
    // "salam GetCharacterPlacementW: width 49 height 28 nGlyphs 3
    // nMaxFit 4 glyphs 1390 5366 5293 dx 15 14 20 order 2 1 1 0 carets
    // 48 28 28 14 classes 2 2 2 2 out 0645 0627 0644 0633"
    assert_eq!((placed & 0xFFFF, placed >> 16), (49, 28));
    assert_eq!(placed & 0xFFFF, extent(&ctx, &mut m, dc, len) as u32, "GetCharacterPlacementW's width is GetTextExtentPoint32W's");
    assert_eq!(u32s(&mut m, 0x3000 + 28, 2), [3, 4], "nGlyphs, nMaxFit");
    assert_eq!(u16s(&mut m, 0x3600, 3), [1390, 5366, 5293]);
    assert_eq!(i32s(&mut m, 0x3300, 3), [15, 14, 20]);
    assert_eq!(u32s(&mut m, 0x3200, 4), [2, 1, 1, 0]);
    assert_eq!(i32s(&mut m, 0x3400, 4), [48, 28, 28, 14]);
    assert_eq!(m.read_bytes(0x3500, 4).unwrap(), [2, 2, 2, 2]);
    assert_eq!(u16s(&mut m, 0x3100, 4), [0x645, 0x627, 0x644, 0x633]);
    // "salam GetCharacterPlacementW(GCP_REORDER): nGlyphs 4 order 2 1 1 0"
    character_placement(&ctx, &mut m, dc, len, GCP_REORDER, 16);
    assert_eq!((m.read_u32(0x3000 + 28), u32s(&mut m, 0x3200, 4)), (Some(4), vec![2, 1, 1, 0]));
    // "CLASSIN ab shin lamed: ... nGlyphs 5 nMaxFit 5 order 4 3 2 1 0"
    let len = put(&mut m, 0x1000, "ab \u{5e9}\u{5dc}");
    placement_with(&ctx, &mut m, dc, len, 0, GCP_REORDER | GCP_CLASSIN, &[2, 2]);
    assert_eq!((u32s(&mut m, 0x3000 + 28, 2), u32s(&mut m, 0x3200, 5)), (vec![5, 5], vec![4, 3, 2, 1, 0]));
    assert_eq!(m.read_bytes(0x3500, 2).unwrap(), [2, 2], "GCP_CLASSIN: the preset classes stay");
    // "'!' at 0, with GCPCLASS_PREBOUNDRTL at 3"; "CLASSIN PREBOUNDRTL !
    // shin lamed: ... nGlyphs 4 nMaxFit 4 order 3 2 1 0 ... classes 2 2
    // 2 2 glyphs 1331 1344 3 4 out 05dc 05e9 0020 0021"
    let len = put(&mut m, 0x1000, "! \u{5e9}\u{5dc}");
    placement_with(&ctx, &mut m, dc, len, 0, GCP_REORDER, &[]);
    assert_eq!(m.read_u32(0x3200), Some(0), "'!' at 0");
    placement_with(&ctx, &mut m, dc, len, 0, GCP_REORDER | GCP_CLASSIN, &[0x40]);
    assert_eq!((u32s(&mut m, 0x3000 + 28, 2), u32s(&mut m, 0x3200, 4)), (vec![4, 4], vec![3, 2, 1, 0]));
    assert_eq!(m.read_bytes(0x3500, 4).unwrap(), [2, 2, 2, 2]);
    assert_eq!(u16s(&mut m, 0x3600, 4), [1331, 1344, 3, 4]);
    assert_eq!(u16s(&mut m, 0x3100, 4), [0x5dc, 0x5e9, 0x20, 0x21]);
    // "JUSTIFY shalom olam: target 125, lpDx sum 125, width 125, nMaxFit
    // 10" and "JUSTIFY ab cd ef: target 108, lpDx sum 108, width 108,
    // nMaxFit 9": 21 and 13 more than the lines without their last
    // space. Windows' own numbers (run 50410055111), and OTW's since the
    // widths are what the font's instructions leave (#888; 135 and 110
    // before).
    for (text, more, flags, target) in [("\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd} ", 21, GCP_REORDER, 125), ("ab cd ef ", 13, 0, 108)] {
        let len = put(&mut m, 0x1000, text);
        assert_eq!(extent(&ctx, &mut m, dc, len - 1) + more, target, "{text}");
        let placed = placement_with(&ctx, &mut m, dc, len, target, flags | GCP_JUSTIFY | GCP_MAXEXTENT, &[]);
        assert_eq!((placed & 0xFFFF) as i32, target, "{text}");
        assert_eq!(u32s(&mut m, 0x3000 + 28, 2), [len, len], "{text}: GCP_JUSTIFY keeps the trailing space");
        assert_eq!(i32s(&mut m, 0x3300, len as usize).iter().sum::<i32>(), target, "{text}: lpDx");
    }
    // "dagesh's lpDx 16, with GCP_DIACRITIC 16" (Windows, the same run;
    // 17 before #888): the point is in its letter's cluster either way.
    let len = put(&mut m, 0x1000, "\u{5e9}\u{5bc}\u{5dc}");
    for flags in [GCP_REORDER, GCP_REORDER | GCP_DIACRITIC] {
        placement_with(&ctx, &mut m, dc, len, 0, flags, &[]);
        let order = u32s(&mut m, 0x3200, 3);
        assert_eq!(order[1], order[0]);
        assert_eq!(i32s(&mut m, 0x3300, 3)[order[1] as usize], 16, "flags {flags:#x}");
    }
}

/// SSA_METAFILE on a metafile DC (the guest's `issue799`): the analysis
/// and ScriptStringOut succeed and the metafile holds the line as
/// EMR_EXTTEXTOUTW records.
#[test]
fn usp_guest_ssa_metafile_records_exttextoutw() {
    const EMR_EXTTEXTOUTW: u32 = 84;
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let Some(dc) = dc_with(&ctx, &mut m, "Segoe UI", 20) else { return };
    let emf = gdi(&ctx, &mut m, "CreateEnhMetaFileW", &[dc, 0, 0, 0]);
    assert_ne!(emf, 0);
    let font = gdi(&ctx, &mut m, "GetCurrentObject", &[dc, 6]);
    gdi(&ctx, &mut m, "SelectObject", &[emf, font]);
    gdi(&ctx, &mut m, "SetBkMode", &[emf, 1]);
    let len = put(&mut m, 0x1000, "Metafile text");
    let hr = usp(&ctx, &mut m, "ScriptStringAnalyse", &[emf, 0x1000, len, 64, u32::MAX, SSA_GLYPHS | SSA_METAFILE, 0, 0, 0, 0, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    let ssa = m.read_u32(0x800).unwrap();
    assert_eq!(usp(&ctx, &mut m, "ScriptStringOut", &[ssa, 10, 8, 0, 0, 0, 0, 0]), S_OK);
    assert_eq!(usp(&ctx, &mut m, "ScriptStringFree", &[0x800]), S_OK);
    let handle = gdi(&ctx, &mut m, "CloseEnhMetaFile", &[emf]);
    assert_ne!(handle, 0);
    let size = gdi(&ctx, &mut m, "GetEnhMetaFileBits", &[handle, 0, 0]);
    assert!(size > 0);
    assert_eq!(gdi(&ctx, &mut m, "GetEnhMetaFileBits", &[handle, size, 0x10_0000]), size);
    let bytes = m.read_bytes(0x10_0000, size as usize).unwrap();
    let (mut at, mut texts) = (0usize, 0);
    while at + 8 <= bytes.len() {
        let field = |o: usize| u32::from_le_bytes([bytes[at + o], bytes[at + o + 1], bytes[at + o + 2], bytes[at + o + 3]]);
        texts += usize::from(field(0) == EMR_EXTTEXTOUTW);
        if field(4) < 8 {
            break;
        }
        at += field(4) as usize;
    }
    assert!(texts >= 1, "SSA_METAFILE records ExtTextOutW: {texts} records in {size} bytes");
}

/// SCRIPT_STATE's fGcpClusters changes nothing in ScriptShape (#812).
/// Windows Server 2025 10.0.26100.34034 (run 50468559694, uspprobe's
/// `gcpshape` lines in `testdata/state-windows.txt`) shaped each item of
/// Hebrew with points and Arabic with lam-alef and harakat in DejaVu
/// Sans with the flag off and on, in visual and in logical order: the
/// glyphs, the clusters (pwLogClust) and the SCRIPT_VISATTRs are the
/// same both ways (as are ScriptPlace's advances and offsets and
/// ScriptCPtoX, and ScriptShapeOpenType's; in Tahoma, Liberation Sans
/// and on the System font too), and they are Uniscribe's own clusters,
/// not GetCharacterPlacementW's lpOrder: lam, fatha, alef is clusters
/// 1 1 1 where GCP_REORDER's lpOrder is 1 0 0. So the flag is read and
/// ignored; here each of Windows' answers is OTW's, with the flag and
/// without.
#[test]
fn gcp_clusters_changes_nothing_in_script_shape_as_on_windows() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
    let numbers = |s: &str| s.split(' ').filter(|v| !v.is_empty()).map(|v| v.parse::<u16>().unwrap()).collect::<Vec<u16>>();
    let mut wrong = Vec::new();
    let mut checked = 0;
    // Each (text, level, logical order)'s answer without the flag.
    let mut plain: Vec<(String, (Vec<u16>, Vec<u16>, Vec<u16>))> = Vec::new();
    for line in include_str!("testdata/state-windows.txt").lines() {
        let Some(rest) = line.strip_prefix("gcpshape DejaVu Sans ") else { continue };
        // "NAME level 0 item 0 (HEX) rtl 1 gcp 1 logical 0 ScriptShape hr=00000000 glyphs .. clusterstart .. diacritic .. zerowidth .. justification .. clusters .. place .."
        let (name, rest) = rest.split_once(" (").unwrap();
        let (text, rest) = rest.split_once(") ").unwrap();
        let Some((how, rest)) = rest.split_once(" ScriptShape hr=00000000 glyphs") else { continue };
        let text: Vec<u16> = text.split(' ').map(|h| u16::from_str_radix(h, 16).unwrap()).collect();
        // The flag is of Arabic and Hebrew items.
        if !text.iter().all(|&u| u == 0x20 || (0x590..=0x6FF).contains(&u)) || (0x660..=0x669).contains(&text[0]) {
            continue;
        }
        let flags = numbers(&how.replace("rtl", "").replace("gcp", "").replace("logical", ""));
        let (rtl, gcp, logical) = (flags[0] != 0, flags[1] != 0, flags[2] != 0);
        let (glyphs, rest) = rest.split_once(" clusterstart").unwrap();
        let (starts, rest) = rest.split_once(" diacritic").unwrap();
        let (diacritics, rest) = rest.split_once(" zerowidth").unwrap();
        let (zero, rest) = rest.split_once(" justification").unwrap();
        let (_, rest) = rest.split_once(" clusters").unwrap();
        let (clusters, _) = rest.split_once(" place").unwrap();
        let attrs: Vec<u16> = numbers(starts).iter().zip(numbers(diacritics)).zip(numbers(zero)).map(|((&s, d), z)| s << 4 | d << 5 | z << 6).collect();
        let expected = (numbers(glyphs), numbers(clusters), attrs);
        // The item's analysis, with the flag in its state or not.
        let items = itemize_with(&text, &Controls { control: Some(0), state: Some(u16::from(gcp) << 12) });
        assert_eq!(items[0].analysis.rtl(), rtl, "{name}");
        let analysis = items[0].analysis.0 | u32::from(logical) << 14;
        assert_eq!(analysis & 1 << 28 != 0, gcp, "{name}");
        let _ = memory.write_bytes(0x1000, &text.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
        let _ = memory.write_u32(0x2200, 0);
        let _ = memory.write_u32(0x2004, analysis);
        let hr = usp(&ctx, &mut memory, "ScriptShape", &[hdc, 0x2200, 0x1000, text.len() as u32, 64, 0x2004, 0x5000, 0x5200, 0x5400, 0x5600]);
        assert_eq!(hr, S_OK, "{name}");
        let count = memory.read_u32(0x5600).unwrap();
        let words = |memory: &mut Sparse, at: u32, n: u32| -> Vec<u16> { memory.read_bytes(at, n as usize * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() };
        let got = (words(&mut memory, 0x5000, count), words(&mut memory, 0x5200, text.len() as u32), words(&mut memory, 0x5400, count).iter().map(|a| a & 0x70).collect::<Vec<u16>>());
        checked += 1;
        if got != expected {
            wrong.push(format!("{name} ({how}): {got:?}, Windows {expected:?}"));
        }
        let key = format!("{name} {text:x?} {logical}");
        match plain.iter().find(|(k, _)| *k == key) {
            Some((_, without)) if gcp => assert_eq!(&got, without, "{name}: the flag changes nothing"),
            None if !gcp => plain.push((key, got)),
            _ => {}
        }
    }
    assert!(checked >= 100, "{checked}");
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// A mark with no letter is shaped on a dotted circle, and a mark after
/// a ligature is of the ligature's cluster (#913): every Arabic,
/// Hebrew and Thai (#950) item of uspprobe's `circle9` lines (Windows Server 2025
/// 10.0.26100.34034, run 50482272516, `testdata/circle913-windows.txt`)
/// and the Hebrew points of its `marks945` and `fonts945` lines (#948,
/// run 50498365137, `testdata/hebrew948-windows.txt`: their order and
/// which pairs take a circle) in DejaVu Sans and Liberation Sans, in
/// visual and in logical order (and #950's variation selectors with
/// nothing before them, `testdata/vs950-windows.txt`, and #988's after
/// an embedding code):
/// ScriptShape's result, glyphs, clusters and each glyph's
/// fClusterStart, fDiacritic and fZeroWidth.
#[test]
fn bare_marks_are_shaped_on_dotted_circles_as_on_windows() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let numbers = |s: &str| s.split(' ').filter(|v| !v.is_empty()).map(|v| v.parse::<u16>().unwrap()).collect::<Vec<u16>>();
    let mut wrong = Vec::new();
    let mut checked = 0;
    for face in ["DejaVu Sans", "Liberation Sans"] {
        let Some(hdc) = dc_with(&ctx, &mut memory, face, 24) else { return };
        let points = include_str!("testdata/hebrew948-windows.txt").lines();
        let selectors = include_str!("testdata/vs950-windows.txt").lines();
        for line in include_str!("testdata/circle913-windows.txt").lines().chain(points).chain(selectors) {
            let Some((_, rest)) = line.split_once(' ').filter(|(round, _)| matches!(*round, "circle9" | "marks945" | "fonts945" | "vs945")) else { continue };
            let Some(rest) = rest.strip_prefix(face) else { continue };
            // " NAME level 0 item 0 (HEX) script 26 rtl 1 logical 0 ScriptShape hr=00000000 glyphs .. clusterstart .. diacritic .. zerowidth .. justification .. clusters .. place .."
            let Some((name, rest)) = rest.split_once(" (") else { continue };
            let (text, rest) = rest.split_once(") ").unwrap();
            let (how, rest) = rest.split_once(" ScriptShape hr=").unwrap();
            let text: Vec<u16> = text.split(' ').map(|h| u16::from_str_radix(h, 16).unwrap()).collect();
            let flags = numbers(&how.replace("script", "").replace("rtl", "").replace("logical", ""));
            let (script, rtl, logical) = (flags[0], flags[1] != 0, flags[2] != 0);
            let script = match script {
                23 => script::CONTROL,
                24 => script::HEBREW,
                26 => script::ARABIC,
                31 => script::THAI,
                93 => script::VARIATION_SELECTOR,
                _ => continue,
            };
            let (hr, rest) = rest.split_once(" glyphs").unwrap();
            let hr = u32::from_str_radix(hr, 16).unwrap();
            let analysis = Analysis::new(script, rtl, u8::from(rtl)).0 | u32::from(logical) << 14;
            let _ = memory.write_bytes(0x1000, &text.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
            let _ = memory.write_u32(0x2200, 0);
            let _ = memory.write_u32(0x2004, analysis);
            let got_hr = usp(&ctx, &mut memory, "ScriptShape", &[hdc, 0x2200, 0x1000, text.len() as u32, 64, 0x2004, 0x5000, 0x5200, 0x5400, 0x5600]);
            checked += 1;
            if hr != S_OK {
                if got_hr != hr {
                    wrong.push(format!("{face}{name} ({how}): {got_hr:08x}, Windows {hr:08x}"));
                }
                continue;
            }
            let (glyphs, rest) = rest.split_once(" clusterstart").unwrap();
            let (starts, rest) = rest.split_once(" diacritic").unwrap();
            let (diacritics, rest) = rest.split_once(" zerowidth").unwrap();
            let (zero, rest) = rest.split_once(" justification").unwrap();
            let (_, rest) = rest.split_once(" clusters").unwrap();
            let (clusters, _) = rest.split_once(" place").unwrap();
            let attrs: Vec<u16> = numbers(starts).iter().zip(numbers(diacritics)).zip(numbers(zero)).map(|((&s, d), z)| s << 4 | d << 5 | z << 6).collect();
            let expected = (numbers(glyphs), numbers(clusters), attrs);
            let count = if got_hr == S_OK { memory.read_u32(0x5600).unwrap() } else { 0 };
            let words = |memory: &mut Sparse, at: u32, n: u32| -> Vec<u16> { memory.read_bytes(at, n as usize * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() };
            let got = (words(&mut memory, 0x5000, count), words(&mut memory, 0x5200, text.len() as u32), words(&mut memory, 0x5400, count).iter().map(|a| a & 0x70).collect::<Vec<u16>>());
            if got_hr != S_OK || got != expected {
                wrong.push(format!("{face}{name} ({how}): {got_hr:08x} {got:?}, Windows {expected:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked >= 200, "{checked}");
}

/// The guest's kashida checks (#849, #833), all of them, as Windows
/// passes them: ScriptJustify's kashida points on made-up classes;
/// then DejaVu Sans' salam, relative to the font's own advances and
/// kashida glyph: ScriptShape's classes (0 7 14 from the left),
/// GCP_KASHIDA's two kashida glyphs before the seen with lpOrder as it
/// was, nothing under a kashida's width, and SSA_FIT's widths.
#[test]
fn usp_guest_kashidas_are_windows() {
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let rows: [(&[u16], &[i32], i32, u32, &[i32], u32); 12] = [
        (&[9, 12, 0, 1, 9, 12, 0], &[24, 7, 7, 8, 24, 7, 7], 13, 7, &[0, 13, 0, 0, 0, 0, 0], S_OK),
        (&[9, 12, 0, 1, 9, 12, 0], &[24, 7, 7, 8, 24, 7, 7], 15, 7, &[0, 8, 0, 0, 0, 7, 0], S_OK),
        (&[9, 12, 0, 1, 9, 12, 0], &[24, 7, 7, 8, 24, 7, 7], 6, 7, &[0, 0, 0, 6, 0, 0, 0], S_OK),
        (&[9, 12, 0], &[24, 7, 7], 5, 7, &[1, 2, 2], S_OK),
        (&[9, 12, 0], &[24, 7, 7], 5, 0, &[0, 0, 0], S_OK),
        (&[0, 7, 14], &[15, 14, 20], 13, 7, &[0, 0, 13], S_OK),
        (&[13, 12, 0], &[10, 7, 7], 13, 7, &[0, 0, 13], S_OK),
        (&[13, 0, 13, 0], &[9, 9, 9, 9], 8, 4, &[0, 0, 0, 8], S_OK),
        (&[7, 1, 8], &[10, 5, 7], 13, 6, &[0, 0, 7], S_OK),
        (&[0, 0, 7], &[7, 7, 7], 5, 1, &[0, 0, 0], S_FALSE),
        (&[0, 14], &[9, 9], 8, 4, &[0, 8], S_OK),
        (&[9, 0x200, 14], &[10, 0, 20], 13, 7, &[0, 13, 0], S_OK),
    ];
    for (r, (cls, adv, dx, min, gain, want)) in rows.into_iter().enumerate() {
        for (i, (&class, &advance)) in cls.iter().zip(adv).enumerate() {
            // uJustification, fClusterStart (bit 4), fDiacritic (bit 5).
            let attr = class & 15 | if class & 0x200 != 0 { 1 << 5 } else { 1 << 4 };
            let _ = m.write_bytes(0x5400 + i as u32 * 2, &attr.to_le_bytes());
            let _ = m.write_u32(0x5800 + i as u32 * 4, advance as u32);
        }
        let hr = usp(&ctx, &mut m, "ScriptJustify", &[0x5400, 0x5800, cls.len() as u32, dx as u32, min, 0x5C00]);
        let got: Vec<i32> = i32s(&mut m, 0x5C00, cls.len()).iter().zip(adv).map(|(g, a)| g - a).collect();
        assert_eq!((hr, &got[..]), (want, gain), "row {r}");
    }
    let Some(hdc) = dc_with(&ctx, &mut m, "DejaVu Sans", 24) else { return };
    let salam = "\u{633}\u{644}\u{627}\u{645}";
    let rtl = Analysis::new(script::ARABIC, true, 1).0;
    let (hr, shaped, attrs) = guest_shape(&ctx, &mut m, hdc, salam, rtl);
    assert_eq!((hr, shaped.len()), (S_OK, 3));
    assert_eq!(attrs.iter().map(|a| a & 15).collect::<Vec<_>>(), [0, 7, 14]);
    // ScriptGetFontProperties' wgKashida and its advance.
    let _ = m.write_u32(0x1FE0, 0);
    let _ = m.write_u32(0x5D00, 16);
    assert_eq!(usp(&ctx, &mut m, "ScriptGetFontProperties", &[hdc, 0x1FE0, 0x5D00]), S_OK);
    usp(&ctx, &mut m, "ScriptFreeCache", &[0x1FE0]);
    let kashida = u16s(&mut m, 0x5D00 + 10, 1)[0];
    assert_ne!(gdi(&ctx, &mut m, "GetCharABCWidthsI", &[hdc, u32::from(kashida), 1, 0, 0x5E00]), 0);
    let kw: i32 = i32s(&mut m, 0x5E00, 3).iter().sum();
    assert!(kw > 1 && kashida != 0xFFFF);
    let len = put(&mut m, 0x1000, salam);
    let flags = GCP_REORDER | 0x10;
    let natural = (placement_with(&ctx, &mut m, hdc, len, 0, flags, &[]) & 0xFFFF) as i32;
    let (plain_glyphs, plain_dx, plain_order) = (u16s(&mut m, 0x3600, 3), i32s(&mut m, 0x3300, 3), u32s(&mut m, 0x3200, 4));
    assert_eq!(m.read_u32(0x3000 + 28).unwrap(), 3);
    let more = 2 * kw - 1;
    let kashidas = flags | GCP_JUSTIFY | 0x400 | GCP_MAXEXTENT;
    let wide = placement_with(&ctx, &mut m, hdc, len, natural + more, kashidas, &[]);
    assert_eq!(((wide & 0xFFFF) as i32, m.read_u32(0x3000 + 28).unwrap(), m.read_u32(0x3000 + 32).unwrap()), (natural + more, 5, 4));
    assert_eq!(u16s(&mut m, 0x3600, 5), [plain_glyphs[0], plain_glyphs[1], kashida, kashida, plain_glyphs[2]]);
    let dx = i32s(&mut m, 0x3300, 5);
    assert_eq!(dx, [plain_dx[0], plain_dx[1], kw - 1, kw, plain_dx[2]]);
    assert_eq!(u32s(&mut m, 0x3200, 4), plain_order);
    assert_eq!(i32s(&mut m, 0x3400, 1)[0], dx[0] + dx[1] + dx[2] - 1);
    // Without GCP_GLYPHSHAPE it is GCP_JUSTIFY alone: no space, nothing.
    let unshaped = placement_with(&ctx, &mut m, hdc, len, natural + more, kashidas & !0x10, &[]);
    assert_eq!((unshaped & 0xFFFF) as i32, natural);
    let under = placement_with(&ctx, &mut m, hdc, len, natural + kw - 1, kashidas, &[]);
    assert_eq!(((under & 0xFFFF) as i32, m.read_u32(0x3000 + 28).unwrap()), (natural, 3));
    // SSA_FIT.
    let widths = |m: &mut Sparse, flags: u32, width: i32| -> Vec<i32> {
        assert_eq!(usp(&ctx, m, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS | flags, width as u32, 0, 0, 0, 0, 0, 0x800]), S_OK);
        let ssa = m.read_u32(0x800).unwrap();
        assert_eq!(usp(&ctx, m, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
        let out = i32s(m, 0xA00, len as usize);
        usp(&ctx, m, "ScriptStringFree", &[0x800]);
        out
    };
    let own = widths(&mut m, 0, 0);
    assert_eq!(widths(&mut m, SSA_FIT, natural + more), [own[0] + more, own[1], own[2], own[3]]);
    let fitted = widths(&mut m, SSA_FIT, natural + 2);
    assert_eq!((fitted.iter().sum::<i32>(), fitted[0]), (natural + 2, own[0] + 1));
}

/// ScriptStringOut after SSA_FIT and ScriptTextOut with piJustify draw
/// the kashidas (#849): salam in DejaVu Sans three kashidas wider has
/// ink through the gap before the seen, where the line only widened
/// there has none on the baseline's rows.
#[test]
fn a_fitted_arabic_line_is_drawn_with_its_kashidas() {
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut m, "DejaVu Sans", 24) else { return };
    let len = put(&mut m, 0x1000, "\u{633}\u{644}\u{627}\u{645}");
    let natural = extent(&ctx, &mut m, hdc, len);
    let kw = {
        let (font, _) = crate::win32::ttfont::dc_font(&ctx, hdc).unwrap();
        font_kashida(&font).unwrap().1
    };
    let more = 3 * kw;
    assert_eq!(usp(&ctx, &mut m, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS | SSA_FIT, (natural + more) as u32, 0, 0, 0, 0, 0, 0x800]), S_OK);
    let ssa = m.read_u32(0x800).unwrap();
    assert_eq!(usp(&ctx, &mut m, "ScriptStringOut", &[ssa, 10, 10, 0, 0, 0, 0, 0]), S_OK);
    let fitted = pixels(&ctx, &mut m, hdc);
    // The columns with ink, over every row: no gap as wide as a
    // kashida inside the line.
    let columns: Vec<bool> = (0..W).map(|x| (0..H).any(|y| fitted[(y * W + x) as usize] & 0xFF_FFFF != 0xFF_FFFF)).collect();
    let (first, last) = (columns.iter().position(|&c| c).unwrap(), columns.iter().rposition(|&c| c).unwrap());
    assert!(last - first >= (natural + more) as usize - 8, "{first}..{last} of {natural} + {more}");
    let gap = columns[first..=last].split(|&c| c).map(<[bool]>::len).max().unwrap_or(0);
    assert!(gap < kw as usize, "a gap of {gap} in the fitted line");
}

/// One edit of scripts/windows-oracle/edit884.c's output: its kind, the
/// font's height, the text, and each line of numbers by its name.
struct Edit884 {
    kind: String,
    height: i32,
    text: Vec<u16>,
    rect: Vec<i32>,
    lines: Vec<(String, String)>,
}

impl Edit884 {
    fn numbers(&self, name: &str) -> Vec<i32> {
        let line = self.lines.iter().find(|line| line.0 == name).unwrap_or_else(|| panic!("no {name} line"));
        line.1.split_whitespace().map_while(|n| n.parse().ok()).collect()
    }
}

fn edit884() -> Vec<Edit884> {
    let mut edits: Vec<Edit884> = Vec::new();
    for line in include_str!("testdata/edit884-windows.txt").lines() {
        let Some((name, rest)) = line.split_once(' ') else { continue };
        if name == "edit" {
            let mut parts = rest.splitn(3, ' ');
            let (kind, height, rest) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
            let (text, rest) = rest[1..].split_once("\" client ").unwrap();
            let mut units = Vec::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    assert_eq!(chars.next(), Some('u'));
                    units.push(u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap());
                } else {
                    units.push(c as u16);
                }
            }
            let rect = rest.split_once("rect ").unwrap().1.split_once(' ').unwrap().0.split(',').map(|n| n.parse().unwrap()).collect();
            edits.push(Edit884 { kind: kind.into(), height: height.parse().unwrap(), text: units, rect, lines: Vec::new() });
        } else if let Some(edit) = edits.last_mut().filter(|_| name != "font") {
            edit.lines.push((name.into(), rest.into()));
        }
    }
    edits
}

/// An edit control's characters are where Uniscribe puts them (#884):
/// EM_POSFROMCHAR, EM_CHARFROMPOS, the caret and the selection's
/// background of the edits scripts/windows-oracle/edit884.c made on
/// Windows Server 2025 and 2022 (run 50471923468): single-line with and
/// without a border, centred, right-aligned, multiline, and 90 wide, in
/// DejaVu Sans at 16, 11 and 24 pixels, with kerned text ("AVATAR To
/// office"), ligatures ("fi ffl"), a combining mark and text that kerns
/// nowhere. The edit's own `ssa` line is ScriptStringCPtoX's of the same
/// text: its places are those from the formatting rectangle's left.
#[test]
fn an_edits_text_is_placed_as_uniscribe_places_it() {
    use crate::win32::user as core_user;
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let edits = edit884();
    assert_eq!(edits.len(), 55);
    let (_, mut memory) = crate::win32::nt6::testing::x86();
    // (The Edit class's procedure has an address here.)
    let ctx = ApiContext {
        builtin: std::rc::Rc::new([("OTW_EditProc".to_string(), 0x7000_0100)].into_iter().collect()),
        procs: std::rc::Rc::new([(0x7000_0100, "OTW_EditProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    let top = 0x100;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 700, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = top;
    core_user::ensure_surface(&mut ctx.shared.borrow_mut(), top);
    let (mut checked, mut wrong) = (0, Vec::new());
    for edit in &edits {
        let what = format!("{} {} {:?}", edit.kind, edit.height, String::from_utf16_lossy(&edit.text));
        let mut logfont = vec![0u8; 60];
        logfont[..4].copy_from_slice(&edit.height.to_le_bytes());
        logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
        logfont[28..39].copy_from_slice(b"DejaVu Sans");
        let _ = memory.write_bytes(0x200, &logfont);
        let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
        // (WS_CHILD | WS_VISIBLE | ES_NOHIDESEL, and the kind's styles.)
        let (style, width, height) = match edit.kind.as_str() {
            "single" => (0x80 | 0x0080_0000, 300, 26),
            "plain" => (0x80, 300, 22),
            "center" => (0x80 | 0x1 | 0x0080_0000, 300, 26),
            "right" => (0x80 | 0x2 | 0x0080_0000, 300, 26),
            "multi" => (0x4 | 0x0080_0000, 300, 60),
            "multicenter" => (0x4 | 0x1 | 0x0080_0000, 300, 60),
            "narrow" => (0x80 | 0x0080_0000, 90, 26),
            other => panic!("{other}"),
        };
        let params = core_user::CreateParams { class: "Edit".into(), style: 0x5000_0100 | style, parent: top, x: 10, y: 10, width, height, wide: true, title_wide: Some(edit.text.clone()), ..Default::default() };
        let hwnd = core_user::create_window(&ctx, &mut memory, params);
        assert_ne!(hwnd, 0);
        let mut send = |msg: u32, wparam: u32, lparam: u32| core_user::send(&ctx, &mut memory, hwnd, msg, wparam, lparam);
        send(0x30, font, 1); // WM_SETFONT
        send(0xB2, 0, 0x900); // EM_GETRECT
        let n = edit.text.len();
        // EM_POSFROMCHAR: each character's place; the end has none.
        let pos: Vec<i32> = (0..=n).map(|i| send(0xD6, i as u32, 0)).map(|at| if at == u32::MAX { -9999 } else { at as u16 as i16 as i32 }).collect();
        if pos != edit.numbers("pos") {
            wrong.push(format!("{what}: EM_POSFROMCHAR {pos:?}, Windows {:?}", edit.numbers("pos")));
        }
        let y = (send(0xD6, 0, 0) >> 16) as u16 as i16 as i32;
        assert_eq!(y, edit.numbers("posy")[0], "{what}: its y");
        // EM_CHARFROMPOS along the line: where the answer changes.
        let mut hits: Vec<String> = Vec::new();
        let mut last = u32::MAX;
        let row = edit.rect[1] + 2;
        for x in 0..width {
            let at = send(0xD7, 0, (x as u32 & 0xFFFF) | (row as u32) << 16) & 0xFFFF;
            if at != last {
                hits.push(format!("{x}:{at}"));
                last = at;
            }
        }
        let wanted = edit.lines.iter().find(|line| line.0 == "hit").unwrap().1.clone();
        if hits.join(" ") != wanted {
            wrong.push(format!("{what}: EM_CHARFROMPOS {}, Windows {wanted}", hits.join(" ")));
        }
        drop(send);
        // The caret with the selection at each place (the 90 wide edit
        // scrolls its text sideways on the way: #965).
        core_user::set_focus(&ctx, &mut memory, hwnd);
        {
            let carets: Vec<i32> = (0..=n)
                .map(|i| {
                    core_user::send(&ctx, &mut memory, hwnd, 0xB1, i as u32, i as u32); // EM_SETSEL
                    let caret = ctx.shared.borrow().gui.caret;
                    assert_eq!((caret.0, caret.2), (hwnd, edit.rect[1].max(edit.numbers("carety")[0])), "{what}: the caret's y at {i}");
                    caret.1
                })
                .collect();
            if carets != edit.numbers("caret") {
                wrong.push(format!("{what}: the caret {carets:?}, Windows {:?}", edit.numbers("caret")));
            }
        }
        // The selection's background: its first and last column (after
        // the probe's EM_SETSEL(0, 0) for the ink, which scrolls back).
        core_user::send(&ctx, &mut memory, hwnd, 0xB1, 0, 0);
        for line in edit.lines.iter().filter(|line| line.0 == "sel") {
            let v: Vec<i32> = line.1.split_whitespace().map(|n| n.parse().unwrap()).collect();
            core_user::send(&ctx, &mut memory, hwnd, 0xB1, v[0] as u32, v[1] as u32);
            let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
            let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[width as u32, height as u32, 1, 32, 0]);
            gdi(&ctx, &mut memory, "SelectObject", &[dc, bitmap]);
            core_user::send(&ctx, &mut memory, hwnd, 0x0318, dc, 4); // WM_PRINTCLIENT, PRF_CLIENT
            let picture = ctx.shared.borrow().gdi.bitmap_surface(bitmap).cloned().unwrap();
            let wanted = crate::win32::gdi::sys_color(13) & 0xFF_FFFF;
            let columns: Vec<i32> = (0..width).filter(|&x| (0..height).any(|y| picture.get(x, y).is_some_and(|pixel| pixel & 0xFF_FFFF == wanted))).collect();
            if (columns.first().copied(), columns.last().copied()) != (Some(v[2]), Some(v[3])) {
                wrong.push(format!("{what}: selection {} to {} at {:?}..{:?}, Windows {}..{}", v[0], v[1], columns.first(), columns.last(), v[2], v[3]));
            }
            gdi(&ctx, &mut memory, "DeleteDC", &[dc]);
            gdi(&ctx, &mut memory, "DeleteObject", &[bitmap]);
        }
        core_user::destroy_window(&ctx, &mut memory, hwnd);
        checked += 1;
    }
    assert_eq!(checked, 55);
    // (The line that ends "Ty." too: the edit's line has its neutrals
    // merged into the letters' item, the y kerned to the full stop, #964.)
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// uJustification and fZeroWidth of zero-width characters as Windows'
/// ScriptShape gives them (#929; Windows Server 2025 10.0.26100.34034,
/// run 50481723269, uspprobe's `zero60` lines in
/// `testdata/zero60-windows.txt`, DejaVu Sans): a joiner in a Latin,
/// Cyrillic, Greek, digit, punctuation or Arabic item has no class and
/// is zero-width, a cluster of its own; a control item's glyph — a bidi
/// mark or control, a tab, a control character — is a blank, zero-width
/// unless the font draws its missing glyph for it. Each item Windows
/// made that OTW makes too is shaped and its glyphs' classes compared,
/// the items with marks and joiners too (#944: a Hebrew item's joiners
/// and marked letters, U+0301 alone, U+034F after a letter; #950:
/// Thai, which DejaVu Sans shapes with its missing glyph). (Not
/// compared: Mongolian, and Devanagari, which DejaVu Sans refuses.)
#[test]
fn zero_width_glyphs_have_windows_classes() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut memory, "DejaVu Sans", 24) else { return };
    let (mut checked, mut zero_width, mut blanks) = (0, 0, 0);
    let mut wrong = Vec::new();
    for line in include_str!("testdata/zero60-windows.txt").lines().filter(|l| !l.starts_with('#')) {
        let rest = line.strip_prefix("zero60 DejaVu Sans level ").unwrap();
        let level: u8 = rest[..1].parse().unwrap();
        let (text, items) = rest[3..].split_once("):").unwrap();
        let text: Vec<u16> = text.split(' ').map(|h| u16::from_str_radix(h, 16).unwrap()).collect();
        let ours = itemize_with(&text, &Controls::at_level(level));
        let measured: Vec<&str> = items.split('[').skip(1).collect();
        for (k, item) in measured.iter().enumerate() {
            let Some((head, rest)) = item.split_once(" glyphs ") else { continue };
            let head: Vec<u32> = head.split(' ').filter_map(|v| v.parse().ok()).collect();
            let (start, script, rtl) = (head[0] as usize, head[1], head[2] != 0);
            let end = measured.get(k + 1).map_or(text.len(), |next| next.split(' ').next().unwrap().parse().unwrap());
            let classes: Vec<&str> = rest.split_once(" classes ").unwrap().1.split_once(" adv").unwrap().0.split(' ').collect();
            let part = &text[start..end];
            if matches!(script, 62 | 34) {
                continue;
            }
            // OTW's item of the same characters.
            let Some(at) = ours.iter().position(|i| i.pos == start) else { continue };
            if ours.get(at + 1).map_or(text.len(), |i| i.pos) != end || ours[at].analysis.rtl() != rtl || (ours[at].analysis.script() == script::CONTROL) != (script == 23) {
                continue;
            }
            let _ = memory.write_bytes(0x1000, &part.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
            let _ = memory.write_u32(0x2200, 0);
            let _ = memory.write_u32(0x2004, ours[at].analysis.0);
            let hr = usp(&ctx, &mut memory, "ScriptShape", &[hdc, 0x2200, 0x1000, part.len() as u32, 64, 0x2004, 0x5000, 0x5200, 0x5400, 0x5600]);
            assert_eq!(hr, S_OK, "{line}");
            let count = memory.read_u32(0x5600).unwrap() as usize;
            let got: Vec<String> = memory
                .read_bytes(0x5400, count * 2)
                .unwrap()
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .map(|a| format!("{}{}{}{}", a & 0xF, if a & 0x20 != 0 { "d" } else { "" }, if a & 0x40 != 0 { "z" } else { "" }, if a & 0x10 != 0 { "" } else { "n" }))
                .collect();
            checked += 1;
            zero_width += usize::from(classes.iter().any(|&c| c == "0z"));
            blanks += usize::from(classes.iter().any(|&c| c == "4z" || c == "4"));
            if got != classes {
                wrong.push(format!("{line}: item {start} is {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(checked >= 75 && zero_width >= 30 && blanks >= 30, "{checked} {zero_width} {blanks}");
}

/// One text of scripts/windows-oracle/text964.c's output and its lines
/// by name (`items plain`, `ssa g-merge`, `calc`, ...).
fn text964() -> Vec<(Vec<u16>, Vec<(String, String)>)> {
    let mut texts: Vec<(Vec<u16>, Vec<(String, String)>)> = Vec::new();
    for line in include_str!("testdata/text964-windows.txt").lines() {
        if line.starts_with("scroll ") {
            break;
        }
        if let Some(text) = line.strip_prefix("text \"").and_then(|t| t.strip_suffix('"')) {
            texts.push((unescaped(text), Vec::new()));
            continue;
        }
        let Some(text) = texts.last_mut() else { continue };
        let words: Vec<&str> = line.splitn(3, ' ').collect();
        match words[..] {
            ["items" | "ssa", name, rest] => text.1.push((format!("{} {name}", words[0]), rest.into())),
            [name, ..] => text.1.push((name.into(), line[name.len()..].trim_start().into())),
            _ => {}
        }
    }
    texts
}

/// A probe's printed text: \uXXXX for what is not plain ASCII.
fn unescaped(text: &str) -> Vec<u16> {
    let mut units = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            assert_eq!(chars.next(), Some('u'));
            units.push(u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap());
        } else {
            units.push(c as u16);
        }
    }
    units
}

/// DrawText's and an edit control's line is shaped as
/// ScriptStringAnalyse shapes it with SCRIPT_CONTROL's
/// fMergeNeutralItems (#964): without it a full stop after a Latin
/// letter is an item of its own and is not kerned to it, with it the
/// line is one item. Windows Server 2025 and 2022 (run 50497184524,
/// scripts/windows-oracle/text964.c, kept as
/// `testdata/text964-windows.txt`), DejaVu Sans at 16: ScriptItemize's
/// items with no SCRIPT_CONTROL and with fMergeNeutralItems,
/// ScriptStringCPtoX of SSA_GLYPHS with each, and DT_CALCRECT's width,
/// which is the merged line's on Windows for each of 33 texts ("Ty."
/// 19, where SSA_GLYPHS alone measures 21).
#[test]
fn drawtext_shapes_its_line_with_neutrals_merged() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let Some(hdc) = dc_with(&ctx, &mut memory, "DejaVu Sans", 16) else { return };
    let texts = text964();
    assert_eq!(texts.len(), 33);
    let mut wrong = Vec::new();
    for (units, lines) in &texts {
        let text = String::from_utf16_lossy(units);
        let line = |name: &str| lines.iter().find(|l| l.0 == name).unwrap_or_else(|| panic!("{text:?}: no {name}")).1.clone();
        // Where the items start (Windows' eScript numbers are its
        // build's, OTW's its own).
        for (name, controls) in [("items plain", None), ("items merge", Some((1u32 << 24, 0u16)))] {
            let items = guest_items(&ctx, &mut memory, &text, controls);
            let ours: Vec<String> = items.iter().map(|it| it.pos.to_string()).collect();
            let printed = line(name);
            let windows: Vec<&str> = printed.split(' ').map(|item| item.split(':').next().unwrap()).collect();
            if ours != windows {
                wrong.push(format!("{text:?} {name}: {}, Windows {}", ours.join(" "), line(name)));
            }
        }
        // ScriptStringAnalyse(SSA_GLYPHS): the trailing edge of the last
        // character, then each one's leading edge.
        let len = put(&mut memory, 0x1000, &text);
        let _ = memory.write_u32(0x1F00, 1 << 24);
        let _ = memory.write_u32(0x1F10, 0);
        for (name, control, state) in [("ssa g", 0, 0), ("ssa g-merge", 0x1F00, 0x1F10)] {
            assert_eq!(usp(&ctx, &mut memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 3 / 2 + 16, u32::MAX, SSA_GLYPHS, 1000, control, state, 0, 0, 0, 0x800]), S_OK);
            let ssa = memory.read_u32(0x800).unwrap();
            let mut ours = vec![string_cp_to_x(&ctx, &mut memory, ssa, len - 1, 1)];
            ours.extend((0..len).map(|i| string_cp_to_x(&ctx, &mut memory, ssa, i, 0)));
            usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]);
            let ours: Vec<String> = ours.iter().map(i32::to_string).collect();
            if ours.join(" ") != line(name) {
                wrong.push(format!("{text:?} {name}: {}, Windows {}", ours.join(" "), line(name)));
            }
        }
        // DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX: the width.
        let _ = memory.write_bytes(0x980, &[0; 16]);
        user(&ctx, &mut memory, "DrawTextW", &[hdc, 0x1000, len, 0x980, 0x400 | 0x20 | 0x800]);
        let width = memory.read_u32(0x988).unwrap() as i32;
        let windows: i32 = line("calc").split(' ').next().unwrap().parse().unwrap();
        if width != windows {
            wrong.push(format!("{text:?} DT_CALCRECT {width}, Windows {windows}"));
        }
    }
    // (A right single quotation mark is an item of its own, with the
    // flag and without: #983.)
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A single-line edit scrolls sideways as Windows' does (#965): Windows
/// Server 2025 and 2022 (run 50497184524, scripts/windows-oracle/
/// text964.c's `scroll` lines in `testdata/text964-windows.txt`), DejaVu
/// Sans at 16, edits 24 to 200 wide with a border and without, centred
/// and right-aligned, three texts longer than they are: with the
/// selection put at each place along the text with EM_SETSEL, forwards,
/// backwards and to the end and back, where the text starts
/// (EM_POSFROMCHAR of its first character) and where the caret is.
/// (13,832 places in five tests, which run side by side: in one they took
/// 16 s, #937.)
#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_bordered_1() {
    edit_scrolls_as_windows_does(&["single"], Some(0), 3000);
}

#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_bordered_2() {
    edit_scrolls_as_windows_does(&["single"], Some(1), 3000);
}

#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_plain_1() {
    edit_scrolls_as_windows_does(&["plain"], Some(0), 3000);
}

#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_plain_2() {
    edit_scrolls_as_windows_does(&["plain"], Some(1), 3000);
}

#[test]
fn a_single_line_edit_scrolls_sideways_as_windows_does_aligned() {
    edit_scrolls_as_windows_does(&["right", "center"], None, 400);
}

/// The `scroll` blocks of `kinds` (every other one of each kind, from
/// the first or the second, with `half`): at least `at_least` places.
fn edit_scrolls_as_windows_does(kinds: &[&str], half: Option<usize>, at_least: usize) {
    use crate::win32::user as core_user;
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let (_, mut memory) = crate::win32::nt6::testing::x86();
    let ctx = ApiContext {
        builtin: std::rc::Rc::new([("OTW_EditProc".to_string(), 0x7000_0100)].into_iter().collect()),
        procs: std::rc::Rc::new([(0x7000_0100, "OTW_EditProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    let top = 0x100;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 700, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = top;
    core_user::ensure_surface(&mut ctx.shared.borrow_mut(), top);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..39].copy_from_slice(b"DejaVu Sans");
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
    let lines: Vec<&str> = include_str!("testdata/text964-windows.txt").lines().skip_while(|line| !line.starts_with("scroll ")).take_while(|line| !line.starts_with("wrap ")).collect();
    let (mut checked, mut wrong) = (0, Vec::new());
    let mut of_kind = 0;
    for block in lines.chunks(4) {
        let head = block[0];
        let mut words = head.splitn(4, ' ').skip(1);
        let (kind, width) = (words.next().unwrap(), words.next().unwrap().parse::<i32>().unwrap());
        if !kinds.contains(&kind) {
            continue;
        }
        of_kind += 1;
        if half.is_some_and(|half| of_kind % 2 != half) {
            continue;
        }
        let rest = words.next().unwrap();
        let (text, rect) = rest[1..].split_once("\" rect ").unwrap();
        let style = match kind {
            "single" => 0x80 | 0x0080_0000,
            "plain" => 0x80,
            "right" => 0x80 | 0x2 | 0x0080_0000,
            "center" => 0x80 | 0x1 | 0x0080_0000,
            other => panic!("{other}"),
        };
        let params = core_user::CreateParams { class: "Edit".into(), style: 0x5000_0100 | style, parent: top, x: 10, y: 10, width, height: 26, wide: true, title_wide: Some(w(text)), ..Default::default() };
        let hwnd = core_user::create_window(&ctx, &mut memory, params);
        core_user::send(&ctx, &mut memory, hwnd, 0x30, font, 1); // WM_SETFONT
        core_user::set_focus(&ctx, &mut memory, hwnd);
        core_user::send(&ctx, &mut memory, hwnd, 0xB2, 0, 0x900); // EM_GETRECT
        let ours_rect: Vec<String> = (0..4).map(|k| (memory.read_u32(0x900 + k * 4).unwrap() as i32).to_string()).collect();
        let what = format!("{kind} {width} {text:?}");
        if ours_rect.join(",") != rect {
            wrong.push(format!("{what}: rect {}, Windows {rect}", ours_rect.join(",")));
        }
        for line in &block[1..] {
            let (name, places) = line.split_once(' ').unwrap();
            for place in places.split(' ') {
                let (i, rest) = place.split_once(':').unwrap();
                let i: u32 = i.parse().unwrap();
                core_user::send(&ctx, &mut memory, hwnd, 0xB1, i, i); // EM_SETSEL
                let first = core_user::send(&ctx, &mut memory, hwnd, 0xD6, 0, 0) as u16 as i16 as i32; // EM_POSFROMCHAR
                let caret = ctx.shared.borrow().gui.caret.1;
                let ours = format!("{first},{caret}");
                if ours != rest {
                    wrong.push(format!("{what} {name} at {i}: {ours}, Windows {rest}"));
                }
                checked += 1;
            }
        }
        core_user::destroy_window(&ctx, &mut memory, hwnd);
    }
    assert!(checked > at_least, "{checked}");
    let configs: std::collections::BTreeSet<&str> = wrong.iter().map(|line| line.split('"').next().unwrap()).collect();
    assert!(wrong.is_empty(), "{} of {checked} in {configs:?}:\n{}", wrong.len(), wrong.iter().take(40).map(|line| line.as_str()).collect::<Vec<_>>().join("\n"));
}

/// A multiline edit wraps its kerned lines as Windows' does (#965):
/// Windows Server 2025 and 2022 (run 50497184524, text964.c's `wrap`
/// lines in `testdata/text964-windows.txt`), DejaVu Sans at 16, edits 40
/// to 319 wide with a border and five texts, kerned ("To To To", "AV AV",
/// "WAVE Toy fi ffl Ty.") and not: EM_GETRECT, EM_GETLINECOUNT and each
/// line's EM_LINEINDEX.
#[test]
fn a_multiline_edit_wraps_its_kerned_lines_as_windows_does() {
    use crate::win32::user as core_user;
    if crate::win32::fonts::db().family_index("DejaVu Sans").is_none() {
        return;
    }
    let (_, mut memory) = crate::win32::nt6::testing::x86();
    let ctx = ApiContext {
        builtin: std::rc::Rc::new([("OTW_EditProc".to_string(), 0x7000_0100)].into_iter().collect()),
        procs: std::rc::Rc::new([(0x7000_0100, "OTW_EditProc".to_string())].into_iter().collect()),
        ..ApiContext::default()
    };
    let top = 0x100;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 700, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = top;
    core_user::ensure_surface(&mut ctx.shared.borrow_mut(), top);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..39].copy_from_slice(b"DejaVu Sans");
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
    let (mut checked, mut wrong) = (0, Vec::new());
    for line in include_str!("testdata/text964-windows.txt").lines().filter(|line| line.starts_with("wrap ")) {
        let (width, rest) = line[5..].split_once(' ').unwrap();
        let width: i32 = width.parse().unwrap();
        let (text, rest) = rest[1..].split_once("\" rect ").unwrap();
        let (rect, lines) = rest.split_once(" lines ").unwrap();
        let params = core_user::CreateParams { class: "Edit".into(), style: 0x5000_0000 | 0x4 | 0x0080_0000, parent: top, x: 10, y: 10, width, height: 200, wide: true, title_wide: Some(w(text)), ..Default::default() };
        let hwnd = core_user::create_window(&ctx, &mut memory, params);
        core_user::send(&ctx, &mut memory, hwnd, 0x30, font, 1); // WM_SETFONT
        core_user::send(&ctx, &mut memory, hwnd, 0xB2, 0, 0x900); // EM_GETRECT
        let ours_rect: Vec<String> = (0..4).map(|k| (memory.read_u32(0x900 + k * 4).unwrap() as i32).to_string()).collect();
        let count = core_user::send(&ctx, &mut memory, hwnd, 0xBA, 0, 0); // EM_GETLINECOUNT
        let mut ours = vec![count.to_string()];
        ours.extend((0..count).map(|k| core_user::send(&ctx, &mut memory, hwnd, 0xBB, k, 0).to_string())); // EM_LINEINDEX
        if ours_rect.join(",") != rect || ours.join(" ") != lines {
            wrong.push(format!("{width} {text:?}: rect {} lines {}, Windows {rect} lines {lines}", ours_rect.join(","), ours.join(" ")));
        }
        checked += 1;
        core_user::destroy_window(&ctx, &mut memory, hwnd);
    }
    assert_eq!(checked, 5 * 94);
    assert!(wrong.is_empty(), "{} of {checked}:\n{}", wrong.len(), wrong.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
}
