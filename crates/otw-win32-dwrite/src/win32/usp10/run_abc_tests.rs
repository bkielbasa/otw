//! ScriptPlace's ABC of a TrueType run (#1398):
//! `testdata/usp1398-windows.txt` is what scripts/windows-oracle/usp1289.c
//! printed with `usp1289.exe 1398 N`, each case in a process of its own,
//! on Windows Server 2025 (run 51097639698; Server 2022 the same but two
//! GetCharABCWidthsI and GetCharABCWidthsW numbers of Times New Roman
//! italic): Arial and Times New Roman, regular and italic, at -11, -16
//! and -32, in MM_TEXT, window 2 viewport 3, window 3 viewport 2 and
//! under a world transform of 2; for 18 strings chosen for their
//! bearings ("Ab cd", "f", "fj", "jf", "Tj", " a ", "W.", "/\",
//! "  Ab  ", Hebrew, a combining mark, ...), each item with
//! fLogicalOrder off and on, shaped and placed with a fresh cache: the
//! glyphs, advances, offsets, ScriptPlace's ABC, each glyph's
//! ScriptGetGlyphABCWidth and GetCharABCWidthsI; then each character's
//! GetCharABCWidthsW and GetCharABCWidthsFloatW and ScriptStringAnalyse's
//! size and logical widths.
//!
//! What it shows: the run's ABC is the logically first glyph's A and the
//! logically last glyph's C as ScriptGetGlyphABCWidth gives them, B the
//! rest of the advances' sum, in all 2016 runs (`run_abc`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::gdi_support::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/usp1398-windows.txt");

const STRINGS: [(&str, &str); 18] = [
    ("abcd", "Ab cd"),
    ("f", "f"),
    ("fj", "fj"),
    ("jf", "jf"),
    ("Tj", "Tj"),
    ("sas", " a "),
    ("A", "A"),
    ("Wdot", "W."),
    ("slashes", "/\\"),
    ("spaced", "  Ab  "),
    ("j", "j"),
    ("T", "T"),
    ("fff", "fff"),
    ("hebrew", "\u{5e9}\u{5dc}\u{5d5}\u{5dd}"),
    ("hebj", "\u{5d3}\u{5da}"),
    ("mark", "e\u{301}"),
    // usp1289.c's L"Ta\x0301f" is "Ta" U+301F: C's \x takes every hex
    // digit after it, the f too (Windows' lines: two items, the second
    // `hani`, eScript 22).
    ("markmid", "Ta\u{301f}"),
    ("Vy", "Vyf"),
];

/// A run of the probe: (string, fLogicalOrder, item, fRTL, advances,
/// ABC, each glyph's ScriptGetGlyphABCWidth).
#[derive(Debug)]
struct Run {
    name: String,
    logical: bool,
    item: usize,
    rtl: bool,
    adv: Vec<i32>,
    abc: [i32; 3],
    gabc: Vec<(i32, i32, i32)>,
}

/// A case: face, italic, lfHeight, mapping; and its runs.
type Case = ((String, bool, i32, String), Vec<Run>);

fn after<'a>(t: &[&'a str], word: &str) -> usize {
    t.iter().position(|w| *w == word).unwrap() + 1
}

