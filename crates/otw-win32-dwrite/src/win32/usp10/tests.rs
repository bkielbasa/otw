//! Uniscribe's behaviours, as the USP10 guest (scripts/guests/usp10.c)
//! saw them in the headless runner, pinned without a program: the
//! items, shapes, positions and breaks of the pure functions, and the
//! calls on a memory DC whose widths and pixels must be GDI's own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::script::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

fn w(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn items_of(text: &str) -> Vec<(usize, u16, bool, u8)> {
    itemize(&w(text), false).into_iter().map(|it| (it.pos, it.analysis.script(), it.analysis.rtl(), it.analysis.level())).collect()
}

#[test]
fn characters_have_wines_scripts() {
    let one = |c: &str| char_script(&w(c), 0);
    assert_eq!(one("a"), (LATIN, 1));
    assert_eq!(one("ż"), (LATIN, 1));
    assert_eq!(one("1"), (NUMERIC, 1));
    assert_eq!(one("²"), (NUMERIC2, 1));
    assert_eq!(one(","), (PUNCTUATION2, 1));
    assert_eq!(one("."), (PUNCTUATION, 1));
    assert_eq!(one("«"), (PUNCTUATION, 1));
    assert_eq!(one(" "), (CR, 1));
    assert_eq!(one("\t"), (CONTROL, 1));
    assert_eq!(one("Ж"), (CYRILLIC, 1));
    assert_eq!(one("α"), (GREEK, 1));
    assert_eq!(one("漢"), (CJK_HAN, 1));
    assert_eq!(one("の"), (KANA, 1));
    assert_eq!(one("한"), (HANGUL, 1));
    assert_eq!(one("א"), (HEBREW, 1));
    assert_eq!(one("ب"), (ARABIC, 1));
    assert_eq!(one("😀"), (SURROGATES, 2));
}

#[test]
fn polish_is_one_latin_item() {
    assert_eq!(items_of("Zażółć gęślą jaźń"), [(0, LATIN, false, 0)]);
}

#[test]
fn mixed_scripts_are_items_of_their_own_with_spaces_kept_before() {
    // "Żółw " | "漢字 " | "😀": the guest's line.
    assert_eq!(items_of("Żółw 漢字 😀"), [(0, LATIN, false, 0), (5, CJK_HAN, false, 0), (8, SURROGATES, false, 0)]);
    assert_eq!(items_of("日本語のテキスト"), [(0, CJK_HAN, false, 0), (3, KANA, false, 0)]);
}

#[test]
fn latin_punctuation_digits_and_controls_are_items() {
    assert_eq!(items_of("Hello, world!"), [(0, LATIN, false, 0), (5, PUNCTUATION2, false, 0), (7, LATIN, false, 0), (12, PUNCTUATION, false, 0)]);
    assert_eq!(items_of("a\tb"), [(0, LATIN, false, 0), (1, CONTROL, false, 0), (2, LATIN, false, 0)]);
    assert_eq!(items_of("ab12"), [(0, LATIN, false, 0), (2, NUMERIC, false, 0)]);
    // Leading spaces take what follows them.
    assert_eq!(items_of("  ab"), [(0, LATIN, false, 0)]);
}

#[test]
fn a_combining_mark_and_a_joiner_join_their_neighbours() {
    assert_eq!(items_of("e\u{301}x"), [(0, LATIN, false, 0)]);
    assert_eq!(items_of("a\u{200d}b"), [(0, LATIN, false, 0)]);
}

#[test]
fn right_to_left_text_is_itemized_by_its_levels() {
    assert_eq!(items_of("abc אבג"), [(0, LATIN, false, 0), (4, HEBREW, true, 1)]);
    assert_eq!(items_of("שלום abc"), [(0, HEBREW, true, 1), (4, LATIN, false, 0)]);
    // A right-to-left paragraph.
    let items = itemize(&w("abc"), true);
    assert_eq!((items[0].analysis.level(), items[0].analysis.rtl()), (2, false));
}

#[test]
fn layout_reverses_runs_by_their_levels() {
    assert_eq!(layout(&[0, 1, 1, 0]), (vec![0, 2, 1, 3], vec![0, 2, 1, 3]));
    assert_eq!(layout(&[1, 1, 1]), (vec![2, 1, 0], vec![2, 1, 0]));
    assert_eq!(layout(&[1, 2, 2, 1]).0, vec![3, 1, 2, 0]);
    assert_eq!(layout(&[0, 0]).0, vec![0, 1]);
}

fn glyph(at: usize, code: u32) -> LinkedGlyph {
    let _ = at;
    LinkedGlyph { font: 0, glyph: code as u16, visible: true }
}

#[test]
fn shaping_gives_a_glyph_per_character_and_blank_justification_to_spaces() {
    let shaped = shape(&w("a b"), Analysis::new(LATIN, false, 0), 3, glyph);
    assert_eq!(shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0x61, 0x20, 0x62]);
    assert_eq!(shaped.clusters, [0, 1, 2]);
    assert_eq!(shaped.visattrs, [0x12, 0x14, 0x12]);
}

