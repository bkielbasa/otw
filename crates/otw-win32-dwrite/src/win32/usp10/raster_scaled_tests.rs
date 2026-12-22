//! Uniscribe and a raster font on a scaled DC (#1289):
//! `testdata/usp1289-windows.txt` is what scripts/windows-oracle/usp1289.c
//! printed on Windows Server 2025 (run 51031728328; Server 2022 the same,
//! line for line): for MS Sans Serif, System and Courier at heights 0 and
//! -11, in MM_TEXT, anisotropic modes of 2, 3, 3/2, 2/3, 2 along only, 2
//! up only, 3 by 2, 3/2 by 2 and 7/4 by 5/4, and a world transform of 2,
//! for "Ab cd", "Hello, World" and "il.Wmi|1": GetTextExtentPoint32W,
//! ScriptStringAnalyse's size and logical widths, ScriptPlace's advances
//! (logical units) and the device columns TextOutW, ScriptStringOut and
//! ScriptTextOut ink at the logical origin, device (400, 400).
//!
//! What it shows: Uniscribe's advances are logical and its glyphs are
//! drawn on the device each at its logical place, halves up (not where
//! TextOutW puts them): ScriptPlace gives each glyph its device advance
//! scaled back on its own (GetCharWidth32's), ScriptStringAnalyse the
//! line's places scaled back (GetTextExtentExPointW's), and
//! ScriptStringOut and ScriptTextOut draw each glyph at the sum of the
//! advances before it times the scale. MS Sans Serif's cell of 16 has
//! Windows' widths in OTW, so its lines are replayed to the unit; what
//! OTW does not yet match is listed (Windows' rule there is not known).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::gdi_support::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/usp1289-windows.txt");

const STRINGS: [(&str, &str); 3] = [("ascii", "Ab cd"), ("hello", "Hello, World"), ("narrow", "il.Wmi|1")];

/// A line of the probe.
#[derive(Clone, Debug, Default, PartialEq)]
struct Line {
    size: i32,
    lw: Vec<i32>,
    adv: Vec<i32>,
    /// Each inked run of columns of TextOutW, ScriptStringOut and
    /// ScriptTextOut, from the origin.
    text: Vec<(i32, i32)>,
    out: Vec<(i32, i32)>,
    sto: Vec<(i32, i32)>,
}

fn numbers(text: &str) -> Vec<i32> {
    text.split_whitespace().map(|n| n.parse().unwrap()).collect()
}

/// "L T R B cols A-B ..." (device, origin 400) as runs from the origin.
fn runs(ink: &str) -> Vec<(i32, i32)> {
    let Some((_, cols)) = ink.split_once(" cols ") else { return Vec::new() };
    cols.split_whitespace()
        .filter_map(|r| r.split_once('-'))
        .map(|(a, b)| (a.parse::<i32>().unwrap() - 400, b.parse::<i32>().unwrap() - 400))
        .collect()
}

/// MS Sans Serif's lines at no height, by (mode, string).
fn measured() -> Vec<((String, String), Line)> {
    let mut lines = Vec::new();
    let mut face = "";
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            face = rest.trim_end_matches('"');
            continue;
        }
        let Some((mode, rest)) = line.split_once(" h 0 s ") else { continue };
        if face != "MS Sans Serif" {
            continue;
        }
        let (string, rest) = rest.split_once(" ext ").unwrap();
        let (_, rest) = rest.split_once(" ssa ").unwrap();
        let (size, rest) = rest.split_once(" lw ").unwrap();
        let (lw, rest) = rest.split_once(" place ").unwrap();
        let (_, rest) = rest.split_once(" adv ").unwrap();
        let (adv, rest) = rest.split_once(" abc ").unwrap();
        let (_, rest) = rest.split_once(" text ").unwrap();
        let (text, rest) = rest.split_once(" out ").unwrap();
        let (out, sto) = rest.split_once(" sto ").unwrap();
        let line = Line { size: numbers(size)[1], lw: numbers(lw), adv: numbers(adv), text: runs(text), out: runs(out), sto: runs(sto) };
        lines.push(((mode.to_string(), string.to_string()), line));
    }
    lines
}

const MM_TEXT: u32 = 1;
const MM_ANISOTROPIC: u32 = 8;

