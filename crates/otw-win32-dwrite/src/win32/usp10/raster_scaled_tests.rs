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
//! advances before it times the scale; ScriptStringOut puts each item
//! of a line where GDI's current position after the whole line says
//! (#1393, `testdata/usp1393-windows.txt`). MS Sans Serif's cell of 16
//! has Windows' widths in OTW, so its lines are replayed to the unit;
//! what OTW does not yet match is listed (Windows' rule there is not
//! known).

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

/// Where the logical origin is on the device. The probe's is 400, and
/// where ScriptStringOut puts a line's items depends on it (GDI's
/// current position, `updated_cp_x`, #1393): 64 is 400 less a multiple
/// of 42, so every viewport extent of the probe's modes (1, 2, 3 and 7)
/// takes it back as it takes 400.
const ORIGIN: i32 = 64;

/// Where the logical origin is down the device.
const TOP: i32 = 20;

/// A white DC in `mode`, its origin at device (ORIGIN, TOP), with MS
/// Sans Serif at no height and the probe's string at 0x1000.
fn dc(ctx: &ApiContext, memory: &mut Sparse, mode: &(&str, u32, (i32, i32), (i32, i32), f32), text: &str) -> (u32, u32) {
    dc_at(ctx, memory, mode, text, ORIGIN)
}

/// [`dc`] with the origin at device (`origin`, TOP).
fn dc_at(ctx: &ApiContext, memory: &mut Sparse, mode: &(&str, u32, (i32, i32), (i32, i32), f32), text: &str, origin: i32) -> (u32, u32) {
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
    gdi(ctx, memory, "SetViewportOrgEx", &[hdc, origin as u32, TOP as u32, 0]);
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
    inked_runs_from(ctx, memory, hdc, ORIGIN)
}