#[test]
fn a_surrogate_pair_and_a_combining_mark_are_one_cluster() {
    let shaped = shape(&w("😀x"), Analysis::new(SURROGATES, false, 0), 3, glyph);
    assert_eq!((shaped.glyphs.len(), shaped.clusters.clone()), (2, vec![0, 0, 1]));
    let shaped = shape(&w("e\u{301}"), Analysis::new(LATIN, false, 0), 3, glyph);
    assert_eq!(shaped.clusters, [0, 0]);
    assert_eq!(shaped.visattrs, [0x12, DIACRITIC]);
}

#[test]
fn controls_and_joiners_are_the_blank_glyph_of_no_width() {
    let shaped = shape(&w("\t"), Analysis::new(CONTROL, false, 0), 3, glyph);
    assert_eq!((shaped.glyphs[0].glyph, shaped.visattrs[0] & ZERO_WIDTH), (3, ZERO_WIDTH));
    let shaped = shape(&w("a\u{200d}b"), Analysis::new(LATIN, false, 0), 3, glyph);
    assert_eq!((shaped.glyphs[1].glyph, shaped.visattrs[1] & ZERO_WIDTH), (3, ZERO_WIDTH));
}

#[test]
fn a_right_to_left_run_is_shaped_from_its_right_with_mirrored_brackets() {
    let shaped = shape(&w("א(ב"), Analysis::new(HEBREW, true, 1), 3, glyph);
    assert_eq!(shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0x5D1, 0x29, 0x5D0]);
    assert_eq!(shaped.clusters, [2, 1, 0]);
}

#[test]
fn no_glyph_index_gives_the_characters() {
    let mut analysis = Analysis::new(LATIN, false, 0);
    analysis.0 |= 1 << 15;
    let shaped = shape(&w("ab"), analysis, 3, |_, _| panic!("no glyph lookup"));
    assert_eq!(shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>(), [0x61, 0x62]);
}

#[test]
fn logical_widths_share_a_clusters_advance() {
    assert_eq!(logical_widths(&[0, 0], &[10], false), [5, 5]);
    assert_eq!(logical_widths(&[0, 0], &[11], false), [5, 6]);
    assert_eq!(logical_widths(&[0, 1, 1], &[4, 10], false), [4, 5, 5]);
    // Right to left: a character's cluster is its rightmost glyph.
    assert_eq!(logical_widths(&[1, 0], &[3, 7], true), [7, 3]);
}

