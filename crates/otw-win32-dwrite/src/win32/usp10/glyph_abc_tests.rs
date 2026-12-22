//! ScriptGetGlyphABCWidth of a TrueType glyph (#1413):
//! `testdata/usp1413-windows.txt` is what scripts/windows-oracle/usp1289.c
//! printed with `usp1289.exe 1413 N`, each case in a process of its own,
//! on Windows Server 2025 (run 51131630683; Server 2022 the same but for
//! 7 of Uniscribe's 6720 glyphs and some of GDI's numbers): Arial and
//! Times New Roman, regular and italic, at 14 heights from -8 to -40, in
//! MM_TEXT, window 2 viewport 3, window 3 viewport 2 and under a world
//! transform of 2; per glyph of 30 characters ScriptGetGlyphABCWidth
//! with a fresh cache, GetCharABCWidthsI, GetGlyphOutlineW's GGO_METRICS
//! (the device glyph: its ink's left edge, width and advance) and
//! ScriptPlace's advance of the glyph alone (the lines trimmed to those).
//!
//! What it shows: Uniscribe's A and C are the device bearings, each
//! scaled back on its own halves up, a negative one then a pixel less
//! negative, and B the rest of the device advance scaled back, rounded
//! down (`uniscribe_abc`); not GetCharABCWidthsI's. The font's quality
//! does not matter but for NONANTIALIASED and ANTIALIASED, whose glyphs
//! are others (scripts/windows-oracle/notes/usp1289.md).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::gdi_support::*;

const WINDOWS: &str = include_str!("testdata/usp1413-windows.txt");
const KEPT_1398: &str = include_str!("testdata/usp1398-windows.txt");

/// Device pixels to a logical unit in each mapping of the probes.
fn across(mode: &str) -> f64 {
    match mode {
        "a15" => 1.5,
        "d3" => 2.0 / 3.0,
        "w2" => 2.0,
        _ => 1.0,
    }
}

fn triple(s: &str) -> (i32, i32, i32) {
    let v: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
    (v[0], v[1], v[2])
}

/// A glyph of usp1413: (face, italic, height, mode), ScriptGetGlyphABCWidth,
/// GetCharABCWidthsI, GGO_METRICS' (left, black, advance), ScriptPlace's
/// advance.
type Glyph = ((String, bool, i32, String), (i32, i32, i32), (i32, i32, i32), (i32, i32, i32), i32);

fn glyphs() -> Vec<Glyph> {
    let mut case = None;
    let mut out = Vec::new();
    for l in WINDOWS.lines() {
        if let Some(rest) = l.strip_prefix("case ") {
            let (_, rest) = rest.split_once(" \"").unwrap();
            let (face, rest) = rest.split_once("\" ").unwrap();
            let t: Vec<&str> = rest.split_whitespace().collect();
            case = Some((face.to_string(), t[0] == "1", t[1].parse().unwrap(), t[2].to_string()));
            continue;
        }
        let t: Vec<&str> = l.split_whitespace().collect();
        assert_eq!((t[0], t[3], t[5], t[7], t[9]), ("g", "gabc", "gi", "ggo", "place"), "{l}");
        out.push((case.clone().unwrap(), triple(t[4]), triple(t[6]), triple(t[8]), t[10].parse().unwrap()));
    }
    out
}

