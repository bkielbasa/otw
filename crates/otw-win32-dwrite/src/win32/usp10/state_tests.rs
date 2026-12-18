//! #799: Unicode's full bidi algorithm in ScriptItemize (embeddings,
//! overrides, isolates, directional marks), SCRIPT_CONTROL's
//! fNeutralOverride, fNumericOverride, fInvertPreBoundDir,
//! fInvertPostBoundDir and fLinkStringBefore/After, ScriptStringAnalyse's
//! pbInClass, SSA_METAFILE, SSA_GCP and SSA_LAYOUTRTL (#805: a mirrored
//! DC's paragraph and drawing), SCRIPT_STATE's
//! fInhibitSymSwap, fCharShape, fInhibitLigate and fDisplayZWG in
//! ScriptShape, ScriptBreak's SCRIPT_ANALYSIS, and the item chain on a
//! raster font's DC: what the USP10 guest (scripts/guests/usp10.c) saw,
//! pinned without a program. Then paired brackets (rule N0, #806) and
//! fUseStandardBidi, and fArabicNumContext (#807).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::bidi::{self, Options};
use super::script::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

fn w(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn levels(text: &str, options: Options) -> Vec<u8> {
    bidi::resolve(&w(text), &options).levels
}

fn base(level: u8) -> Options {
    Options { base: level, ..Options::default() }
}

#[test]
fn without_explicit_codes_the_full_algorithm_is_the_analyzers() {
    for text in [
        "Hello world",
        "\u{5e9}\u{5dc}\u{5d5}\u{5dd} abc 123.",
        "abc \u{5d0}\u{5d1} 12-34 (x) !",
        "123-52\u{64a}\u{64f}\u{633}\u{627}\u{648}\u{650}\u{64a}71.",
        "\u{627}\u{644} 1/2 $5 %",
        "a\u{301} \u{5d0}\u{5b0} e\t\u{5d1}\n c",
        "+1 -2 a+b",
    ] {
        for rtl in [false, true] {
            for legacy in [false, true] {
                let options = Options { base: u8::from(rtl), legacy, ..Options::default() };
                assert_eq!(bidi::resolve(&w(text), &options).levels, analyzer::bidi_resolve(&w(text), rtl, legacy).levels, "{text:?} rtl {rtl} legacy {legacy}");
                assert_eq!(bidi::resolve(&w(text), &options).strengths, analyzer::bidi_strengths(&w(text), legacy), "{text:?}");
            }
        }
    }
}

#[test]
fn embeddings_raise_their_text_and_overrides_set_its_direction() {
    // a RLE b c PDF d: b and c in an embedding at level 1, left to right
    // letters there at 2; the codes at their neighbours' levels.
    assert_eq!(levels("a\u{202b}b c\u{202c}d", base(0)), [0, 0, 2, 2, 2, 2, 0]);
    // LRE in a right-to-left paragraph: level 2.
    assert_eq!(levels("\u{5d0}\u{202a}\u{5d1}\u{202c}", base(1)), [1, 1, 3, 1]);
    // RLO: Latin letters right to left, overridden.
    let r = bidi::resolve(&w("\u{202e}abc\u{202c}"), &base(0));
    assert_eq!(r.levels, [0, 1, 1, 1, 0]);
    assert_eq!(r.overridden, [false, true, true, true, false]);
    // LRO in a right-to-left paragraph: Hebrew at 2.
    assert_eq!(levels("\u{202d}\u{5d0}\u{5d1}\u{202c}", base(1)), [1, 2, 2, 1]);
    // An unmatched PDF does nothing.
    assert_eq!(levels("ab\u{202c}c", base(0)), [0, 0, 0, 0]);
    // fOverrideDirection: the paragraph overridden until an embedding.
    let r = bidi::resolve(&w("\u{5d0}1\u{202a}\u{5d1}"), &Options { override_direction: true, ..base(0) });
    assert_eq!(r.levels, [0, 0, 0, 3]);
    assert_eq!(r.overridden, [true, true, false, false]);
}

#[test]
fn isolates_are_resolved_on_their_own_and_neutral_outside() {
    // a ␠ RLI b PDI ␠ c: b at 2 inside; the isolate's codes and the
    // spaces between a and c left to right.
    assert_eq!(levels("a \u{2067}b\u{2069} c", base(0)), [0, 0, 0, 2, 0, 0, 0]);
    // FSI takes its direction from the first strong letter inside.
    assert_eq!(levels("x\u{2068}\u{5d0}\u{2069}y", base(0)), [0, 0, 1, 0, 0]);
    assert_eq!(levels("x\u{2068}a\u{2069}y", base(0)), [0, 0, 2, 0, 0]);
    // An embedding would let the Hebrew outside reach in; the isolate
    // keeps the number beside it at the paragraph's side.
    assert_eq!(levels("\u{5d0} \u{2066}1\u{2069}", base(0)), [1, 0, 0, 2, 0]);
    // LRM and RLM are strong.
    assert_eq!(levels("\u{5d0}!\u{200e}", base(0)), [1, 0, 0]);
    assert_eq!(levels("\u{5d0}!\u{200f}", base(0)), [1, 1, 1]);
}

#[test]
fn neutral_and_numeric_overrides_lock_them_in_their_embeddings_direction() {
    assert_eq!(levels("\u{5d0} \u{5d1}", base(0)), [1, 1, 1]);
    assert_eq!(levels("\u{5d0} \u{5d1}", Options { neutral_override: true, ..base(0) }), [1, 0, 1]);
    assert_eq!(levels("\u{5d0} 12", base(0)), [1, 1, 2, 2]);
    assert_eq!(levels("\u{5d0} 12", Options { numeric_override: true, ..base(0) }), [1, 0, 0, 0]);
}

#[test]
fn inverted_bounds_put_the_opposite_direction_before_and_after() {
    assert_eq!(levels("!\u{5d0}", base(0)), [0, 1]);
    assert_eq!(levels("!\u{5d0}", Options { invert_pre: true, ..base(0) }), [1, 1]);
    assert_eq!(levels("\u{5d0}!", base(0)), [1, 0]);
    assert_eq!(levels("\u{5d0}!", Options { invert_post: true, ..base(0) }), [1, 1]);
    // In a right-to-left paragraph the opposite is left to right.
    assert_eq!(levels("!a", Options { invert_pre: true, ..base(1) }), [2, 2]);
}

#[test]
fn getcharacterplacement_classes_replace_the_characters() {
    // GCPCLASS_HEBREW on Latin letters: right to left.
    assert_eq!(levels("ab", Options { classes: Some(vec![2, 2]), ..base(0) }), [1, 1]);
    // GCPCLASS_LATINNUMBER: a number.
    assert_eq!(levels("\u{5d0}x", Options { classes: Some(vec![0, 5]), ..base(0) }), [1, 2]);
    // GCPCLASS_PREBOUNDRTL / POSTBOUNDRTL on the first / last character.
    assert_eq!(levels("!\u{5d0}", Options { classes: Some(vec![0x40, 0]), ..base(0) }), [1, 1]);
    assert_eq!(levels("\u{5d0}!", Options { classes: Some(vec![0, 0x10]), ..base(0) }), [1, 1]);
}

fn control(bits: u32) -> Controls {
    Controls { control: Some(bits), state: Some(0) }
}

/// Each code unit's item level.
fn item_levels(text: &str, controls: &Controls, classes: Option<&[u8]>) -> Vec<u8> {
    let t = w(text);
    let items = itemize_classes(&t, controls, classes);
    (0..t.len()).map(|i| items.iter().rev().find(|it| it.pos <= i).unwrap().analysis.level()).collect()
}

#[test]
fn itemize_follows_embeddings_overrides_and_isolates() {
    assert_eq!(item_levels("a\u{202b}b\u{202c}c", &control(0), None), [0, 0, 2, 2, 0]);
    let items = itemize_with(&w("\u{202e}ab\u{202c}"), &control(0));
    let ab = items.iter().rev().find(|it| it.pos <= 1).unwrap().analysis;
    assert!(ab.rtl() && ab.override_direction() && ab.level() == 1, "{ab:?}");
    assert_eq!(item_levels("a \u{2067}b\u{2069} c", &control(0), None), [0, 0, 0, 2, 0, 0, 0]);
    // Without SCRIPT_CONTROL and SCRIPT_STATE: no bidi algorithm, as
    // before.
    assert!(itemize_with(&w("a\u{202b}b\u{202c}c"), &Controls::default()).iter().all(|it| it.analysis.level() == 0));
}

#[test]
fn itemize_takes_the_overrides_bounds_and_classes() {
    const NEUTRAL: u32 = 1 << 21;
    const NUMERIC: u32 = 1 << 22;
    const PRE: u32 = 1 << 17;
    assert_eq!(item_levels("\u{5d0} \u{5d1}", &control(NEUTRAL), None), [1, 0, 1]);
    // A number fNumericOverride locks stays at the paragraph's level (not
    // raised to 2).
    assert_eq!(item_levels("\u{5d0} 12", &control(0), None), [1, 1, 2, 2]);
    assert_eq!(item_levels("\u{5d0} 12", &control(NUMERIC), None), [1, 0, 0, 0]);
    assert_eq!(item_levels("!\u{5d0}", &control(PRE), None), [1, 1]);
    assert_eq!(item_levels("ab", &control(0), Some(&[2, 2])), [1, 1]);
}

#[test]
fn link_string_before_and_after_mark_the_first_and_last_items() {
    const BEFORE: u32 = 1 << 19;
    const AFTER: u32 = 1 << 20;
    let items = itemize_with(&w("ab \u{644}"), &control(BEFORE | AFTER));
    assert!(items.len() >= 2);
    assert!(items[0].analysis.link_before() && !items[0].analysis.link_after());
    assert!(items.last().unwrap().analysis.link_after() && !items.last().unwrap().analysis.link_before());
    // Without control: neither.
    assert!(itemize_with(&w("ab"), &Controls::default()).iter().all(|it| !it.analysis.link_before() && !it.analysis.link_after()));
    // A lone lam joined to the text before it is final, to the text after
    // it initial, to both medial.
    use super::arabic::{forms_linked, Form};
    assert_eq!(forms_linked(&w("\u{644}"), false, false), [Form::Isol]);
    assert_eq!(forms_linked(&w("\u{644}"), true, false), [Form::Fina]);
    assert_eq!(forms_linked(&w("\u{644}"), false, true), [Form::Init]);
    assert_eq!(forms_linked(&w("\u{644}"), true, true), [Form::Medi]);
    // Alef joins only the letter before it.
    assert_eq!(forms_linked(&w("\u{627}"), false, true), [Form::Isol]);
}

fn with_bit(analysis: Analysis, bit: u32) -> Analysis {
    Analysis(analysis.0 | 1 << bit)
}

fn glyph(_: usize, code: u32) -> LinkedGlyph {
    LinkedGlyph { font: 0, glyph: code as u16, visible: true }
}

#[test]
fn inhibit_sym_swap_keeps_brackets_unmirrored() {
    let rtl = Analysis::new(HEBREW, true, 1);
    let ids = |a: Analysis| shape(&w("\u{5d0}(\u{5d1}"), a, 3, glyph).glyphs.iter().map(|g| g.glyph).collect::<Vec<_>>();
    assert_eq!(ids(rtl), [0x5D1, 0x29, 0x5D0]);
    assert_eq!(ids(with_bit(rtl, 22)), [0x5D1, 0x28, 0x5D0]);
    assert!(with_bit(rtl, 22).inhibit_sym_swap() && !with_bit(rtl, 22).mirrors());
}

#[test]
fn char_shape_changes_nothing() {
    // SCRIPT_STATE: fCharShape "Not implemented".
    let a = Analysis::new(ARABIC, true, 1);
    let text = w("\u{fe8d}\u{fedf}");
    assert_eq!(shape(&text, with_bit(a, 23), 3, glyph), shape(&text, a, 3, glyph));
    assert!(with_bit(a, 23).char_shape());
}

#[test]
fn inhibit_ligate_drops_arabic_and_hebrew_ligatures() {
    use super::shaping::{plan_with, Options as ShapeOptions};
    let tags = |s: u16, inhibit: bool| plan_with(s, &w("\u{633}\u{644}\u{627}"), &[], ShapeOptions { inhibit_ligate: inhibit, ..Default::default() }).0.iter().map(|f| f.0).collect::<Vec<_>>();
    assert!(tags(ARABIC, false).contains(b"rlig") && tags(ARABIC, false).contains(b"liga"));
    assert!(!tags(ARABIC, true).contains(b"rlig") && !tags(ARABIC, true).contains(b"liga"));
    assert!(tags(ARABIC, true).contains(b"init"), "the joining forms stay");
    assert!(!tags(HEBREW, true).contains(b"liga"));
    // Latin's ligatures are not Arabic's or Hebrew's.
    assert!(tags(LATIN, true).contains(b"liga"));
    let options = ShapeOptions::of(with_bit(with_bit(Analysis::new(ARABIC, true, 1), 25), 12));
    assert!(options.inhibit_ligate && options.link_before && !options.link_after);
}

#[test]
fn display_zwg_shows_the_zero_width_characters() {
    let a = Analysis::new(LATIN, false, 0);
    let text = w("a\u{200d}b\t");
    let plain = display_zero_width(shape(&text, a, 3, glyph), &text, a, |c| c as u16);
    assert_eq!(plain.visattrs[1] & ZERO_WIDTH, ZERO_WIDTH);
    let shown = display_zero_width(shape(&text, with_bit(a, 26), 3, glyph), &text, with_bit(a, 26), |c| c as u16);
    assert_eq!((shown.glyphs[1].glyph, shown.visattrs[1] & ZERO_WIDTH), (0x200D, 0));
    assert_eq!(shown.visattrs[3] & ZERO_WIDTH, ZERO_WIDTH, "a tab stays blank");
}

#[test]
fn script_break_follows_the_items_script() {
    const INVALID: u8 = 16;
    // Devanagari ksha (ka, virama, ssa): one cluster, one caret stop.
    let ksha = w("\u{915}\u{94d}\u{937}");
    let deva = script_break_for(&ksha, Analysis::new(DEVANAGARI, false, 0));
    assert_eq!(deva.iter().map(|a| a & LA_CHAR_STOP).collect::<Vec<_>>(), [LA_CHAR_STOP, 0, 0]);
    let latin = script_break_for(&ksha, Analysis::new(LATIN, false, 0));
    assert_eq!(latin[2] & LA_CHAR_STOP, LA_CHAR_STOP, "no script rules without the script");
    // Thai: a vowel sign with nothing to sit on is invalid.
    let thai = Analysis::new(THAI, false, 0);
    assert_eq!(script_break_for(&w("\u{e34}"), thai)[0] & INVALID, INVALID);
    assert_eq!(script_break_for(&w(" \u{e34}"), thai)[1] & INVALID, INVALID);
    assert_eq!(script_break_for(&w("\u{e01}\u{e34}"), thai)[1] & INVALID, 0);
}

// ── Calls ──

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn usp(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "USP10.dll", name, args) as u32
}

