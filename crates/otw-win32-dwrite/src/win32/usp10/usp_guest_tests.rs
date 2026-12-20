//! The USP guest's checks (scripts/guests/usp10.c, #718 and the issues after it), with the guest's own strings and tables, through the calls a program makes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::gdi_support::*;
use crate::win32::nt6::testing::Sparse;

// ── The USP guest (scripts/guests/usp10.c, #718 and the issues after
// it): what USP.EXE and USP32.EXE checked in the headless runner and on
// Windows (scripts/windows-oracle/guests.py: runs 50343763129 and
// 50375896949 pass every check), with the guest's own strings and
// tables, through the calls a program makes. The tests above and in
// `tests`, `state_tests` and `opentype_tests` hold the rest of it. ──

/// The guest's four lines: Polish, Japanese, emoji, and all three.
const USP_LINES: [&str; 4] = ["Zażółć gęślą jaźń", "日本語のテキスト", "Emoji \u{1F600}\u{1F44D} ok", "Żółw 漢字 \u{1F600}"];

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