#[test]
fn uniscribe_abc_is_the_device_bearings_scaled_back_and_moved_in() {
    let all = glyphs();
    assert_eq!(all.len(), 6720);
    let modes = ["text", "a15", "d3", "w2"];
    let (mut same, mut gdi_same, mut sums) = ([0; 4], [0; 4], [0; 4]);
    for ((face, italic, height, mode), windows, gdi, (left, black, advance), placed) in &all {
        let m = modes.iter().position(|x| x == mode).unwrap();
        let ours = fonts::uniscribe_abc(*left, *black as u32, *advance, across(mode));
        if ours == *windows {
            same[m] += 1;
        } else if mode == "text" {
            // MM_TEXT's four others: Times New Roman italic at -40,
            // whose negative bearings Uniscribe moves in by 2.
            assert_eq!((face.as_str(), *italic, *height), ("Times New Roman", true, -40), "{windows:?} {ours:?}");
        }
        if gdi == windows {
            gdi_same[m] += 1;
        }
        // The sum is ScriptPlace's advance of the glyph alone, but where
        // a unit is 2/3 of a pixel ScriptPlace rounds halves up.
        if windows.0 + windows.1 + windows.2 == *placed {
            sums[m] += 1;
        }
    }
    assert_eq!(same, [1676, 1632, 1491, 1342]);
    assert_eq!(gdi_same, [1032, 618, 445, 359], "GetCharABCWidthsI's");
    assert_eq!(sums, [1680, 1680, 849, 1680]);
}

/// Why no arithmetic of the scale fits the misses (#1435): the same
/// device box (left, right bearing, advance) in the same mapping has
/// Windows' A and C one way in some glyphs and another in others, so no
/// rule over those integers, exact, single precision or fixed point,
/// fits more than the majority of each box's glyphs: 1679, 1678, 1594
/// and 1545 of 1680. (Round 1435 of usp1289.c, run 51190652584, also
/// found the hinted and unhinted GGO_NATIVE outline's x extents fit
/// worse, at most 1281, 1151, 973 and 1169 under rounding up, to even
/// or down.)
#[test]
fn the_device_box_alone_cannot_give_uniscribes_bearings() {
    use std::collections::HashMap;
    let modes = ["text", "a15", "d3", "w2"];
    let mut boxes: HashMap<(usize, i32, i32, i32), HashMap<(i32, i32), u32>> = HashMap::new();
    for ((_, _, _, mode), windows, _, (left, black, advance), _) in glyphs() {
        let m = modes.iter().position(|x| *x == mode).unwrap();
        *boxes.entry((m, left, advance - left - black, advance)).or_default().entry((windows.0, windows.2)).or_default() += 1;
    }
    let mut best = [0; 4];
    for (key, seen) in &boxes {
        best[key.0] += seen.values().max().unwrap();
    }
    assert_eq!(best, [1679, 1678, 1594, 1545]);
}

#[test]
fn uniscribe_abc_examples() {
    // Arial -16's 'f' in MM_TEXT: GDI's -1 6 -1.
    assert_eq!(fonts::uniscribe_abc(-1, 6, 4, 1.0), (0, 4, 0));
    // Times New Roman italic -32's 'y': GDI's -3 17 0.
    assert_eq!(fonts::uniscribe_abc(-3, 17, 14, 1.0), (-2, 16, 0));
    // Under a world transform of 2, Arial -16's 'f' (device 1 10 -1).
    assert_eq!(fonts::uniscribe_abc(1, 10, 10, 2.0), (1, 4, 0));
    // Its space (device 0 1 8): no ink left of a unit.
    assert_eq!(fonts::uniscribe_abc(0, 1, 9, 2.0), (0, 0, 4));
    // Where a unit is 2/3 of a pixel the advance scaled back is rounded
    // down: 'c' of Arial -32 (device 1 9 1) 2 13 2, 16 of 16.5. (Windows
    // gives 1 14 1 here: its halves go down at this size.)
    assert_eq!(fonts::uniscribe_abc(1, 9, 11, 2.0 / 3.0), (2, 12, 2));
    // No mapping: as MM_TEXT.
    assert_eq!(fonts::uniscribe_abc(-2, 7, 4, 0.0), (-1, 5, 0));
}