/// A memory DC with a white 320×40 bitmap and `face` at -16.
fn dc(ctx: &ApiContext, memory: &mut Sparse, face: &str) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, 320, 40]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, 320, 40, 0x00FF_0062]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-16i32).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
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

fn segoe_present() -> bool {
    let ok = crate::win32::fonts::db().family_index("Selawik").is_some();
    if !ok {
        eprintln!("skipping: the fonts folder lacks Selawik");
    }
    ok
}

/// ScriptStringAnalyse of the text at 0x1000 (pbInClass at `classes`).
fn analyse(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32, classes: u32) -> u32 {
    let hr = usp(ctx, memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS | flags, 0, 0, 0, 0, 0, classes, 0x800]);
    assert_eq!(hr, S_OK);
    memory.read_u32(0x800).unwrap()
}

fn width(ctx: &ApiContext, memory: &mut Sparse, ssa: u32) -> i32 {
    let size = usp(ctx, memory, "ScriptString_pSize", &[ssa]);
    memory.read_u32(size).unwrap() as i32
}

#[test]
fn ssa_metafile_writes_the_items_as_textoutw_draws_them() {
    if !segoe_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let (a, b) = (dc(&ctx, &mut memory, "Segoe UI"), dc(&ctx, &mut memory, "Segoe UI"));
    let len = put_text(&mut memory, 0x1000, "Hello, world");
    gdi(&ctx, &mut memory, "TextOutW", &[a, 4, 8, 0x1000, len]);
    let ssa = analyse(&ctx, &mut memory, b, len, SSA_METAFILE, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    let pa = pixels(&ctx, &mut memory, a);
    assert!(pa.iter().any(|&p| p != 0xFFFFFF));
    assert_eq!(pa, pixels(&ctx, &mut memory, b));
    // The runs: each item's characters at their widths, a right-to-left
    // item's reversed.
    let runs = |s: &mut StringAnalysis| metafile_runs(s);
    let got = ctx.shared.borrow_mut().ext.get_mut::<State>().strings.get_mut(&ssa).map(runs).unwrap();
    assert_eq!(got.iter().flat_map(|r| r.0.iter().copied()).collect::<Vec<u16>>(), w("Hello, world"));
}

#[test]
fn ssa_gcp_and_ssa_layoutrtl_leave_left_to_right_text_as_it_is() {
    // (SSA_LAYOUTRTL makes the paragraph right to left, #805: Latin
    // letters alone are drawn as they were.)
    if !segoe_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let (a, b) = (dc(&ctx, &mut memory, "Segoe UI"), dc(&ctx, &mut memory, "Segoe UI"));
    let len = put_text(&mut memory, 0x1000, "Plain text");
    let plain = analyse(&ctx, &mut memory, a, len, 0, 0);
    let flagged = analyse(&ctx, &mut memory, b, len, SSA_GCP | SSA_LAYOUTRTL, 0);
    assert_eq!(width(&ctx, &mut memory, plain), width(&ctx, &mut memory, flagged));
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[plain, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[flagged, 4, 8, 0, 0, 0, 0, 0]), S_OK);
    assert_eq!(pixels(&ctx, &mut memory, a), pixels(&ctx, &mut memory, b));
}