#[test]
fn cp_to_x_and_back_left_to_right() {
    let widths = [10, 10, 10];
    assert_eq!(cp_to_x(1, false, &widths, false), 10);
    assert_eq!(cp_to_x(1, true, &widths, false), 20);
    assert_eq!(cp_to_x(3, false, &widths, false), 30);
    assert_eq!(cp_to_x(-1, false, &widths, false), 0);
    assert_eq!(x_to_cp(-1, &widths, false), (-1, 1));
    assert_eq!(x_to_cp(0, &widths, false), (0, 0));
    assert_eq!(x_to_cp(4, &widths, false), (0, 0));
    assert_eq!(x_to_cp(5, &widths, false), (0, 1));
    assert_eq!(x_to_cp(12, &widths, false), (1, 0));
    assert_eq!(x_to_cp(30, &widths, false), (3, 0));
}

#[test]
fn cp_to_x_and_back_right_to_left() {
    let widths = [10, 10, 10];
    assert_eq!(cp_to_x(0, false, &widths, true), 30);
    assert_eq!(cp_to_x(0, true, &widths, true), 20);
    assert_eq!(cp_to_x(2, true, &widths, true), 0);
    assert_eq!(x_to_cp(29, &widths, true), (0, 0));
    assert_eq!(x_to_cp(21, &widths, true), (0, 1));
    assert_eq!(x_to_cp(-1, &widths, true), (3, 0));
    assert_eq!(x_to_cp(30, &widths, true), (-1, 1));
}

#[test]
fn breaks_fall_after_spaces() {
    let attrs = script_break(&w("Hello world"));
    assert_eq!(attrs[5], LA_WHITE_SPACE | LA_CHAR_STOP);
    assert_eq!(attrs[6], LA_SOFT_BREAK | LA_WORD_STOP | LA_CHAR_STOP);
    assert!(attrs.iter().all(|a| a & LA_CHAR_STOP != 0));
    assert_eq!(attrs[0] & LA_SOFT_BREAK, 0);
    // No stop inside a pair or before a mark.
    let attrs = script_break(&w("😀e\u{301}"));
    assert_eq!(attrs[1] & LA_CHAR_STOP, 0);
    assert_eq!(attrs[3] & LA_CHAR_STOP, 0);
    // Ideographs break between each other.
    assert_ne!(script_break(&w("漢字"))[1] & LA_SOFT_BREAK, 0);
}

#[test]
fn justify_widens_the_blanks_else_the_characters() {
    assert_eq!(justify(&[0x12, 0x14, 0x12], &[10, 5, 10], 4), [10, 9, 10]);
    assert_eq!(justify(&[0x12, 0x12, 0x12], &[10, 10, 10], 3), [12, 11, 10]);
    assert_eq!(justify(&[0x12, 0x14], &[10, 5], 0), [10, 5]);
}

#[test]
fn tabs_go_to_the_next_stop() {
    // Every 8 average characters (7 wide).
    assert_eq!(tab_width(&[], 0, 0, 7, 10), 46);
    assert_eq!(tab_width(&[], 0, 0, 7, 56), 56);
    // One stop: every that many.
    assert_eq!(tab_width(&[4], 0, 0, 7, 10), 18);
    // Stops, then every 8.
    assert_eq!(tab_width(&[10, 20], 0, 0, 1, 5), 5);
    assert_eq!(tab_width(&[10, 20], 0, 0, 1, 15), 5);
    assert_eq!(tab_width(&[10, 20], 0, 0, 1, 25), 7);
    // In quarters of iScale.
    assert_eq!(tab_width(&[8], 4, 0, 7, 3), 5);
}

#[test]
fn script_properties_are_windows_bit_fields() {
    assert_eq!(properties(LATIN), [9, 0, 0, 0, 4, 0, 0, 0]);
    // Hebrew: complex, needs caret information, HEBREW_CHARSET.
    assert_eq!(u32::from_le_bytes(properties(HEBREW)[..4].try_into().unwrap()), 0x0d | 1 << 17 | 1 << 19 | 177 << 20);
    // Control: complex, fControl.
    assert_eq!(u32::from_le_bytes(properties(CONTROL)[..4].try_into().unwrap()), 0x09 | 1 << 17 | 1 << 28);
    assert_eq!(SCRIPTS.len(), 82);
}