fn cases() -> Vec<Case> {
    let mut out: Vec<Case> = Vec::new();
    for l in WINDOWS.lines() {
        if let Some(rest) = l.strip_prefix("case ") {
            let (_, rest) = rest.split_once(" \"").unwrap();
            let (face, rest) = rest.split_once("\" ").unwrap();
            let t: Vec<&str> = rest.split_whitespace().collect();
            out.push(((face.into(), t[0] == "1", t[1].parse().unwrap(), t[2].into()), Vec::new()));
            continue;
        }
        if !l.starts_with("s ") {
            continue;
        }
        let t: Vec<&str> = l.split_whitespace().collect();
        let (adv, off, abc, gabc, gabci) = (after(&t, "adv"), after(&t, "off"), after(&t, "abc"), after(&t, "gabc"), after(&t, "gabci"));
        let triple = |s: &str| {
            let v: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
            (v[0], v[1], v[2])
        };
        out.last_mut().unwrap().1.push(Run {
            name: t[1].into(),
            logical: t[3] == "1",
            item: t[5].parse().unwrap(),
            rtl: t[7] == "1",
            adv: t[adv..off - 1].iter().map(|n| n.parse().unwrap()).collect(),
            abc: [t[abc].parse().unwrap(), t[abc + 1].parse().unwrap(), t[abc + 2].parse().unwrap()],
            gabc: t[gabc..gabci - 1].iter().map(|s| triple(s)).collect(),
        });
    }
    out
}

/// Windows' own glyph widths through OTW's rule give Windows' ABC in
/// every run: fonts, heights, scales, italic overhangs (Times italic
/// 'f' -5 20 -6 at -32), runs of spaces, right-to-left runs in either
/// order.
#[test]
fn the_run_abc_is_the_first_glyphs_a_and_the_last_glyphs_c() {
    let all = cases();
    assert_eq!(all.len(), 48);
    let mut runs = 0;
    for ((face, italic, height, mode), case) in &all {
        for run in case {
            let reversed = run.rtl && !run.logical;
            let got = item_chain::run_abc(&run.gabc, run.adv.iter().sum(), reversed);
            assert_eq!(got, run.abc, "{face} {italic} {height} {mode}: {run:?}");
            runs += 1;
        }
    }
    assert_eq!(runs, 2016);
    // The kept line of #1376: Arial -16's "Ab cd" in MM_TEXT.
    let abcd = all.iter().find(|c| c.0 == ("Arial".into(), false, -16, "text".into())).unwrap();
    let run = abcd.1.iter().find(|r| r.name == "abcd").unwrap();
    assert_eq!((run.adv.as_slice(), run.abc), (&[11, 9, 4, 8, 9][..], [0, 41, 0]));
}

#[test]
fn the_run_abc_takes_no_glyph_between_and_keeps_negative_bearings() {
    let abcs = [(-2, 10, 3), (5, 1, -7), (1, 6, -4)];
    // Left to right: the first's A, the last's C.
    assert_eq!(item_chain::run_abc(&abcs, 20, false), [-2, 26, -4]);
    // Right to left in visual order: the array's last is the first.
    assert_eq!(item_chain::run_abc(&abcs, 20, true), [1, 16, 3]);
    assert_eq!(item_chain::run_abc(&[(1, 3, 0)], 4, false), [1, 3, 0]);
    assert_eq!(item_chain::run_abc(&[], 0, false), [0, 0, 0]);
}

const MM_TEXT: u32 = 1;
const MM_ANISOTROPIC: u32 = 8;

/// A DC in `mode` with `face` (OTW's stand-in) selected: its handle.
fn case_dc(ctx: &ApiContext, memory: &mut Sparse, face: &str, italic: bool, height: i32, mode: &str) -> u32 {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, W, H]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[20] = u8::from(italic);
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    let (map, window, viewport, world) = match mode {
        "a15" => (MM_ANISOTROPIC, 2, 3, 1.0f32),
        "d3" => (MM_ANISOTROPIC, 3, 2, 1.0),
        "w2" => (MM_TEXT, 0, 0, 2.0),
        _ => (MM_TEXT, 0, 0, 1.0),
    };
    gdi(ctx, memory, "SetMapMode", &[hdc, map]);
    if map == MM_ANISOTROPIC {
        gdi(ctx, memory, "SetWindowExtEx", &[hdc, window, window, 0]);
        gdi(ctx, memory, "SetViewportExtEx", &[hdc, viewport, viewport, 0]);
    }
    if world != 1.0 {
        gdi(ctx, memory, "SetGraphicsMode", &[hdc, 2]);
        let xform: Vec<u8> = [world, 0.0, 0.0, world, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x600, &xform);
        assert_eq!(gdi(ctx, memory, "SetWorldTransform", &[hdc, 0x600]), 1);
    }
    hdc
}