#[test]
fn a_mirrored_layout_turns_ssa_rtls_meaning_round() {
    // #805: "SSA_RTL ... in combination with the layout of the device
    // context": right to left is a mirrored DC's own direction.
    assert_eq!(paragraph_level(0, false), 0);
    assert_eq!(paragraph_level(SSA_RTL, false), 1);
    assert_eq!(paragraph_level(SSA_LAYOUTRTL, false), 1);
    assert_eq!(paragraph_level(SSA_LAYOUTRTL | SSA_RTL, false), 0);
    assert_eq!(paragraph_level(0, true), 1, "the DC's LAYOUT_RTL");
    assert_eq!(paragraph_level(SSA_RTL, true), 0);
    assert_eq!(paragraph_level(SSA_LAYOUTRTL, true), 1, "the flag and the DC say one thing");
    // A part of a string 100 wide drawn from 20: 10 from its visual left
    // and 30 wide.
    assert_eq!(part_left(false, 20, 100, 10, 30), 30);
    assert_eq!(part_left(true, 20, 100, 10, 30), 80, "logical [80, 110): the mirrored DC shows it 10 from the left");
}

#[test]
fn ssa_layoutrtl_orders_mixed_text_as_ssa_rtl_does() {
    if !segoe_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let len = put_text(&mut memory, 0x1000, "ab \u{5d0}\u{5d1}");
    let drawn = |memory: &mut Sparse, flags: u32| {
        let hdc = dc(&ctx, memory, "Segoe UI");
        let ssa = analyse(&ctx, memory, hdc, len, flags, 0);
        assert_eq!(usp(&ctx, memory, "ScriptStringOut", &[ssa, 4, 8, 0, 0, 0, 0, 0]), S_OK);
        pixels(&ctx, memory, hdc)
    };
    let (plain, rtl, layout, both) = (drawn(&mut memory, 0), drawn(&mut memory, SSA_RTL), drawn(&mut memory, SSA_LAYOUTRTL), drawn(&mut memory, SSA_LAYOUTRTL | SSA_RTL));
    assert!(plain != rtl, "the Hebrew first in a right-to-left paragraph");
    assert!(layout == rtl, "SSA_LAYOUTRTL: right to left");
    assert!(both == plain, "with SSA_RTL: left to right");
}