#[test]
fn complexity_and_digit_substitution() {
    assert!(is_complex(&w("abc שלום"), 1));
    assert!(!is_complex(&w("Zażółć"), 1));
    assert!(is_complex(&w("abc1"), 2));
    assert!(!is_complex(&w("abc"), 2));
    assert!(is_complex(&w("abc"), 4));
    assert_eq!(digit_substitution(0x415)[..5], [9, 0, 0x15, 0, 1]);
    assert_eq!(digit_substitution(0x401)[..5], [1, 0, 1, 0, 0]);
    assert_eq!(digit_substitution(0x400)[..5], [9, 0, 9, 0, 1]);
}

// ── Calls on a DC ──

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// A 32-bit program's call of USP10.dll through the system call
/// interface: its HRESULT (or pointer).
fn usp(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "USP10.dll", name, args) as u32
}

const FACE: &str = "Segoe UI";

fn fonts_present() -> bool {
    let db = crate::win32::fonts::db();
    let ok = ["Selawik", "Droid Sans Fallback", "Noto Emoji"].iter().all(|f| db.family_index(f).is_some());
    if !ok {
        eprintln!("skipping: the fonts folder lacks Selawik, Droid Sans Fallback or Noto Emoji");
    }
    ok
}

/// A memory DC with a white 320×40 bitmap and Segoe UI at -16.
fn dc(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, 320, 40]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, 320, 40, 0x00FF_0062]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..28 + FACE.len()].copy_from_slice(FACE.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    hdc
}

fn put_text(memory: &mut Sparse, at: u32, text: &str) -> u32 {
    let units = w(text);
    let _ = memory.write_bytes(at, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    units.len() as u32
}

fn pixels(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<u32> {
    (0..40).flat_map(|y| (0..320).map(move |x| (x, y))).map(|(x, y)| gdi(ctx, memory, "GetPixel", &[hdc, x, y])).collect()
}

fn extent(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32) -> i32 {
    gdi(ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x1000, len, 0x900]);
    memory.read_u32(0x900).unwrap() as i32
}

/// ScriptStringAnalyse of the text at 0x1000 with these flags: the
/// analysis.
fn analyse_text(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32, width: i32) -> u32 {
    let hr = usp(ctx, memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, flags, width as u32, 0, 0, 0, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    memory.read_u32(0x800).unwrap()
}

#[test]
fn a_string_measures_and_draws_as_textoutw_with_its_linked_fonts() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let a = dc(&ctx, &mut memory);
    let b = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "Żółw 漢字 😀");
    let ssa = analyse_text(&ctx, &mut memory, b, len, SSA_GLYPHS | SSA_FALLBACK, 0);
    // Its size: GetTextExtentPoint32W's width, the font's height.
    let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
    let width = memory.read_u32(size).unwrap() as i32;
    assert_eq!(width, extent(&ctx, &mut memory, a, len));
    let out = usp(&ctx, &mut memory, "ScriptString_pcOutChars", &[ssa]);
    assert_eq!(memory.read_u32(out), Some(len));
    assert_eq!(usp(&ctx, &mut memory, "ScriptString_pLogAttr", &[ssa]), 0, "no SSA_BREAK");
    // The same pixels as TextOutW.
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let (pa, pb) = (pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
    assert!(pa.iter().any(|&p| p != 0xFFFFFF), "TextOutW drew");
    assert_eq!(pa, pb);
    // The end of the last character is the width; past it, the end.
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, len - 1, 1, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, width);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringXtoCP", &[ssa, width as u32, 0x900, 0x904]), S_OK);
    assert_eq!((memory.read_u32(0x900), memory.read_u32(0x904)), (Some(len), Some(0)));
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringXtoCP", &[ssa, u32::MAX, 0x900, 0x904]), S_OK);
    assert_eq!((memory.read_u32(0x900), memory.read_u32(0x904)), (Some(u32::MAX), Some(1)));
    // The logical widths add up to it, character by character as
    // GetTextExtentExPointW gives them (the emoji's pair shared).
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
    let widths: Vec<i32> = (0..len).map(|i| memory.read_u32(0xA00 + i * 4).unwrap() as i32).collect();
    assert_eq!(widths.iter().sum::<i32>(), width);
    gdi(&ctx, &mut memory, "GetTextExtentExPointW", &[a, 0x1000, len, 0, 0, 0xB00, 0x900]);
    let ex: Vec<i32> = (0..len).map(|i| memory.read_u32(0xB00 + i * 4).unwrap() as i32).collect();
    assert_eq!(widths[0], ex[0]);
    assert_eq!(widths[..8].iter().sum::<i32>(), ex[7]);
    let _ = memory.write_u32(0x800, ssa);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]), S_OK);
    assert_eq!(memory.read_u32(0x800), Some(0));
}