/// OTW's run of `text`'s item `item` with fLogicalOrder `logical`, a
/// fresh cache: (fRTL, advances, ABC, each glyph's
/// ScriptGetGlyphABCWidth), None when OTW has no such item.
fn our_run(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, text: &str, logical: bool, item: usize) -> Option<(bool, Vec<i32>, [i32; 3], Vec<(i32, i32, i32)>)> {
    let len = put(memory, 0x1000, text);
    let mut count = 0;
    let _ = memory.write_u32(0x3200, 0);
    assert_eq!(usp(ctx, memory, "ScriptItemize", &[0x1000, len, 16, 0, 0, 0x3000, 0x3200]), S_OK);
    let _ = memory.read_u32(0x3200).map(|n| count = n as usize);
    if item >= count {
        return None;
    }
    let at = 0x3000 + 8 * item as u32;
    let (start, end) = (memory.read_u32(at).unwrap(), memory.read_u32(at + 8).unwrap());
    let bits = u16s(memory, at + 4, 1)[0];
    let bits = if logical { bits | 1 << 14 } else { bits & !(1 << 14) };
    let _ = memory.write_bytes(at + 4, &bits.to_le_bytes());
    let _ = memory.write_u32(0x2200, 0);
    let shaped = usp(ctx, memory, "ScriptShape", &[hdc, 0x2200, 0x1000 + 2 * start, end - start, 64, at + 4, 0x3300, 0x3400, 0x3500, 0x3600]);
    assert_eq!(shaped, S_OK, "{text}");
    let n = memory.read_u32(0x3600).unwrap();
    assert_eq!(usp(ctx, memory, "ScriptPlace", &[hdc, 0x2200, 0x3300, n, 0x3500, at + 4, 0x3700, 0x3800, 0x3900]), S_OK);
    let glyphs = u16s(memory, 0x3300, n as usize);
    let mut gabc = Vec::new();
    for glyph in glyphs {
        assert_eq!(usp(ctx, memory, "ScriptGetGlyphABCWidth", &[hdc, 0x2200, u32::from(glyph), 0x3A00]), S_OK);
        let v = i32s(memory, 0x3A00, 3);
        gabc.push((v[0], v[1], v[2]));
    }
    let abc = i32s(memory, 0x3900, 3);
    let out = (bits & 1 << 10 != 0, i32s(memory, 0x3700, n as usize), [abc[0], abc[1], abc[2]], gabc);
    assert_eq!(usp(ctx, memory, "ScriptFreeCache", &[0x2200]), S_OK);
    Some(out)
}

/// The whole call chain on OTW's stand-ins (Liberation Sans and Serif
/// for Arial and Times New Roman, other bearings and widths): every run's
/// ABC is the rule over OTW's own glyph widths, and it is Windows' in the
/// runs counted (those whose advances and end glyphs' A and C OTW has as
/// Windows does are all of them).
#[test]
fn scriptplace_gives_each_run_its_first_a_and_last_c() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    if crate::win32::fonts::db().family_index("Arial").is_none() {
        return;
    }
    let (mut runs, mut same, mut same_inputs) = (0, 0, 0);
    for ((face, italic, height, mode), case) in cases() {
        let hdc = case_dc(&ctx, &mut memory, &face, italic, height, &mode);
        for run in case {
            let text = STRINGS.iter().find(|s| s.0 == run.name).unwrap().1;
            runs += 1;
            let Some((rtl, adv, abc, gabc)) = our_run(&ctx, &mut memory, hdc, text, run.logical, run.item) else { continue };
            let reversed = rtl && !run.logical;
            assert_eq!(abc, item_chain::run_abc(&gabc, adv.iter().sum(), reversed), "{face} {height} {mode} {}", run.name);
            if abc == run.abc {
                same += 1;
            }
            let ends = |g: &[(i32, i32, i32)]| if reversed { (g.last().map(|e| e.0), g.first().map(|e| e.2)) } else { (g.first().map(|e| e.0), g.last().map(|e| e.2)) };
            if adv.iter().sum::<i32>() == run.adv.iter().sum::<i32>() && ends(&gabc) == ends(&run.gabc) {
                same_inputs += 1;
                assert_eq!(abc, run.abc, "{face} {height} {mode} {}", run.name);
            }
        }
    }
    eprintln!("runs {runs}, ABC Windows' {same}, sum and end bearings Windows' {same_inputs}");
    assert_eq!(runs, 2016);
    // 504 while the glyphs' ABC was GetCharABCWidthsI's (#1413).
    assert_eq!((same, same_inputs), (638, 638), "runs whose ABC is Windows'");
}