/// The kept lines of #1398 (Arial and Times New Roman at -11, -16 and
/// -32): each glyph's ABC from Windows' own GDI numbers through the rule
/// (the device glyph from GetCharABCWidthsFloatW, logical units there),
/// and each run's ABC from those (`run_abc`). The glyphs of a character
/// the probe printed no GDI numbers for ("é" made one glyph) are left
/// out, and the runs with them.
#[test]
fn the_kept_runs_of_1398_through_the_rule() {
    use std::collections::HashMap;
    type Key = (String, u32);
    // Per case: each glyph's device (left, black, advance).
    let mut device: HashMap<Key, (i32, u32, i32)> = HashMap::new();
    let (mut case, mut mode) = (String::new(), String::new());
    let mut order: HashMap<String, Vec<u32>> = HashMap::new();
    let mut chars: HashMap<String, Vec<[f64; 3]>> = HashMap::new();
    let flush = |case: &str, mode: &str, order: &mut HashMap<String, Vec<u32>>, chars: &mut HashMap<String, Vec<[f64; 3]>>, device: &mut HashMap<Key, (i32, u32, i32)>| {
        for (name, glyphs) in order.drain() {
            let floats = chars.remove(&name).unwrap_or_default();
            if floats.len() != glyphs.len() {
                continue;
            }
            for (g, f) in glyphs.iter().zip(floats) {
                let d = |v: f64| (v * across(mode)).round() as i32;
                device.insert((case.to_string(), *g), (d(f[0]), d(f[1]) as u32, d(f[0] + f[1] + f[2])));
            }
        }
        chars.clear();
    };
    for l in KEPT_1398.lines() {
        let t: Vec<&str> = l.split_whitespace().collect();
        match t[0] {
            "case" => {
                flush(&case, &mode, &mut order, &mut chars, &mut device);
                case = l.to_string();
                mode = t[t.len() - 1].to_string();
            }
            // fLogicalOrder on: the items' glyphs in the characters' order.
            "s" if t[3] == "1" => {
                let at = t.iter().position(|w| *w == "glyphs").unwrap() + 1;
                let end = t.iter().position(|w| *w == "adv").unwrap();
                order.entry(t[1].to_string()).or_default().extend(t[at..end].iter().map(|g| g.parse::<u32>().unwrap()));
            }
            "c" => {
                let v: Vec<f64> = t[4].split(',').map(|n| n.parse().unwrap()).collect();
                chars.entry(t[1].to_string()).or_default().push([v[0], v[1], v[2]]);
            }
            _ => {}
        }
    }
    flush(&case, &mode, &mut order, &mut chars, &mut device);
    let (mut glyphs, mut glyphs_same, mut runs, mut replayed, mut runs_same, mut gdi_runs_same) = (0, 0, 0, 0, 0, 0);
    for l in KEPT_1398.lines() {
        let t: Vec<&str> = l.split_whitespace().collect();
        if t[0] == "case" {
            case = l.to_string();
            mode = t[t.len() - 1].to_string();
            continue;
        }
        if t[0] != "s" {
            continue;
        }
        let at = |w: &str| t.iter().position(|x| *x == w).unwrap() + 1;
        let ids: Vec<u32> = t[at("glyphs")..at("adv") - 1].iter().map(|g| g.parse().unwrap()).collect();
        let adv: Vec<i32> = t[at("adv")..at("off") - 1].iter().map(|n| n.parse().unwrap()).collect();
        let abc = [t[at("abc")].parse::<i32>().unwrap(), t[at("abc") + 1].parse().unwrap(), t[at("abc") + 2].parse().unwrap()];
        let windows: Vec<(i32, i32, i32)> = t[at("gabc")..at("gabci") - 1].iter().map(|s| triple(s)).collect();
        let gdi: Vec<(i32, i32, i32)> = t[at("gabci")..at("place") - 1].iter().map(|s| triple(s)).collect();
        let reversed = t[7] == "1" && t[3] == "0";
        runs += 1;
        if item_chain::run_abc(&gdi, adv.iter().sum(), reversed) == abc {
            gdi_runs_same += 1;
        }
        let ours: Option<Vec<(i32, i32, i32)>> = ids.iter().map(|g| device.get(&(case.clone(), *g)).map(|&(l, b, a)| fonts::uniscribe_abc(l, b, a, across(&mode)))).collect();
        let Some(ours) = ours else { continue };
        replayed += 1;
        for (o, w) in ours.iter().zip(&windows) {
            glyphs += 1;
            if (o.0, o.2) == (w.0, w.2) {
                glyphs_same += 1;
            }
        }
        if item_chain::run_abc(&ours, adv.iter().sum(), reversed) == abc {
            runs_same += 1;
        }
    }
    assert_eq!((runs, replayed, glyphs), (2016, 1920, 4128));
    // A and C as Windows' in 3798 glyphs (GetCharABCWidthsI's in 1890 of
    // the 4224); the run's ABC in 1744 runs (GDI's widths 898).
    assert_eq!(glyphs_same, 3798);
    assert_eq!((runs_same, gdi_runs_same), (1744, 898));
}