/// The inked runs of columns, from device column `origin`.
fn inked_runs_from(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, origin: i32) -> Vec<(i32, i32)> {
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
                out.push((s - origin, x as i32 - 1 - origin));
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
    // (At 3/2, 2/3 and 7/4 ScriptStringOut draws some items a unit
    // before their logical places: where GDI's current position lost a
    // unit over the line, #1393.)
    assert_eq!(differ, Vec::<String>::new());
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
    // (Window 7 to viewport 4, "Hello, World", Windows' since the device
    // places are taken back over the single precision reciprocal,
    // 1.7499999 there: `gdi::mapping::Back::x`, #1441, #1481.)
    assert_eq!(differ, Vec::<String>::new());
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

/// `testdata/usp1393-windows.txt`: what usp1289.c printed for #1393 on
/// Windows Server 2025 (Server 2022 the same, line for line): `1393 N`
/// (run 51133510349, viewport origin 400; run 51135185449, 20 and 7),
/// each case in a process of its own, ScriptStringOut's line of MS Sans
/// Serif at no height in thirteen modes, with the NtGdiExtTextOutW calls
/// it made ("t"). (Rounds `1393b` and `1393c`, where TA_UPDATECP leaves
/// the current position, are GDI's: core's `gdi/testdata/cp1438-windows.txt`.)
const WINDOWS_1393: &str = include_str!("testdata/usp1393-windows.txt");

/// The window and viewport extents along and up of the rounds' modes.
fn extents_1393(mode: &str) -> ((i32, i32), (i32, i32)) {
    match mode {
        "a15" => ((2, 2), (3, 3)),
        "a43" => ((3, 3), (4, 4)),
        "a54" => ((4, 4), (5, 5)),
        "a74" => ((4, 4), (7, 7)),
        "a52" => ((2, 2), (5, 5)),
        "a2" => ((1, 1), (2, 2)),
        "a73" => ((3, 3), (7, 7)),
        "a1310" => ((10, 10), (13, 13)),
        "d3" => ((3, 3), (2, 2)),
        "d2" => ((2, 2), (1, 1)),
        "d52" => ((5, 5), (2, 2)),
        "d54" => ((5, 5), (4, 4)),
        "d74" => ((7, 7), (4, 4)),
        "d53" => ((5, 5), (3, 3)),
        "d31" => ((3, 3), (1, 1)),
        "d97" => ((9, 9), (7, 7)),
        "x15y2" => ((2, 1), (3, 2)),
        "x7y5" => ((4, 4), (7, 5)),
        _ => panic!("{mode}"),
    }
}

/// A DC's attributes in an anisotropic mode of the rounds.
fn attrs_1393(mode: &str, viewport_org: i32, window_org: i32) -> gdi::DcAttrs {
    let (window_ext, viewport_ext) = extents_1393(mode);
    gdi::DcAttrs { map_mode: MM_ANISOTROPIC, window_ext, viewport_ext, viewport_org: (viewport_org, 400), window_org: (window_org, 0), ..Default::default() }
}

/// Where GDI leaves TA_UPDATECP's position after text from 0 to `end`.
fn cp_after(attrs: &gdi::DcAttrs, end: i32) -> i32 {
    super::ssa::updated_cp_x(attrs, end).unwrap_or(end)
}

/// Uniscribe asks GDI where TA_UPDATECP leaves the position on a scaled
/// DC (`gdi::cp`, whose replay of usp1289.c's rounds 1393b and 1393c
/// runs against ExtTextOutW itself, #1438): at origin 400, 3/2 keeps
/// only even ends (49 is 48); at origin 0 nothing is lost. Not asked in
/// MM_TEXT, under a world transform or on a mirrored DC.
#[test]
fn uniscribe_asks_gdi_where_ta_updatecp_leaves_the_position() {
    let a15 = attrs_1393("a15", 400, 0);
    assert_eq!((cp_after(&a15, 49), cp_after(&a15, 48), cp_after(&a15, 31)), (48, 48, 30));
    assert_eq!(cp_after(&attrs_1393("a15", 0, 0), 49), 49);
    assert_eq!(super::ssa::updated_cp_x(&gdi::DcAttrs::default(), 49), None);
    let world = gdi::DcAttrs { world: [1.5, 0.0, 0.0, 1.0, 0.0, 0.0], ..attrs_1393("a15", 400, 0) };
    assert_eq!(super::ssa::updated_cp_x(&world, 49), None);
}

/// A case of round 1393: the mode, the string, the viewport origin, the
/// items' first characters, the logical widths, ScriptStringOut's ink
/// at x 0, 1 and 2 (device columns less 400), and its ExtTextOutW calls'
/// x, lpDx and current position after.
struct Case1393 {
    mode: String,
    text: &'static str,
    org: i32,
    items: Vec<usize>,
    lw: Vec<i32>,
    ink: [Vec<(i32, i32)>; 3],
    calls: Vec<(i32, Vec<i32>, i32)>,
}

fn cases_1393() -> Vec<Case1393> {
    let strings = [("hello", "Hello, World"), ("narrow", "il.Wmi|1"), ("commas", "l,l,l,l,l,l,l,l,l,l,l,l,"), ("pairs", "ll,ll,ll,ll,ll,ll,ll,ll,"), ("bars", "A|A|A|A|A|A|A|A|A|A|")];
    let cols = |spec: &[&str]| -> Vec<(i32, i32)> {
        spec.iter()
            .map(|r| {
                // "A-B", either negative ("-379--372").
                let at = r[1..].find('-').unwrap() + 1;
                (r[..at].parse().unwrap(), r[at + 1..].parse().unwrap())
            })
            .collect()
    };
    let mut cases: Vec<Case1393> = Vec::new();
    for line in WINDOWS_1393.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        match t.first() {
            Some(&"case") => cases.push(Case1393 {
                mode: t[2].to_string(),
                text: strings.iter().find(|s| s.0 == t[4]).unwrap().1,
                org: t[6].parse().unwrap(),
                items: Vec::new(),
                lw: Vec::new(),
                ink: [Vec::new(), Vec::new(), Vec::new()],
                calls: Vec::new(),
            }),
            Some(&"fresh") => {
                let at = |w: &str| t.iter().position(|&v| v == w).unwrap();
                let c = cases.last_mut().unwrap();
                c.items = t[at("items") + 1..at("lw")].iter().map(|n| n.parse().unwrap()).collect();
                c.lw = t[at("lw") + 1..at("cpx")].iter().map(|n| n.parse().unwrap()).collect();
                c.ink = [cols(&t[at("out") + 1..at("x1")]), cols(&t[at("x1") + 1..at("x2")]), cols(&t[at("x2") + 1..])];
            }
            Some(&"t") => {
                let at = |w: &str| t.iter().position(|&v| v == w).unwrap();
                let dx = t[at("dx") + 1..at("after")].iter().map(|n| n.parse().unwrap()).collect();
                cases.last_mut().unwrap().calls.push((t[3].parse().unwrap(), dx, t[at("after") + 1].parse().unwrap()));
            }
            _ => {}
        }
    }
    cases
}