/// The probe's modes: the mapping mode, window and viewport extents and
/// the world transform's scale.
const MODES: [(&str, u32, (i32, i32), (i32, i32), f32); 11] = [
    ("text", MM_TEXT, (0, 0), (0, 0), 1.0),
    ("a2", MM_ANISOTROPIC, (1, 1), (2, 2), 1.0),
    ("a3", MM_ANISOTROPIC, (1, 1), (3, 3), 1.0),
    ("a15", MM_ANISOTROPIC, (2, 2), (3, 3), 1.0),
    ("d3", MM_ANISOTROPIC, (3, 3), (2, 2), 1.0),
    ("x2", MM_ANISOTROPIC, (1, 1), (2, 1), 1.0),
    ("y2", MM_ANISOTROPIC, (1, 1), (1, 2), 1.0),
    ("x3y2", MM_ANISOTROPIC, (1, 1), (3, 2), 1.0),
    ("x15y2", MM_ANISOTROPIC, (2, 1), (3, 2), 1.0),
    ("x7y5", MM_ANISOTROPIC, (4, 4), (7, 5), 1.0),
    ("w2", MM_TEXT, (0, 0), (0, 0), 2.0),
];

/// Where the logical origin is on the device.
const ORIGIN: i32 = 20;

/// A white DC in `mode`, its origin at device (20, 20), with MS Sans
/// Serif at no height and the probe's string at 0x1000.
fn dc(ctx: &ApiContext, memory: &mut Sparse, mode: &(&str, u32, (i32, i32), (i32, i32), f32), text: &str) -> (u32, u32) {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, W, H]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, W, H, 0x00FF_0062]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    let &(_, map, window, viewport, world) = mode;
    gdi(ctx, memory, "SetMapMode", &[hdc, map]);
    if map == MM_ANISOTROPIC {
        gdi(ctx, memory, "SetWindowExtEx", &[hdc, window.0 as u32, window.1 as u32, 0]);
        gdi(ctx, memory, "SetViewportExtEx", &[hdc, viewport.0 as u32, viewport.1 as u32, 0]);
    }
    gdi(ctx, memory, "SetViewportOrgEx", &[hdc, ORIGIN as u32, ORIGIN as u32, 0]);
    if world != 1.0 {
        gdi(ctx, memory, "SetGraphicsMode", &[hdc, 2]);
        let xform: Vec<u8> = [world, 0.0, 0.0, world, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x600, &xform);
        assert_eq!(gdi(ctx, memory, "SetWorldTransform", &[hdc, 0x600]), 1);
    }
    let mut logfont = vec![0u8; 60];
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[23] = 1;
    logfont[28..41].copy_from_slice(b"MS Sans Serif");
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    (hdc, put(memory, 0x1000, text))
}