// ScriptPlaceOpenType's ABC and zero-width glyphs at a run's ends
// (#1414): `testdata/usp1414-windows.txt` is what usp1289.exe 1414 N
// printed on Windows Server 2025 (run 51144690723; Server 2022 the same
// line for line) on the cases of 1398, for its 18 strings and 15 more
// whose runs start or end with a zero-width glyph (a combining mark after
// or before a base, marks alone, ZWJ and ZWNJ, Hebrew with qamats and
// hiriq) or have kerning pairs ("AVTo"), and Hebrew shin alone. Each item
// of ScriptItemizeOpenType with fLogicalOrder off and on: an `s` line
// (ScriptShape and ScriptPlace: fZeroWidth, advances, ABC, each glyph's
// ScriptGetGlyphABCWidth) and three `o` lines (ScriptShapeOpenType and
// ScriptPlaceOpenType with the item's tag, no ranges, kern off, kern on:
// advances and ABC; the glyphs were the `s` line's in all).

const WINDOWS_1414: &str = include_str!("testdata/usp1414-windows.txt");

const STRINGS_1414: [(&str, &str); 15] = [
    ("xmark", "x\u{301}"),
    ("markx", "\u{301}x"),
    ("marks", "\u{301}\u{300}"),
    ("mark1", "\u{301}"),
    ("zwj", "a\u{200d}"),
    ("zwjb", "\u{200d}a"),
    ("zwjmid", "a\u{200d}b"),
    ("zwnj", "a\u{200c}"),
    ("zwnjb", "\u{200c}a"),
    ("AVTo", "AVTo"),
    ("hebend", "\u{5e9}\u{5dc}\u{5b8}"),
    ("hebstart", "\u{5b8}\u{5e9}\u{5dc}"),
    ("hebmarks", "\u{5b8}\u{5b4}"),
    ("hebone", "\u{5e9}"),
    ("hebmid", "\u{5e9}\u{5b8}\u{5dc}"),
];

/// A run of round 1414: ScriptPlace's (`feat` "plain") or
/// ScriptPlaceOpenType's with `feat` none, koff or kon.
#[derive(Debug, Clone)]
struct Run14 {
    name: String,
    logical: bool,
    item: usize,
    rtl: bool,
    tag: u32,
    feat: String,
    zw: Vec<bool>,
    adv: Vec<i32>,
    abc: [i32; 3],
    gabc: Vec<(i32, i32, i32)>,
}

type Case14 = ((String, bool, i32, String), Vec<Run14>);