const MAT2_IDENTITY: [u8; 16] = [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0];

/// OTW's ScriptGetGlyphABCWidth is the rule over its own device glyph,
/// as GetGlyphOutlineW's GGO_METRICS gives it, in MM_TEXT and under a
/// world transform of 2; its negative bearings are GetCharABCWidthsI's
/// moved in by a pixel there.
#[test]
fn script_get_glyph_abc_width_is_the_rule_over_the_device_glyph() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let Some(hdc) = dc_with(&ctx, &mut memory, "Arial", 32) else { return };
    let _ = memory.write_bytes(0x700, &MAT2_IDENTITY);
    let text = "AfjTWy/.x ";
    let len = put(&mut memory, 0x1000, text);
    assert_eq!(gdi(&ctx, &mut memory, "GetGlyphIndicesW", &[hdc, 0x1000, len, 0x1100, 0]), len);
    let ids = u16s(&mut memory, 0x1100, len as usize);
    for world in [1.0f32, 2.0] {
        if world != 1.0 {
            gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 2]);
            let xform: Vec<u8> = [world, 0.0, 0.0, world, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = memory.write_bytes(0x600, &xform);
            assert_eq!(gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc, 0x600]), 1);
        }
        let mut moved = 0;
        for &glyph in &ids {
            let _ = memory.write_u32(0x2200, 0);
            assert_eq!(usp(&ctx, &mut memory, "ScriptGetGlyphABCWidth", &[hdc, 0x2200, u32::from(glyph), 0x3A00]), S_OK);
            let v = i32s(&mut memory, 0x3A00, 3);
            assert_eq!(usp(&ctx, &mut memory, "ScriptFreeCache", &[0x2200]), S_OK);
            assert_ne!(gdi(&ctx, &mut memory, "GetGlyphOutlineW", &[hdc, u32::from(glyph), 0x80, 0x800, 0, 0, 0x700]), u32::MAX);
            let m = i32s(&mut memory, 0x800, 5);
            let inc = i32::from(u16s(&mut memory, 0x810, 1)[0] as i16);
            let ours = fonts::uniscribe_abc(m[2], m[0] as u32, inc, f64::from(world));
            assert_eq!((v[0], v[1], v[2]), ours, "glyph {glyph} at {world}");
            if world == 1.0 {
                assert_eq!(gdi(&ctx, &mut memory, "GetCharABCWidthsI", &[hdc, u32::from(glyph), 1, 0, 0x3B00]), 1);
                let g = i32s(&mut memory, 0x3B00, 3);
                let inward = |x: i32| if x < 0 { x + 1 } else { x };
                assert_eq!((v[0], v[2]), (inward(g[0]), inward(g[2])), "glyph {glyph}");
                assert_eq!(v.iter().sum::<i32>(), g.iter().sum::<i32>(), "glyph {glyph}");
                moved += i32::from(g[0] < 0 || g[2] < 0);
            }
        }
        if world == 1.0 {
            // Some of these have a negative bearing on the stand-in too.
            assert!(moved > 0);
        }
    }
}