/// Where ScriptStringOut puts each item of a raster font's line is
/// Windows' in every case of round 1393 (65 at viewport origin 400, 13
/// each at 20 and 7): it first draws nothing as wide as the line with
/// TA_UPDATECP from 0 (one blank, lpDx the line's width), then each
/// item TA_LEFT at x plus its logical place times where GDI's position
/// ended over the line's width, halves up, with the logical widths as
/// its lpDx. At 3/2 "Hello, World" ends at 48 of 49 and its items are
/// at 0, 21 and 24; at 2/5 "l,l,l,..." (192) ends at 190 and loses a
/// unit at its eighth item and another at its twentieth.
#[test]
fn script_string_out_spreads_gdis_lost_units_over_a_lines_items() {
    let cases = cases_1393();
    assert_eq!(cases.len(), 65 + 13 + 13);
    for case in &cases {
        let attrs = attrs_1393(&case.mode, case.org, 0);
        let total: i32 = case.lw.iter().sum();
        let (first, items) = case.calls.split_first().unwrap();
        assert_eq!((first.0, &first.1, first.2), (0, &vec![total], cp_after(&attrs, total)), "{} {}", case.mode, case.text);
        // (Each item's glyphs, one a character here.)
        let bounds: Vec<usize> = case.items.iter().copied().chain([case.lw.len()]).collect();
        let lengths: Vec<usize> = bounds.windows(2).map(|w| w[1] - w[0]).collect();
        let starts = super::ssa::raster_item_starts(&attrs, 0, &case.lw, &lengths).unwrap_or_else(|| bounds[..lengths.len()].iter().map(|&b| case.lw[..b].iter().sum()).collect());
        let windows: Vec<i32> = items.iter().map(|c| c.0).collect();
        assert_eq!(starts, windows, "{} {} org {}", case.mode, case.text, case.org);
        for (k, call) in items.iter().enumerate() {
            assert_eq!(call.1, case.lw[bounds[k]..bounds[k + 1]], "{} {}", case.mode, case.text);
        }
    }
    let hello = cases.iter().find(|c| c.mode == "a15" && c.text == "Hello, World" && c.org == 400).unwrap();
    assert_eq!(hello.calls.iter().map(|c| c.0).collect::<Vec<_>>(), [0, 0, 21, 24]);
}

