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

/// What `MIXTEXT.EXE test` checked (scripts/guests/mixtext.c; #708,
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

/// What DWBIDI.EXE drew (scripts/guests/dwbidi.c; #808, #813): a line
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
    const LINES: [(&str, &str, bool); 11] = [
        ("Hebrew ! RLM ltr", "\u{5d0}\u{5d1}\u{5d2}!\u{200f}", false),
        ("Hebrew ! ltr", "\u{5d0}\u{5d1}\u{5d2}!", false),
        ("abc ! LRM rtl", "abc!\u{200e}", true),
        ("a RLE b c PDF d ltr", "a\u{202b}b c\u{202c}d", false),
        ("x RLO abc PDF y ltr", "x\u{202e}abc\u{202c}y", false),
        ("Hebrew LRE Hebrew 1 PDF rtl", "\u{5d0}\u{202a}\u{5d1} 1\u{202c}", true),
        ("LRE a b PDF ltr", "\u{202a}ab\u{202c}", false),
        ("a RLE PDF b rtl", "a\u{202b}\u{202c}b", true),
        ("a (b Hebrew) Hebrew ltr", "a (b \u{5d0}) \u{5d1}", false),
        ("AB(CD[&ef]!)gh rtl", "\u{5d0}\u{5d1}(\u{5d2}\u{5d3}[&ef]!)gh", true),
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