/// #805, and as Windows draws it (#828: the MIRROR guest on Windows
/// Server 2022 and 2025, runs 50310332519 and 50311576625): the string
/// is not reflected, drawn where TextOut puts a run (from TA_RIGHT's
/// point at the DC's width it is the unmirrored picture one to the
/// left). The selection's rectangle is not over the selected characters:
/// it is where an unmirrored DC has it from the reference point,
/// mirrored as a rectangle ([2, 7) at 19..52 unmirrored was 147..180 of
/// 200 mirrored), and off the DC from TA_RIGHT's point at its width.
#[test]
fn script_string_out_on_a_mirrored_dc_draws_the_string_unreflected_and_its_selection_at_the_mirror_image() {
    if !segoe_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let len = put_text(&mut memory, 0x1000, "Hello world");
    let highlight = gfx::rgb_to_colorref(gdi::sys_color(13));
    let span = |shot: &[u32]| {
        let xs: Vec<usize> = shot.iter().enumerate().filter(|(_, &p)| p == highlight).map(|(i, _)| i % 320).collect();
        xs.iter().min().copied().zip(xs.iter().max().copied())
    };
    let drawn = |memory: &mut Sparse, layout: u32, align: u32, x: u32, selection: (u32, u32)| {
        let hdc = dc(&ctx, memory, "Segoe UI");
        gdi(&ctx, memory, "SetLayout", &[hdc, layout]);
        gdi(&ctx, memory, "SetTextAlign", &[hdc, align]);
        let ssa = analyse(&ctx, memory, hdc, len, 0, 0);
        assert_eq!(usp(&ctx, memory, "ScriptStringOut", &[ssa, x, 8, 0, 0, selection.0, selection.1, 0]), S_OK);
        gdi(&ctx, memory, "SetLayout", &[hdc, 0]);
        pixels(&ctx, memory, hdc)
    };
    // The string alone: unmirrored at 0; mirrored with TA_RIGHT at 319,
    // whose mirrored point is the device's 0: one picture.
    let expected = drawn(&mut memory, 0, 0, 0, (0, 0));
    assert!(expected.iter().any(|&p| p != 0xFFFFFF));
    assert!(drawn(&mut memory, 1, 2, 319, (0, 0)) == expected, "the same picture: not reflected");
    // The selection.
    let (left, right) = span(&drawn(&mut memory, 0, 0, 0, (2, 7))).expect("highlighted");
    assert!(left > 0 && right > left);
    let mirrored = drawn(&mut memory, 1, 0, 0, (2, 7));
    assert_eq!(span(&mirrored), Some((319 - right, 319 - left)), "the unmirrored rectangle's mirror image");
    assert_eq!(span(&drawn(&mut memory, 1, 2, 320, (2, 7))), None, "from the point at the DC's width: off it");
    assert_eq!(selection_span(0, 19, 34), (19, 53));
    assert_eq!(selection_span(200, 19, 34), (219, 253), "whatever the alignment");
}