#[test]
fn without_fallback_a_character_the_font_lacks_is_the_default_glyph() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "a漢");
    // ScriptGetCMap: S_FALSE and glyph 0 for 漢.
    let _ = memory.write_u32(0x700, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetCMap", &[hdc, 0x700, 0x1000, len, 0, 0x900]), S_FALSE);
    let glyphs = memory.read_bytes(0x900, 4).unwrap();
    assert_ne!(u16::from_le_bytes([glyphs[0], glyphs[1]]), 0);
    assert_eq!(u16::from_le_bytes([glyphs[2], glyphs[3]]), 0);
    // The string's width: 'a' and the default glyph's advance.
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS, 0);
    let linked = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_LINK, 0);
    let width = |memory: &mut Sparse, ssa: u32| {
        let size = usp(&ctx, memory, "ScriptString_pSize", &[ssa]);
        memory.read_u32(size).unwrap()
    };
    assert_ne!(width(&mut memory, ssa), width(&mut memory, linked), "the ideograph's width is its linked font's");
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    assert_eq!(width(&mut memory, ssa) as i32, font.char_advance('a' as u32) + font.advance(0));
}

#[test]
fn the_item_chain_shapes_places_and_draws_as_textoutw() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let a = dc(&ctx, &mut memory);
    let b = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "Hello");
    // ScriptItemize(chars, 5, 8, NULL, NULL, items, &count)
    assert_eq!(usp(&ctx, &mut memory, "ScriptItemize", &[0x1000, len, 8, 0, 0, 0x2000, 0x2100]), S_OK);
    assert_eq!(memory.read_u32(0x2100), Some(1));
    assert_eq!((memory.read_u32(0x2000), memory.read_u32(0x2004).map(|a| a & 0x3FF)), (Some(0), Some(u32::from(LATIN))));
    assert_eq!(memory.read_u32(0x2008), Some(5), "the item after the last");
    // ScriptShape(hdc, &cache, chars, 5, 16, &item.a, glyphs, clusters,
    // visattrs, &count)
    let _ = memory.write_u32(0x2200, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptShape", &[b, 0x2200, 0x1000, len, 16, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK);
    assert_ne!(memory.read_u32(0x2200), Some(0), "a cache made");
    assert_eq!(memory.read_u32(0x2600), Some(5));
    // Too few glyphs: E_OUTOFMEMORY.
    assert_eq!(usp(&ctx, &mut memory, "ScriptShape", &[b, 0x2200, 0x1000, len, 4, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), E_OUTOFMEMORY);
    // ScriptPlace(hdc 0: from the cache, ...).
    assert_eq!(usp(&ctx, &mut memory, "ScriptPlace", &[0, 0x2200, 0x2300, 5, 0x2500, 0x2004, 0x2700, 0x2800, 0x2900]), S_OK);
    let advances: Vec<i32> = (0..5).map(|i| memory.read_u32(0x2700 + i * 4).unwrap() as i32).collect();
    assert_eq!(advances.iter().sum::<i32>(), extent(&ctx, &mut memory, a, len));
    let abc: Vec<i32> = (0..3).map(|i| memory.read_u32(0x2900 + i * 4).unwrap() as i32).collect();
    assert_eq!(abc.iter().sum::<i32>(), advances.iter().sum::<i32>());
    // ScriptTextOut: TextOutW's pixels.
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptTextOut", &[b, 0x2200, 4, 8, 0, 0, 0x2004, 0, 0, 0x2300, 5, 0x2700, 0, 0x2800]), S_OK);
    assert_eq!(pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
    // ScriptCPtoX / ScriptXtoCP over the run.
    assert_eq!(usp(&ctx, &mut memory, "ScriptCPtoX", &[2, 0, 5, 5, 0x2400, 0x2500, 0x2700, 0x2004, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, advances[0] + advances[1]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptXtoCP", &[advances[0] as u32, 5, 5, 0x2400, 0x2500, 0x2700, 0x2004, 0x900, 0x904]), S_OK);
    assert_eq!((memory.read_u32(0x900), memory.read_u32(0x904)), (Some(1), Some(0)));
    // The cache's height and font properties; freeing it.
    assert_eq!(usp(&ctx, &mut memory, "ScriptCacheGetHeight", &[0, 0x2200, 0x900]), S_OK);
    let (font, _) = ttfont::dc_font(&ctx, b).unwrap();
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, font.text_metrics().height);
    let _ = memory.write_u32(0x910, 16);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontProperties", &[0, 0x2200, 0x910]), S_OK);
    let props = memory.read_bytes(0x914, 8).unwrap();
    assert_eq!(u16::from_le_bytes([props[0], props[1]]), font.glyph(0x20), "wgBlank");
    assert_eq!(u16::from_le_bytes([props[2], props[3]]), 0, "wgDefault");
    let _ = memory.write_u32(0x910, 12);
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetFontProperties", &[0, 0x2200, 0x910]), E_INVALIDARG);
    assert_eq!(usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]), S_OK);
    assert_eq!(memory.read_u32(0x2200), Some(0));
    // No cache and no DC: E_PENDING.
    assert_eq!(usp(&ctx, &mut memory, "ScriptCacheGetHeight", &[0, 0x2200, 0x900]), E_PENDING);
}

#[test]
fn a_cp_out_of_range_invalidates_the_analysis() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "abc");
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringValidate", &[ssa]), S_OK);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 3, 0, 0x900]), E_INVALIDARG);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringValidate", &[ssa]), S_FALSE);
    let _ = memory.write_u32(0x800, ssa);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]), E_INVALIDARG);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringFree", &[0x800]), E_INVALIDARG, "freed once");
}