fn cases_1414() -> Vec<Case14> {
    let mut out: Vec<Case14> = Vec::new();
    let ints = |t: &[&str]| -> Vec<i32> { t.iter().map(|n| n.parse().unwrap()).collect() };
    for l in WINDOWS_1414.lines() {
        if let Some(rest) = l.strip_prefix("case ") {
            let (_, rest) = rest.split_once(" \"").unwrap();
            let (face, rest) = rest.split_once("\" ").unwrap();
            let t: Vec<&str> = rest.split_whitespace().collect();
            out.push(((face.into(), t[0] == "1", t[1].parse().unwrap(), t[2].into()), Vec::new()));
            continue;
        }
        let t: Vec<&str> = l.split_whitespace().collect();
        if t[0] != "s" && t[0] != "o" {
            continue;
        }
        let (adv, abc) = (after(&t, "adv"), after(&t, "abc"));
        let abc3 = ints(&t[abc..abc + 3]);
        let runs = &mut out.last_mut().unwrap().1;
        match t[0] {
            "s" => {
                let (zw, gabc) = (after(&t, "zw"), after(&t, "gabc"));
                runs.push(Run14 {
                    name: t[1].into(),
                    logical: t[3] == "1",
                    item: t[5].parse().unwrap(),
                    rtl: t[7] == "1",
                    tag: 0,
                    feat: "plain".into(),
                    zw: t[zw..adv - 1].iter().map(|z| *z == "1").collect(),
                    adv: ints(&t[adv..abc - 1]),
                    abc: [abc3[0], abc3[1], abc3[2]],
                    gabc: t[gabc..]
                        .iter()
                        .map(|s| {
                            let v: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
                            (v[0], v[1], v[2])
                        })
                        .collect(),
                });
            }
            "o" => {
                // The `s` run of the same item: its glyphs, fZeroWidth and
                // ScriptGetGlyphABCWidth.
                let plain = runs.iter().rev().find(|r| r.feat == "plain").unwrap().clone();
                assert_eq!((plain.name.as_str(), plain.logical, plain.item), (t[1], t[3] == "1", t[5].parse().unwrap()));
                runs.push(Run14 { tag: u32::from_str_radix(t[7], 16).unwrap(), feat: t[9].into(), adv: ints(&t[adv..abc - 1]), abc: [abc3[0], abc3[1], abc3[2]], ..plain });
            }
            _ => {}
        }
    }
    out
}

/// Windows' own glyph widths through `run_abc` give Windows' ABC in every
/// run of both calls: ScriptPlaceOpenType's is ScriptPlace's rule, not
/// the sum of every glyph's A and C, with kerning on, off or by default;
/// and a zero-width glyph at an end gives its own A or C
/// (ScriptGetGlyphABCWidth's) though it advances 0.
#[test]
fn place_open_type_and_zero_width_ends_take_the_first_a_and_last_c() {
    let all = cases_1414();
    assert_eq!(all.len(), 48);
    let (mut plain, mut open, mut zero_ends, mut summed) = (0, 0, 0, 0);
    for ((face, italic, height, mode), case) in &all {
        for run in case {
            let reversed = run.rtl && !run.logical;
            assert_eq!(item_chain::run_abc(&run.gabc, run.adv.iter().sum(), reversed), run.abc, "{face} {italic} {height} {mode}: {run:?}");
            if run.feat == "plain" {
                plain += 1;
                zero_ends += usize::from(run.zw.first() == Some(&true) || run.zw.last() == Some(&true));
            } else {
                open += 1;
                // The sum of the non-zero-width glyphs' A and C (OTW's
                // ScriptPlaceOpenType before #1414).
                let a: i32 = run.gabc.iter().zip(&run.zw).filter(|g| !g.1).map(|g| g.0 .0).sum();
                let c: i32 = run.gabc.iter().zip(&run.zw).filter(|g| !g.1).map(|g| g.0 .2).sum();
                summed += usize::from([a, run.adv.iter().sum::<i32>() - a - c, c] == run.abc);
            }
        }
    }
    assert_eq!((plain, open, zero_ends), (3552, 10656, 1056));
    assert_eq!(summed, 5568, "runs the old sum happened to fit");
    let find = |face: &str, height: i32, name: &str, logical: bool, feat: &str| {
        let case = all.iter().find(|c| c.0 == (face.into(), false, height, "text".into())).unwrap();
        case.1.iter().find(|r| r.name == name && r.logical == logical && r.feat == feat).unwrap().clone()
    };
    // Arial -11: "a" ZWJ, the ZWJ the space glyph, its C 2 at advance 0.
    let zwj = find("Arial", -11, "zwj", false, "none");
    assert_eq!((zwj.zw, zwj.adv, zwj.abc, zwj.gabc[1]), (vec![false, true], vec![6, 0], [0, 4, 2], (0, 1, 2)));
    // U+0301 alone: no advance, A -1, so B 1; its tag is 0, taken.
    let mark = find("Arial", -11, "mark1", false, "none");
    assert_eq!((mark.tag, mark.adv, mark.abc), (0, vec![0], [-1, 1, 0]));
    // Hebrew shin lamed qamats in visual order: the qamats, logically
    // last, is the array's first; its C -2 is the run's.
    let heb = find("Arial", -11, "hebend", false, "none");
    assert_eq!((heb.rtl, heb.zw, heb.adv, heb.abc, heb.gabc[0]), (true, vec![true, false, false], vec![0, 5, 9], [0, 16, -2], (0, 2, -2)));
    // Kern off changes the advances, not the rule.
    let (on, off) = (find("Arial", -11, "AVTo", false, "kon"), find("Arial", -11, "AVTo", false, "koff"));
    assert_eq!((on.adv, on.abc, off.adv, off.abc), (vec![7, 8, 5, 6], [0, 26, 0], vec![8, 8, 6, 6], [0, 28, 0]));
}