#[test]
fn pbinclass_makes_latin_letters_right_to_left() {
    if !segoe_present() {
        return;
    }
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let a = dc(&ctx, &mut memory, "Segoe UI");
    let len = put_text(&mut memory, 0x1000, "abc");
    let _ = memory.write_bytes(0x1800, &[2, 2, 2]);
    let ssa = analyse(&ctx, &mut memory, a, len, 0, 0x1800);
    let total = width(&ctx, &mut memory, ssa);
    // ScriptStringCPtoX(ssa, 0, FALSE): 'a''s leading edge is the right.
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 0, 0, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900).unwrap() as i32, total);
    let ssa = analyse(&ctx, &mut memory, a, len, 0, 0);
    assert_eq!(usp(&ctx, &mut memory, "ScriptStringCPtoX", &[ssa, 0, 0, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900), Some(0), "without the classes: left to right");
}

#[test]
fn the_item_chain_on_a_raster_font_uses_its_characters() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let (a, b) = (dc(&ctx, &mut memory, "Segoe UI"), dc(&ctx, &mut memory, "Segoe UI"));
    let system = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
    gdi(&ctx, &mut memory, "SelectObject", &[a, system]);
    gdi(&ctx, &mut memory, "SelectObject", &[b, system]);
    let text = "Raster Ok";
    let len = put_text(&mut memory, 0x1000, text);
    let _ = memory.write_bytes(0x3000, text.as_bytes());
    assert_eq!(usp(&ctx, &mut memory, "ScriptItemize", &[0x1000, len, 8, 0, 0, 0x2000, 0x2100]), S_OK);
    let items = memory.read_u32(0x2100).unwrap();
    gdi(&ctx, &mut memory, "TextOutA", &[a, 4, 8, 0x3000, len]);
    let _ = memory.write_u32(0x2200, 0);
    let mut x = 4;
    let mut total = 0;
    for k in 0..items {
        let start = memory.read_u32(0x2000 + k * 8).unwrap();
        let end = memory.read_u32(0x2000 + (k + 1) * 8).unwrap();
        let psa = 0x2004 + k * 8;
        let n = end - start;
        assert_eq!(usp(&ctx, &mut memory, "ScriptShape", &[b, 0x2200, 0x1000 + start * 2, n, 32, psa, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK);
        assert_ne!(memory.read_u32(psa).unwrap() & 1 << 15, 0, "ScriptShape sets fNoGlyphIndex");
        let glyphs: Vec<u16> = memory.read_bytes(0x2300, n as usize * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(glyphs, w(&text[start as usize..end as usize]), "the glyphs are the characters");
        // ScriptPlace without a DC: from the cache's DC.
        assert_eq!(usp(&ctx, &mut memory, "ScriptPlace", &[0, 0x2200, 0x2300, n, 0x2500, psa, 0x2700, 0x2800, 0x2900]), S_OK);
        let w: i32 = (0..n).map(|i| memory.read_u32(0x2700 + i * 4).unwrap() as i32).sum();
        assert_eq!(usp(&ctx, &mut memory, "ScriptTextOut", &[b, 0x2200, x as u32, 8, 0, 0, psa, 0, 0, 0x2300, n, 0x2700, 0, 0x2800]), S_OK);
        x += w;
        total += w;
    }
    gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[a, 0x3000, len, 0x900]);
    assert_eq!(Some(total as u32), memory.read_u32(0x900), "GetTextExtentPoint32's width");
    let pa = pixels(&ctx, &mut memory, a);
    assert!(pa.iter().any(|&p| p != 0xFFFFFF));
    assert_eq!(pa, pixels(&ctx, &mut memory, b), "TextOutA's pixels");
    assert_eq!(usp(&ctx, &mut memory, "ScriptCacheGetHeight", &[0, 0x2200, 0x900]), S_OK);
    assert_eq!(memory.read_u32(0x900), Some(16), "the System font's cell");
}

// ── #806: paired brackets (UAX #9 N0, BD14-BD16) and fUseStandardBidi ──

/// UAX #9's notation: capital letters are right-to-left (Hebrew letters
/// from U+05D0 here), the rest as they are.
fn hebrew_caps(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_uppercase() { char::from_u32(0x5D0 + (c as u32 - 'A' as u32)).unwrap() } else { c }).collect()
}