#[test]
fn analyse_clips_breaks_tabs_and_hides_passwords() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    let len = put_text(&mut memory, 0x1000, "abc def");
    let a = font.char_advance('a' as u32);
    // SSA_CLIP: what fits in the width.
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_CLIP, a + font.char_advance('b' as u32) + 1);
    let out = usp(&ctx, &mut memory, "ScriptString_pcOutChars", &[ssa]);
    assert_eq!(memory.read_u32(out), Some(2));
    // SSA_BREAK: the break after the space.
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_BREAK, 0);
    let attrs = usp(&ctx, &mut memory, "ScriptString_pLogAttr", &[ssa]);
    let attrs = memory.read_bytes(attrs, len as usize).unwrap();
    assert_eq!(attrs[4] & LA_SOFT_BREAK, LA_SOFT_BREAK);
    assert_eq!(attrs[3] & LA_WHITE_SPACE, LA_WHITE_SPACE);
    // SSA_PASSWORD: the first character, every time.
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_PASSWORD, 0);
    let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
    assert_eq!(memory.read_u32(size).unwrap() as i32, a * len as i32);
    // SSA_TAB: to the next 8 average characters.
    let len = put_text(&mut memory, 0x1000, "a\tb");
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_TAB, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 2, 0, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, 8 * font.text_metrics().average_width);
}