/// OTW's ScriptShapeOpenType and ScriptPlaceOpenType of `text`'s item
/// `item` (ScriptItemize's) with fLogicalOrder `logical`, script tag
/// `tag`, no ranges, a fresh cache: (HRESULT, fRTL, advances, ABC, each
/// glyph's ScriptGetGlyphABCWidth), None when OTW has no such item.
#[allow(clippy::type_complexity)]
fn our_open_type_run(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, text: &str, logical: bool, item: usize, tag: u32) -> Option<(u32, bool, Vec<i32>, [i32; 3], Vec<(i32, i32, i32)>)> {
    let len = put(memory, 0x1000, text);
    let _ = memory.write_u32(0x3200, 0);
    assert_eq!(usp(ctx, memory, "ScriptItemize", &[0x1000, len, 16, 0, 0, 0x3000, 0x3200]), S_OK);
    if item >= memory.read_u32(0x3200).unwrap() as usize {
        return None;
    }
    let at = 0x3000 + 8 * item as u32;
    let (start, end) = (memory.read_u32(at).unwrap(), memory.read_u32(at + 8).unwrap());
    let bits = u16s(memory, at + 4, 1)[0];
    let bits = if logical { bits | 1 << 14 } else { bits & !(1 << 14) };
    let _ = memory.write_bytes(at + 4, &bits.to_le_bytes());
    let _ = memory.write_u32(0x2200, 0);
    let (chars, n) = (0x1000 + 2 * start, end - start);
    let hr = usp(ctx, memory, "ScriptShapeOpenType", &[hdc, 0x2200, at + 4, tag, 0, 0, 0, 0, chars, n, 64, 0x4000, 0x4100, 0x4200, 0x4300, 0x4400]);
    let out = if hr != S_OK {
        (hr, false, Vec::new(), [0; 3], Vec::new())
    } else {
        let glyphs = memory.read_u32(0x4400).unwrap();
        let hr = usp(ctx, memory, "ScriptPlaceOpenType", &[hdc, 0x2200, at + 4, tag, 0, 0, 0, 0, chars, 0x4000, 0x4100, n, 0x4200, 0x4300, glyphs, 0x4500, 0x4600, 0x4800]);
        let mut gabc = Vec::new();
        for glyph in u16s(memory, 0x4200, glyphs as usize) {
            assert_eq!(usp(ctx, memory, "ScriptGetGlyphABCWidth", &[hdc, 0x2200, u32::from(glyph), 0x3A00]), S_OK);
            let v = i32s(memory, 0x3A00, 3);
            gabc.push((v[0], v[1], v[2]));
        }
        let abc = i32s(memory, 0x4800, 3);
        (hr, bits & 1 << 10 != 0, i32s(memory, 0x4500, glyphs as usize), [abc[0], abc[1], abc[2]], gabc)
    };
    assert_eq!(usp(ctx, memory, "ScriptFreeCache", &[0x2200]), S_OK);
    Some(out)
}