/// The text shown at these levels (L2's reversal, L4's mirrored brackets
/// at odd levels), Hebrew letters back as capitals.
fn display(text: &str, levels: &[u8]) -> String {
    let chars: Vec<char> = text.chars().collect();
    let (order, _) = layout(levels);
    order
        .iter()
        .map(|&i| {
            let c = chars[i];
            let c = if levels[i] & 1 != 0 { char::from_u32(analyzer::mirrored(c as u32)).unwrap() } else { c };
            if (0x5D0..=0x5EA).contains(&(c as u32)) {
                char::from_u32('A' as u32 + (c as u32 - 0x5D0)).unwrap()
            } else {
                c
            }
        })
        .collect()
}

fn with_brackets(level: u8) -> Options {
    Options { base: level, brackets: true, ..Options::default() }
}

/// BidiCharacterTest.txt's form: the text (capitals right to left), the
/// paragraph's level, each character's resolved level, the display.
#[test]
fn bracket_pairs_resolve_as_uax9_examples() {
    for (text, base, want_levels, want_display) in [
        // UAX #9 N0's examples, in a right-to-left paragraph. 1: the
        // outer pair has R inside; the inner pair only L, and CD before
        // it, so R.
        ("AB(CD[&ef]!)gh", 1, &[1, 1, 1, 1, 1, 1, 1, 2, 2, 1, 1, 1, 2, 2][..], "gh(![ef&]DC)BA"),
        // 2: L and R inside, R the embedding's direction.
        ("smith (fabrikam ARABIC) HEBREW", 1, &[2, 2, 2, 2, 2, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1][..], "WERBEH (CIBARA fabrikam) smith"),
        // 3: only L inside, L before it: the pair is L.
        ("ARABIC book(s)", 1, &[1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2][..], "book(s) CIBARA"),
        // Hebrew with "(abc)" in a left-to-right paragraph: the pair has
        // L inside, the paragraph's direction.
        ("AB (abc) CD", 0, &[1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1][..], "BA (abc) DC"),
        // Nested "[x(y)z]" in a right-to-left paragraph after Latin: both
        // pairs L (L inside, L before), so ']' too.
        ("A ab [x(y)z] B", 1, &[1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1][..], "B ab [x(y)z] A"),
        // Hebrew in brackets in a left-to-right paragraph after Hebrew:
        // the pair is R, ')' with it.
        ("AB(CD)ab", 0, &[1, 1, 1, 1, 1, 1, 0, 0][..], "(DC)BAab"),
        // No strong text inside: the pair stays neutral (N1).
        ("A(!)a", 0, &[1, 0, 0, 0, 0][..], "A(!)a"),
        // Crossed brackets: ')' pairs with '(' (the '[' between them
        // dropped, BD16) and ']' with nothing; D inside makes the pair R.
        ("ab(c[D)E]", 1, &[2, 2, 1, 2, 1, 1, 1, 1, 1][..], "[E(D]c)ab"),
    ] {
        let t = hebrew_caps(text);
        let got = levels(&t, with_brackets(base));
        assert_eq!(got, want_levels, "{text:?} levels");
        assert_eq!(display(&t, &got), want_display, "{text:?} display");
    }
}