/// ScriptStringOut's ink is Windows' at x 0, 1 and 2 for every line of
/// round 1393 drawn at a viewport origin the test's DC holds (20 and
/// 7: thirteen cases each, among them 3/2's, 2/3's and 7/4's that lose
/// a unit over the line).
#[test]
fn script_string_out_draws_a_scaled_raster_lines_items_where_windows_does() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let mut checked = 0;
    let mut differ = Vec::new();
    for case in cases_1393().iter().filter(|c| c.org != 400) {
        let (window, viewport) = extents_1393(&case.mode);
        let mode = ("", MM_ANISOTROPIC, window, viewport, 1.0);
        for (x, want) in case.ink.iter().enumerate() {
            checked += 1;
            let at = format!("{} {} org {} x {x}", case.mode, case.text, case.org);
            let (hdc, len) = dc_at(&ctx, &mut memory, &mode, case.text, case.org);
            let hr = usp(&ctx, &mut memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS, 0, 0, 0, 0, 0, 0, 0x800]);
            assert_eq!(hr, S_OK);
            let ssa = memory.read_u32(0x800).unwrap();
            assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
            // (The places follow the logical widths: where those are
            // not Windows' the ink is not compared.)
            if i32s(&mut memory, 0xA00, len as usize) != case.lw {
                differ.push(format!("{at} lw"));
                continue;
            }
            assert_eq!(usp(&ctx, &mut memory, "ScriptStringOut", &[ssa, x as u32, 0, 0, 0, 0, 0, 0]), S_OK);
            let ours = inked_runs_from(&ctx, &mut memory, hdc, case.org);
            // (The probe's columns are the device's less 400.)
            let want: Vec<(i32, i32)> = want.iter().map(|&(a, b)| (a + 400 - case.org, b + 400 - case.org)).collect();
            if ours != want {
                differ.push(at);
            }
        }
    }
    assert_eq!(checked, 26 * 3);
    // (At 4/7 "Hello, World" is 17 14 6 5 ...: its places' halves go
    // down there, #1437.)
    assert_eq!(differ, Vec::<String>::new());
}

/// Round 1437 of usp1289.c (#1437, run 51190652584, Server 2025 and 2022
/// the same): MS Sans Serif at no height, window W viewport V both ways,
/// at scales where 1 over the single precision V/W, itself in single
/// precision, is a little under W/V (7/4, 7/2, 13/8, 13/4, 15/8, 15/4,
/// 15/2) and where it is W/V (9/2, 11/2, 11/4, 9/8, 3/2, 5/4). Each line
/// GetTextExtentExPointW's width, GetCharWidth32W, ScriptStringAnalyse's
/// logical widths and size and ScriptPlace's advances by item.
const WINDOWS_1437: &str = include_str!("testdata/usp1437-windows.txt");

/// ScriptStringAnalyse's logical widths of a raster font's line are its
/// device places in each item scaled back over that reciprocal, halves
/// up: at 7/4 "Hello" (device places 10 18 21 24 32) is 17 14 6 5 14,
/// 17.5 and 31.5 going down, at 9/8 "World" 15 9 4 4 9 with 31.5 going
/// up; Windows' in all 52 lines.
#[test]
fn raster_logical_widths_scale_places_back_over_the_single_precision_reciprocal() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let strings = [("hello", "Hello, World"), ("narrow", "il.Wmi|1"), ("pairs", "ll,ll,ll,ll,"), ("ascii", "Ab cd")];
    let mut extents = (0, 0);
    let mut checked = 0;
    for line in WINDOWS_1437.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        if t[0] == "m" {
            extents = (t[2].parse().unwrap(), t[3].parse().unwrap());
            continue;
        }
        let at = |w: &str| t.iter().position(|&v| v == w).unwrap();
        let want: Vec<i32> = t[at("lw") + 1..at("size")].iter().map(|n| n.parse().unwrap()).collect();
        let text = strings.iter().find(|s| s.0 == t[2]).unwrap().1;
        let mode = ("", MM_ANISOTROPIC, (extents.0, extents.0), (extents.1, extents.1), 1.0);
        let (hdc, len) = dc_at(&ctx, &mut memory, &mode, text, 400);
        let hr = usp(&ctx, &mut memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS, 0, 0, 0, 0, 0, 0, 0x800]);
        assert_eq!(hr, S_OK);
        let ssa = memory.read_u32(0x800).unwrap();
        assert_eq!(usp(&ctx, &mut memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
        assert_eq!(i32s(&mut memory, 0xA00, len as usize), want, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 52);
}
