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
    ("markmid", "Ta\u{301}f"),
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
    assert_eq!((same, same_inputs), (608, 608), "runs whose ABC is Windows'");
}