#[test]
fn bracket_pairing_follows_bd16() {
    // U+2329 pairs with U+3009 (canonical equivalents of U+3008/9).
    assert_eq!(levels(&hebrew_caps("A\u{2329}B\u{3009}a"), with_brackets(0)), [1, 1, 1, 1, 0]);
    assert_eq!(bidi::bracket(0x28), Some((0x29, true)));
    assert_eq!(bidi::bracket(0x5D), Some((0x5B, false)));
    assert_eq!(bidi::bracket(0xFD3E), None, "ornate parentheses do not pair");
    assert!(bidi::has_bracket(&w("x(")) && !bidi::has_bracket(&w("x)")));
    // A mark after a bracket that changed follows it: Hebrew "A(B)" then
    // a combining acute after ')' and Latin: the acute R with ')'.
    assert_eq!(levels(&hebrew_caps("A(B)\u{301}a"), with_brackets(0)), [1, 1, 1, 1, 1, 0]);
    assert_eq!(levels(&hebrew_caps("A(B)\u{301}a"), base(0)), [1, 1, 1, 0, 0, 0]);
    // Past 63 open brackets BD16 stops: no pairs.
    let deep = hebrew_caps(&format!("A{}B)a", "(".repeat(64)));
    let got = levels(&deep, with_brackets(0));
    assert_eq!(got[got.len() - 2], 0, "the ')' stays neutral");
    let shallow = hebrew_caps(&format!("A{}B)a", "(".repeat(63)));
    let got = levels(&shallow, with_brackets(0));
    assert_eq!(got[got.len() - 2], 1, "the ')' pairs");
    // An overridden bracket (no longer ON) is no bracket: ')' is left
    // alone, between B and a at the paragraph's level.
    assert_eq!(levels(&hebrew_caps("A\u{202d}(\u{202c}B)a"), with_brackets(0)), [1, 1, 2, 2, 1, 0, 0]);
}

