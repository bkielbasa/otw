//! The default glyph Uniscribe keeps of a raster face across
//! SCRIPT_CACHEs (#1457), replayed from `testdata/usp1457-windows.txt`
//! (usp1289.exe 1457, runs 51200127147, 51201046040 and 51202013905,
//! Windows Server 2025; Server 2022's the same line for line, but the
//! HFONT values, left out): each `run N : STEP..` is
//! one process, its steps in order, each step a face (T Terminal, S MS
//! Sans Serif, E MS Serif) at a height made, selected and asked
//! GetTextMetricsW (`tm`), ScriptGetFontProperties with a new cache,
//! ScriptGetCMap of U+4E00 with it and GetGlyphIndicesW of U+4E00
//! (`s1457 FACE HEIGHT FLAGS tm def D first F height H wg W cmap HR G gi
//! G`), with FLAGS: k the font kept (not deleted), l the cache not
//! freed, p ScriptShape, ScriptPlace and ScriptTextOut with the cache, s
//! a ScriptStringAnalyse, ScriptStringOut and ScriptStringFree, a the
//! same without ScriptStringOut. OTW keeps nothing by HFONT, so k is
//! not replayed (on Windows it changed nothing).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::gdi_support::*;
use super::raster_props_tests::font_dc;
use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/usp1457-windows.txt");

/// A step's face, height and flags and what Windows gave: wgDefault,
/// ScriptGetCMap's HRESULT and glyph, GetGlyphIndicesW's glyph (the
/// TEXTMETRIC is the strike's, which OTW's faces are not, #1395).
struct Step {
    face: &'static str,
    height: i32,
    flags: String,
    windows: [u32; 4],
}

fn runs() -> Vec<(String, Vec<Step>)> {
    let mut out: Vec<(String, Vec<Step>)> = Vec::new();
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("run ") {
            out.push((rest.to_string(), Vec::new()));
            continue;
        }
        let w: Vec<&str> = line.split(' ').collect();
        assert_eq!(w[0], "s1457", "{line}");
        let n = |i: usize| -> u32 { w[i].parse::<u32>().or_else(|_| u32::from_str_radix(w[i], 16)).unwrap() };
        let face = match w[1] {
            "T" => "Terminal",
            "S" => "MS Sans Serif",
            _ => "MS Serif",
        };
        let windows = [n(12), n(14), n(15), n(17)];
        out.last_mut().unwrap().1.push(Step { face, height: w[2].parse().unwrap(), flags: w[3].to_string(), windows });
    }
    out
}

/// One step as usp1289.exe 1457 does it, on a new DC with the font.
fn replay(ctx: &ApiContext, memory: &mut Sparse, step: &Step) -> [u32; 4] {
    let hdc = font_dc(ctx, memory, step.face, step.height);
    let _ = memory.write_u32(0x2200, 0);
    let _ = memory.write_u32(0x2800, 16);
    assert_eq!(usp(ctx, memory, "ScriptGetFontProperties", &[hdc, 0x2200, 0x2800]), S_OK);
    let wg = u16s(memory, 0x2806, 1)[0];
    let _ = memory.write_bytes(0x1000, &0x4E00u16.to_le_bytes());
    let cmap = usp(ctx, memory, "ScriptGetCMap", &[hdc, 0x2200, 0x1000, 1, 0, 0x2700]);
    gdi(ctx, memory, "GetGlyphIndicesW", &[hdc, 0x1000, 1, 0x2702, 0]);
    let glyphs = u16s(memory, 0x2700, 2);
    if step.flags.contains('p') {
        let _ = memory.write_bytes(0x1100, &[b'A', 0]);
        assert_eq!(usp(ctx, memory, "ScriptItemize", &[0x1100, 1, 4, 0, 0, 0x2000, 0x2100]), S_OK);
        assert_eq!(usp(ctx, memory, "ScriptShape", &[hdc, 0x2200, 0x1100, 1, 8, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK);
        for glyph in [None, Some(300u16)] {
            if let Some(g) = glyph {
                let _ = memory.write_bytes(0x2300, &g.to_le_bytes());
            }
            assert_eq!(usp(ctx, memory, "ScriptPlace", &[hdc, 0x2200, 0x2300, 1, 0x2500, 0x2004, 0x3000, 0x3100, 0x3200]), S_OK);
            assert_eq!(usp(ctx, memory, "ScriptTextOut", &[hdc, 0x2200, 8, 8, 0, 0, 0x2004, 0, 0, 0x2300, 1, 0x3000, 0, 0x3100]), S_OK);
        }
    }
    if step.flags.contains('s') || step.flags.contains('a') {
        let len = put(memory, 0x1000, "A\u{2022}\u{e9}");
        let ssa = analysed(ctx, memory, hdc, len, 0);
        if step.flags.contains('s') {
            assert_eq!(usp(ctx, memory, "ScriptStringOut", &[ssa, 8, 8, 0, 0, 0, 0, 0]), S_OK);
        }
        usp(ctx, memory, "ScriptStringFree", &[0x800]);
    }
    if !step.flags.contains('l') {
        usp(ctx, memory, "ScriptFreeCache", &[0x2200]);
    }
    [u32::from(wg), cmap, u32::from(glyphs[0]), u32::from(glyphs[1])]
}

/// Every run's steps give Windows' numbers: a Terminal strike's
/// wgDefault and ScriptGetCMap's glyph of a character it lacks are
/// another strike's where a cache of that strike lives or a
/// ScriptStringAnalyse has been made in it, its own otherwise, the 8
/// pixel strike apart (`fonts::shared_default`); GetGlyphIndicesW's is
/// its own always.
#[test]
fn a_raster_faces_default_glyph_is_kept_as_windows_keeps_it() {
    let runs = runs();
    assert_eq!((runs.len(), runs.iter().map(|r| r.1.len()).sum::<usize>()), (33, 119));
    for (label, steps) in &runs {
        let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
        for step in steps {
            assert_eq!(replay(&ctx, &mut memory, step), step.windows, "run {label}: {} {} {}", step.face, step.height, step.flags);
        }
    }
}

/// The same question in one context gives the same answer whatever was
/// asked before (#1457's report, #1489): with every cache freed and no
/// string analysed, Terminal at 12 and 18 pixels is 288 and 31 after any
/// other face and strike.
#[test]
fn with_nothing_kept_the_answer_does_not_depend_on_what_came_before() {
    let step = |face: &'static str, height: i32| Step { face, height, flags: "-".into(), windows: [0; 4] };
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let alone = |height: i32| {
        let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
        replay(&ctx, &mut memory, &step("Terminal", height))
    };
    let (twelve, eighteen) = (alone(-12), alone(-18));
    assert_eq!([twelve[0], eighteen[0]], [288, 31]);
    for (face, height) in [("Terminal", 0), ("MS Sans Serif", -12), ("Terminal", -8), ("MS Serif", -18), ("Terminal", -24)] {
        replay(&ctx, &mut memory, &step(face, height));
        assert_eq!(replay(&ctx, &mut memory, &step("Terminal", -12)), twelve, "after {face} {height}");
        assert_eq!(replay(&ctx, &mut memory, &step("Terminal", -18)), eighteen, "after {face} {height}");
    }
}