#[test]
fn a_right_to_left_run_lies_to_the_right_of_the_left_to_right_one() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let db = crate::win32::fonts::db();
    if db.family_index("DejaVu Sans").is_none() || !fonts_present() {
        return;
    }
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "ab אב");
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS | SSA_FALLBACK, 0);
    let x = |memory: &mut Sparse, cp: u32, trailing: u32| {
        assert_eq!(usp(&ctx, memory, "ScriptStringCPtoX", &[ssa, cp, trailing, 0x900]), S_OK);
        memory.read_u32(0x900).unwrap() as i32
    };
    let size = usp(&ctx, &mut memory, "ScriptString_pSize", &[ssa]);
    let width = memory.read_u32(size).unwrap() as i32;
    // א's leading edge is the right end; ב's trailing edge is where the
    // Hebrew run starts, after "ab ".
    assert_eq!(x(&mut memory, 3, 0), width);
    assert_eq!(x(&mut memory, 4, 1), x(&mut memory, 2, 1));
    // ScriptStringGetOrder: the Hebrew glyphs are drawn last, reversed
    // within their run (glyphs already in visual order).
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetOrder", &[ssa, 0xA00]), S_OK);
    let order: Vec<u32> = (0..5).map(|i| memory.read_u32(0xA00 + i * 4).unwrap()).collect();
    assert_eq!(order, [0, 1, 2, 3, 4]);
}

#[test]
fn a_selection_is_drawn_in_the_highlight_colours() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "abcd");
    let ssa = analyse_text(&ctx, &mut memory, hdc, len, SSA_GLYPHS, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 0, 0, 0, 0, 1, 3, 0]), S_OK);
    let highlight = gfx::rgb_to_colorref(gdi::sys_color(13));
    let (font, _) = ttfont::dc_font(&ctx, hdc).unwrap();
    let left = font.char_advance('a' as u32);
    let right = left + font.char_advance('b' as u32) + font.char_advance('c' as u32);
    let row: Vec<u32> = (0..320).map(|x| gdi(&ctx, &mut memory, "GetPixel", &[hdc, x, 1])).collect();
    assert_eq!(row[(left + 1) as usize], highlight);
    assert_eq!(row[(right - 1) as usize], highlight);
    assert_eq!(row[(right + 2) as usize], 0xFFFFFF);
    assert_eq!(row[0], 0xFFFFFF);
    // The DC's colours as they were.
    assert_eq!(gdi(&ctx, &mut memory, "GetBkMode", &[hdc]), 1);
}

#[test]
fn properties_layout_and_digits_through_the_calls() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetProperties", &[0x900, 0x904]), S_OK);
    assert_eq!(memory.read_u32(0x904), Some(82));
    let table = memory.read_u32(0x900).unwrap();
    let latin = memory.read_u32(table + 4).unwrap();
    assert_eq!(memory.read_bytes(latin, 8).unwrap(), properties(LATIN));
    assert_eq!(usp(&ctx, &mut memory, "ScriptGetProperties", &[0, 0]), E_INVALIDARG);
    // ScriptLayout of levels 0 1 1 0.
    let _ = memory.write_bytes(0xA00, &[0, 1, 1, 0]);
    assert_eq!(usp(&ctx, &mut memory, "ScriptLayout", &[4, 0xA00, 0xB00, 0xC00]), S_OK);
    assert_eq!((0..4).map(|i| memory.read_u32(0xB00 + i * 4).unwrap()).collect::<Vec<_>>(), [0, 2, 1, 3]);
    // ScriptIsComplex.
    let len = put_text(&mut memory, 0x1000, "Zażółć");
    assert_eq!(usp(&ctx, &mut memory, "ScriptIsComplex", &[0x1000, len, 1]), S_FALSE);
    let len = put_text(&mut memory, 0x1000, "שלום");
    assert_eq!(usp(&ctx, &mut memory, "ScriptIsComplex", &[0x1000, len, 1]), S_OK);
    // Digit substitution: English digits, nothing substituted.
    assert_eq!(usp(&ctx, &mut memory, "ScriptRecordDigitSubstitution", &[0x409, 0xD00]), S_OK);
    assert_eq!(memory.read_bytes(0xD00, 5).unwrap(), [9, 0, 9, 0, 1]);
    let _ = memory.write_u32(0xD10, 0xFFFF_FFFF);
    let _ = memory.write_u32(0xD20, 0xFFFF);
    assert_eq!(usp(&ctx, &mut memory, "ScriptApplyDigitSubstitution", &[0xD00, 0xD10, 0xD20]), S_OK);
    assert_eq!(memory.read_u32(0xD10), Some(0xFFFE_0009));
    assert_eq!(memory.read_u32(0xD20), Some(0xFEFF));
    assert_eq!(usp(&ctx, &mut memory, "ScriptRecordDigitSubstitution", &[0x409, 0]), E_POINTER);
}