#[test]
fn itemize_pairs_brackets_unless_use_standard_bidi() {
    const STANDARD: u32 = 1 << 25;
    let rtl = |bits: u32| Controls { control: Some(bits), state: Some(1) };
    let text = hebrew_caps("A ab [x(y)z] B");
    // The ']' at 11: L with its pair (level 2); fUseStandardBidi: between
    // 'z' and Hebrew, the paragraph's (1).
    assert_eq!(item_levels(&text, &rtl(0), None), [1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1]);
    assert_eq!(item_levels(&text, &rtl(STANDARD), None), [1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1]);
    let book = hebrew_caps("ARABIC book(s)");
    assert_eq!(item_levels(&book, &rtl(0), None)[13], 2);
    assert_eq!(item_levels(&book, &rtl(STANDARD), None)[13], 1);
    // Without brackets the itemizer's levels are the analyzer's as before.
    assert_eq!(item_levels(&hebrew_caps("AB ab"), &rtl(0), None), item_levels(&hebrew_caps("AB ab"), &rtl(STANDARD), None));
}

// ── #807: fArabicNumContext ──

const ARABIC_NUM_CONTEXT: u16 = 1 << 11;

#[test]
fn arabic_num_context_makes_leading_digits_arabic_numbers() {
    let arabic = Options { arabic_context: true, ..base(1) };
    // "12$" in a right-to-left paragraph: European digits keep '$' (ET)
    // with them; as Arabic numbers (W2) '$' is neutral, right to left.
    assert_eq!(levels("12$", base(1)), [2, 2, 2]);
    assert_eq!(levels("12$", arabic.clone()), [2, 2, 1]);
    // Only before the first strong letter: after Latin they are European.
    assert_eq!(levels("a 12$", Options { arabic_context: true, ..base(0) }), [0, 0, 0, 0, 0]);
    // "1-2": '-' joins European digits (W4), not Arabic numbers.
    assert_eq!(levels("1-2", base(1)), [2, 2, 2]);
    assert_eq!(levels("1-2", arabic), [2, 1, 2]);
    // ScriptItemize with fArabicNumContext.
    let state = |extra: u16| Controls { control: Some(0), state: Some(1 | extra) };
    assert_eq!(item_levels("12$", &state(0), None), [2, 2, 2]);
    assert_eq!(item_levels("12$", &state(ARABIC_NUM_CONTEXT), None), [2, 2, 1]);
}

#[test]
fn arabic_num_context_starts_context_digits_in_arabic() {
    const CONTEXT_DIGITS: u32 = 1 << 16;
    const DIGIT_SUBSTITUTE: u16 = 1 << 8;
    let scripts = |state: u16| {
        itemize_with(&w("12 ab 34"), &Controls { control: Some(CONTEXT_DIGITS), state: Some(state) }).iter().map(|it| (it.pos, it.analysis.script())).collect::<Vec<_>>()
    };
    // Without it the first digits take the default language's (neutral:
    // European); with it Arabic's; after Latin text, Latin's again.
    assert_eq!(scripts(DIGIT_SUBSTITUTE)[0], (0, NUMERIC));
    let arabic = scripts(DIGIT_SUBSTITUTE | ARABIC_NUM_CONTEXT);
    assert_eq!(arabic[0], (0, ARABIC_NUMERIC));
    assert_eq!(arabic.last().unwrap().1, NUMERIC);
    // Without fContextDigits uDefaultLanguage still decides.
    let plain = itemize_with(&w("12"), &Controls { control: Some(0), state: Some(DIGIT_SUBSTITUTE | ARABIC_NUM_CONTEXT) });
    assert_eq!(plain[0].analysis.script(), NUMERIC);
}