/// The whole call chain on OTW's stand-ins, round 1414's runs:
/// ScriptPlace's and ScriptPlaceOpenType's (no ranges) ABC are both the
/// rule over OTW's own glyph widths, zero-width glyphs at the ends with
/// their own A and C, and Windows' wherever OTW's sum and end bearings
/// are Windows'.
#[test]
fn both_place_calls_give_each_run_its_first_a_and_last_c() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    if crate::win32::fonts::db().family_index("Arial").is_none() {
        return;
    }
    let mut count = std::collections::BTreeMap::<&str, (usize, usize, usize)>::new();
    let mut zero_tags = 0;
    for ((face, italic, height, mode), case) in cases_1414() {
        let hdc = case_dc(&ctx, &mut memory, &face, italic, height, &mode);
        for run in case.iter().filter(|r| r.feat == "plain" || r.feat == "none") {
            let text = STRINGS.iter().chain(&STRINGS_1414).find(|s| s.0 == run.name).unwrap().1;
            let ours = if run.feat == "plain" {
                our_run(&ctx, &mut memory, hdc, text, run.logical, run.item).map(|(rtl, adv, abc, gabc)| (S_OK, rtl, adv, abc, gabc))
            } else {
                our_open_type_run(&ctx, &mut memory, hdc, text, run.logical, run.item, run.tag)
            };
            let entry = count.entry(if run.feat == "plain" { "ScriptPlace" } else { "ScriptPlaceOpenType" }).or_default();
            entry.0 += 1;
            let Some((hr, rtl, adv, abc, gabc)) = ours else { continue };
            // Every HRESULT S_OK, as on Windows: a tag of 0 too, taken for
            // the items tagged so (U+0301 alone, "/\", "W.", #1444).
            assert_eq!(hr, S_OK, "{face} {height} {mode} {} tag {:08x}", run.name, run.tag);
            zero_tags += usize::from(run.tag == 0 && run.feat == "none");
            let reversed = rtl && !run.logical;
            assert_eq!(abc, item_chain::run_abc(&gabc, adv.iter().sum(), reversed), "{face} {height} {mode} {:?}", run);
            entry.1 += usize::from(abc == run.abc);
            let ends = |g: &[(i32, i32, i32)]| if reversed { (g.last().map(|e| e.0), g.first().map(|e| e.2)) } else { (g.first().map(|e| e.0), g.last().map(|e| e.2)) };
            if adv.iter().sum::<i32>() == run.adv.iter().sum::<i32>() && ends(&gabc) == ends(&run.gabc) {
                entry.2 += 1;
                assert_eq!(abc, run.abc, "{face} {height} {mode} {:?}", run);
            }
        }
    }
    eprintln!("{count:?}, tag 0 {zero_tags}");
    // (runs, ABC Windows', sum and end bearings Windows').
    assert_eq!(count["ScriptPlace"], (3552, 1142, 1142));
    assert_eq!(count["ScriptPlaceOpenType"], (3552, 1142, 1142));
    assert_eq!(zero_tags, 480, "ScriptPlaceOpenType runs of a tag of 0, refused before #1444");
}