#[test]
fn every_function_has_its_32_and_64_bit_entry() {
    use crate::win32::dlls::Dll;
    for name in [
        "ScriptStringAnalyse", "ScriptStringOut", "ScriptString_pSize", "ScriptString_pcOutChars", "ScriptString_pLogAttr", "ScriptStringCPtoX",
        "ScriptStringXtoCP", "ScriptStringGetLogicalWidths", "ScriptStringFree", "ScriptItemize", "ScriptShape", "ScriptPlace", "ScriptTextOut",
        "ScriptBreak", "ScriptCPtoX", "ScriptXtoCP", "ScriptGetCMap", "ScriptGetFontProperties", "ScriptGetProperties", "ScriptFreeCache",
        "ScriptIsComplex", "ScriptRecordDigitSubstitution", "ScriptApplyDigitSubstitution", "ScriptLayout", "ScriptGetLogicalWidths",
        "ScriptJustify", "ScriptCacheGetHeight",
    ] {
        assert!(DLL.arg_count32("USP10.dll", name).flatten().is_some(), "{name}");
        assert!(DLL.arg_count64("usp10.dll", &ImportName::ByName(name.into())).flatten().is_some(), "{name}");
    }
    assert_eq!(DLL.arg_count32("gdi32.dll", "ScriptItemize"), None);
}

#[test]
fn a_64_bit_program_gets_its_pointers_whole() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let hdc = dc(&ctx, &mut memory);
    let len = put_text(&mut memory, 0x1000, "Żółw");
    // SCRIPT_TABDEF and the analysis are pointers of 8 bytes.
    let _ = memory.write_u64(0x800, u64::MAX);
    let args: Vec<u64> = vec![u64::from(hdc), 0x1000, u64::from(len), 24, u64::from(u32::MAX), u64::from(SSA_GLYPHS), 0, 0, 0, 0, 0, 0, 0x800];
    let outcome = call(&ctx, &mut memory, "ScriptStringAnalyse", &args).unwrap();
    assert_eq!(outcome.wide, Some(0));
    let ssa = memory.read_u64(0x800).unwrap();
    assert!(ssa != 0 && ssa < 1 << 32);
    let size = call(&ctx, &mut memory, "ScriptString_pSize", &[ssa]).unwrap().wide.unwrap();
    assert_eq!(size, ssa);
    assert_eq!(memory.read_u32(size as u32).unwrap() as i32, extent(&ctx, &mut memory, hdc, len));
    // A SCRIPT_CACHE of 8 bytes.
    let _ = memory.write_u64(0x700, 0);
    assert_eq!(call(&ctx, &mut memory, "ScriptCacheGetHeight", &[u64::from(hdc), 0x700, 0x900]).unwrap().wide, Some(0));
    assert_ne!(memory.read_u64(0x700), Some(0));
}