/// The inked runs of columns, from the origin.
fn inked_runs(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<(i32, i32)> {
    // (GetPixel's points are logical: read the device as it is.)
    gdi(ctx, memory, "ModifyWorldTransform", &[hdc, 0, 1]);
    gdi(ctx, memory, "SetMapMode", &[hdc, MM_TEXT]);
    gdi(ctx, memory, "SetViewportOrgEx", &[hdc, 0, 0, 0]);
    let p = pixels(ctx, memory, hdc);
    let inked: Vec<bool> = (0..W).map(|x| (0..H).any(|y| p[(y * W + x) as usize] != 0xFFFFFF)).collect();
    let mut out = Vec::new();
    let mut start = None;
    for (x, &ink) in inked.iter().chain([false].iter()).enumerate() {
        match (ink, start) {
            (true, None) => start = Some(x as i32),
            (false, Some(s)) => {
                out.push((s - ORIGIN, x as i32 - 1 - ORIGIN));
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// What OTW gives for the probe's line in `mode`.
fn ours(ctx: &ApiContext, memory: &mut Sparse, mode: &(&str, u32, (i32, i32), (i32, i32), f32), text: &str) -> Line {
    let mut line = Line::default();
    let (hdc, len) = dc(ctx, memory, mode, text);
    // (TextOutW is ExtTextOutW without options here.)
    assert_eq!(gdi(ctx, memory, "ExtTextOutW", &[hdc, 0, 0, 0, 0, 0x1000, len, 0]), 1);
    line.text = inked_runs(ctx, memory, hdc);

    let (hdc, _) = dc(ctx, memory, mode, text);
    let hr = usp(ctx, memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS, 0, 0, 0, 0, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    let ssa = memory.read_u32(0x800).unwrap();
    let size = usp(ctx, memory, "ScriptString_pSize", &[ssa]);
    line.size = memory.read_u32(size).unwrap() as i32;
    assert_eq!(usp(ctx, memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
    line.lw = i32s(memory, 0xA00, len as usize);
    assert_eq!(usp(ctx, memory, "ScriptStringOut", &[ssa, 0, 0, 0, 0, 0, 0, 0]), S_OK);
    line.out = inked_runs(ctx, memory, hdc);

    let (hdc, _) = dc(ctx, memory, mode, text);
    assert_eq!(usp(ctx, memory, "ScriptItemize", &[0x1000, len, 16, 0, 0, 0x2000, 0x2180]), S_OK);
    let _ = memory.write_u32(0x2200, 0);
    assert_eq!(usp(ctx, memory, "ScriptShape", &[hdc, 0x2200, 0x1000, len, 64, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK);
    let glyphs = memory.read_u32(0x2600).unwrap();
    assert_eq!(usp(ctx, memory, "ScriptPlace", &[hdc, 0x2200, 0x2300, glyphs, 0x2500, 0x2004, 0x2700, 0x2800, 0x2900]), S_OK);
    line.adv = i32s(memory, 0x2700, glyphs as usize);
    assert_eq!(usp(ctx, memory, "ScriptTextOut", &[hdc, 0x2200, 0, 0, 0, 0, 0x2004, 0, 0, 0x2300, glyphs, 0x2700, 0, 0x2800]), S_OK);
    line.sto = inked_runs(ctx, memory, hdc);
    line
}

/// OTW's Uniscribe on a raster font's scaled DC is Windows': ScriptPlace's
/// advances, ScriptStringAnalyse's widths and the places ScriptStringOut
/// and ScriptTextOut draw each glyph at (the device columns they ink,
/// where TextOutW's are Windows' own), for MS Sans Serif at no height in
/// every mode of the probe, but the lines listed.
#[test]
fn uniscribe_draws_a_raster_fonts_logical_advances_at_their_device_places() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let windows = measured();
    let find = |mode: &str, string: &str| &windows.iter().find(|(k, _)| k.0 == mode && k.1 == string).unwrap_or_else(|| panic!("{mode} {string}")).1;
    let mut differ: Vec<String> = Vec::new();
    let mut checked = 0;
    for (string, text) in STRINGS {
        let plain = ours(&ctx, &mut memory, &MODES[0], text);
        let theirs = find("text", string);
        // MM_TEXT: the face's widths are Windows'.
        assert_eq!((&plain.adv, &plain.lw, plain.size), (&theirs.adv, &theirs.lw, theirs.size), "{string}");
        for mode in &MODES {
            let (name, ..) = *mode;
            let line = ours(&ctx, &mut memory, mode, text);
            let want = find(name, string);
            let at = |what: &str| format!("{name} {string} {what}");
            if line.adv != want.adv {
                differ.push(at("adv"));
            }
            if line.lw != want.lw {
                differ.push(at("lw"));
            }
            if line.size != want.size {
                differ.push(at("size"));
            }
            // TextOutW is Windows' (#1255), its glyphs' ink too: the
            // inked columns are Windows' own.
            assert_eq!(line.text, want.text, "{}", at("text"));
            for (what, ours, windows) in [("out", &line.out, &want.out), ("sto", &line.sto, &want.sto)] {
                if ours != windows {
                    differ.push(at(what));
                }
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 33);
    // (At 3/2, 2/3 and 7/4 ScriptStringOut draws the items after some
    // a unit before their logical places, no rule found: #1366's notes.)
    let known = [
        "a15 hello out",
        "x15y2 hello out",
        "a15 narrow out",
        "d3 narrow out",
        "x15y2 narrow out",
        "x7y5 narrow out",
    ];
    assert_eq!(differ, known);
}

/// `testdata/usp1366-windows.txt`: what usp1289.c's second round of
/// #1366 (`usp1289.exe 1366b`, run 51057672400, Server 2025 and 2022
/// the same) printed for MS Sans Serif at no height: ScriptPlace's
/// advances of four strings in modes that shrink a unit to 2/3, 2/5,
/// 4/5, 4/7, 3/5 and 1/3 of a pixel and grow it to 3/2, 4/3, 5/4, 7/4
/// and 5/2. ("again" and "other": the same call again on the cache, and
/// on a cache used for "lll" first, are the same advances.)
const WINDOWS_1366: &str = include_str!("testdata/usp1366-windows.txt");

/// ScriptPlace's advances of `text` on a DC whose window is `window`
/// and viewport `viewport` along and up.
fn placed(ctx: &ApiContext, memory: &mut Sparse, window: i32, viewport: i32, text: &str) -> Vec<i32> {
    let (hdc, len) = dc(ctx, memory, &("", MM_ANISOTROPIC, (window, window), (viewport, viewport), 1.0), text);
    assert_eq!(usp(ctx, memory, "ScriptItemize", &[0x1000, len, 16, 0, 0, 0x2000, 0x2180]), S_OK);
    let _ = memory.write_u32(0x2200, 0);
    assert_eq!(usp(ctx, memory, "ScriptShape", &[hdc, 0x2200, 0x1000, len, 64, 0x2004, 0x2300, 0x2400, 0x2500, 0x2600]), S_OK);
    let glyphs = memory.read_u32(0x2600).unwrap();
    assert_eq!(usp(ctx, memory, "ScriptPlace", &[hdc, 0x2200, 0x2300, glyphs, 0x2500, 0x2004, 0x2700, 0x2800, 0x2900]), S_OK);
    i32s(memory, 0x2700, glyphs as usize)
}

/// ScriptPlace gives a raster font's glyphs each device advance scaled
/// back, then snaps each sum along the run to the device's pixels and
/// back (#1366): where a unit is finer than a pixel the same glyph's
/// advance varies along the run ('l', 4.5 units: 5 6 4 at 2/3), as
/// Windows gives in every line of the probe.
#[test]
fn scriptplace_snaps_a_raster_runs_places_to_the_device_pixels() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let strings = [("ells", "llllllllllll"), ("ays", "AAAAAAAAAAAA"), ("la", "lAlAlAlAlAlA"), ("hello", "Hello, World")];
    let modes = [("a15", 2, 3), ("a43", 3, 4), ("a54", 4, 5), ("a74", 4, 7), ("a52", 2, 5), ("d3", 3, 2), ("d52", 5, 2), ("d54", 5, 4), ("d74", 7, 4), ("d53", 5, 3), ("d31", 3, 1)];
    let mut checked = 0;
    let mut differ = Vec::new();
    for line in WINDOWS_1366.lines().filter(|l| l.starts_with("p 0 ")) {
        let t: Vec<&str> = line.split_whitespace().collect();
        let (mode, string) = (t[2], t[4]);
        let adv: Vec<i32> = t[6..t.iter().position(|&w| w == "again").unwrap()].iter().map(|n| n.parse().unwrap()).collect();
        let &(_, window, viewport) = modes.iter().find(|m| m.0 == mode).unwrap();
        let text = strings.iter().find(|s| s.0 == string).unwrap().1;
        if placed(&ctx, &mut memory, window, viewport, text) != adv {
            differ.push(format!("{mode} {string}"));
        }
        checked += 1;
    }
    assert_eq!(checked, 44);
    // (Window 7 to viewport 4, "Hello, World": Windows' second 'l' is 3
    // where the rule gives 5 and the places after it one pixel on; no
    // rule found, #1366.)
    assert_eq!(differ, ["d74 hello"]);
}

/// The rule the lines show, on the doubling mode: ScriptPlace scales
/// each device advance back on its own (MS Sans Serif's 9 8 3 7 8 are
/// 5 4 2 4 4, 19 in all), ScriptStringAnalyse the line's places (5 4 1 4 4,
/// 18, GetTextExtentPoint32W's), and ScriptTextOut and ScriptStringOut
/// draw each glyph twice its logical place along: "Ab cd"'s 'c' at
/// device 22 and 20, TextOutW's at 20.
#[test]
fn uniscribe_on_a_doubling_dc_draws_its_advances_doubled() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let line = ours(&ctx, &mut memory, &MODES[1], "Ab cd");
    let plain = ours(&ctx, &mut memory, &MODES[0], "Ab cd");
    assert_eq!(line.adv, [5, 4, 2, 4, 4]);
    assert_eq!(line.lw, [5, 4, 1, 4, 4]);
    assert_eq!(line.size, 18);
    // 'c' and 'd', the third and fourth runs; MM_TEXT's 'c' at 20.
    let c = plain.text[2].0;
    assert_eq!((line.sto[2].0 - c, line.sto[3].0 - plain.text[3].0), (2, 3));
    assert_eq!((line.out[2].0 - c, line.out[3].0 - plain.text[3].0), (0, 1));
}
