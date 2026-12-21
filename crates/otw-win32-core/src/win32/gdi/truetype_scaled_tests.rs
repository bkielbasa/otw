//! TrueType fonts on a DC that scales without turning (#1254):
//! `testdata/hfont1254-windows.txt` is what
//! scripts/windows-oracle/hfont1254.c printed on Windows Server 2025 (run
//! 50881566649; Server 2022 the same but for GetGlyphOutline's box of
//! the 1 and 2 pixel fonts of MM_HIMETRIC and MM_TWIPS): for DejaVu Sans,
//! DejaVu Serif, Liberation Sans (and bold), Carlito and Selawik, loaded
//! from OTW's own files, in eighteen modes at sixteen heights and widths,
//! TEXTMETRIC, the extent of "Hello, World", GetTextExtentExPoint's
//! extents of it, the extent of a long line, GetCharWidth32 and
//! GetCharABCWidths of 'W' and 'i', GetGlyphOutline's GGO_METRICS of 'W',
//! GetOutlineTextMetrics and the device box of the ink of "Hello" drawn by
//! TextOut at the logical origin, device (400, 400).
//!
//! Windows makes the font on the device, square there, at the LOGFONT's
//! size there, and scales what it answers back to logical units
//! (`ttfont::Font::realize_scaled_in`); OTW does so now. Each test holds
//! how many values differ per mode, so that none is lost and a gain is
//! seen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::*;
use crate::win32::ttfont;

const WINDOWS: &str = include_str!("testdata/hfont1254-windows.txt");

/// The fields of a line, in the probe's order, and how many numbers each
/// has.
const FIELDS: [(&str, usize); 9] = [("tm", 7), ("ext", 2), ("exex", 12), ("long", 1), ("cw", 2), ("abc", 6), ("gm", 6), ("otm", 17), ("ink", 5)];

struct Line {
    face: String,
    weight: i32,
    mode: String,
    height: i32,
    width: i32,
    /// Per field of `FIELDS` its numbers (the ink's empty: none drawn).
    values: Vec<Vec<i32>>,
}

impl Line {
    fn field(&self, name: &str) -> &[i32] {
        &self.values[FIELDS.iter().position(|f| f.0 == name).unwrap()]
    }
}

fn measured() -> Vec<Line> {
    let (mut face, mut weight) = (String::new(), 0);
    let mut lines = Vec::new();
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (name, rest) = rest.split_once("\" weight ").unwrap();
            face = name.to_string();
            weight = rest.split_once(':').unwrap().0.parse().unwrap();
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() < 6 || words[1] != "h" {
            continue;
        }
        let mut values = Vec::new();
        let mut at = 5;
        for (name, count) in FIELDS {
            assert_eq!(words[at], name, "{line}");
            let numbers: Vec<i32> = words[at + 1..].iter().take_while(|w| w.parse::<i32>().is_ok()).take(count).map(|w| w.parse().unwrap()).collect();
            at += 1 + numbers.len() + usize::from(words.get(at + 1) == Some(&"none"));
            values.push(numbers);
        }
        lines.push(Line { face: face.clone(), weight, mode: words[0].to_string(), height: words[2].parse().unwrap(), width: words[4].parse().unwrap(), values });
    }
    lines
}

const MM_TEXT: u32 = 1;
const MM_ANISOTROPIC: u32 = 8;

/// A mode of the probe: the mapping mode, the window and viewport extents
/// (MM_ANISOTROPIC) and the world transform's scale (GM_ADVANCED).
struct Mode {
    name: &'static str,
    map: u32,
    window: (i32, i32),
    viewport: (i32, i32),
    world: Option<(f32, f32)>,
}

const fn mode(name: &'static str, map: u32, window: (i32, i32), viewport: (i32, i32), world: Option<(f32, f32)>) -> Mode {
    Mode { name, map, window, viewport, world }
}

/// hfont1254.c's modes, in its order.
const MODES: [Mode; 18] = [
    mode("text", MM_TEXT, (1, 1), (1, 1), None),
    mode("x2", MM_ANISOTROPIC, (1, 1), (2, 2), None),
    mode("x3", MM_ANISOTROPIC, (1, 1), (3, 3), None),
    mode("half", MM_ANISOTROPIC, (2, 2), (1, 1), None),
    mode("d3", MM_ANISOTROPIC, (3, 3), (2, 2), None),
    mode("x3by2", MM_ANISOTROPIC, (2, 2), (3, 3), None),
    mode("x2y3", MM_ANISOTROPIC, (1, 1), (2, 3), None),
    mode("x3y2", MM_ANISOTROPIC, (1, 1), (3, 2), None),
    mode("x1y2", MM_ANISOTROPIC, (1, 1), (1, 2), None),
    mode("x2y1", MM_ANISOTROPIC, (1, 1), (2, 1), None),
    mode("x2yneg2", MM_ANISOTROPIC, (1, 1), (2, -2), None),
    mode("lometric", 2, (1, 1), (1, 1), None),
    mode("himetric", 3, (1, 1), (1, 1), None),
    mode("loenglish", 4, (1, 1), (1, 1), None),
    mode("twips", 6, (1, 1), (1, 1), None),
    mode("w2", MM_TEXT, (1, 1), (1, 1), Some((2.0, 2.0))),
    mode("w1y3", MM_TEXT, (1, 1), (1, 1), Some((1.0, 3.0))),
    mode("whalf", MM_TEXT, (1, 1), (1, 1), Some((0.5, 0.5))),
];

fn set_mode(ctx: &ApiContext, memory: &mut Reads, hdc: u32, mode: &Mode) {
    gdi(ctx, memory, "SetMapMode", &[hdc, mode.map]);
    if mode.map == MM_ANISOTROPIC {
        gdi(ctx, memory, "SetWindowExtEx", &[hdc, mode.window.0 as u32, mode.window.1 as u32, 0]);
        gdi(ctx, memory, "SetViewportExtEx", &[hdc, mode.viewport.0 as u32, mode.viewport.1 as u32, 0]);
    }
    if let Some((x, y)) = mode.world {
        gdi(ctx, memory, "SetGraphicsMode", &[hdc, 2]);
        let xform: Vec<u8> = [x, 0.0, 0.0, y, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x600, &xform);
        assert_eq!(gdi(ctx, memory, "SetWorldTransform", &[hdc, 0x600]), 1, "{}", mode.name);
    }
}

/// CreateFontIndirectA of a LOGFONT with this face, weight, height and
/// width, selected into the DC.
fn select_font(ctx: &ApiContext, memory: &mut Reads, hdc: u32, face: &str, weight: i32, height: i32, width: i32) {
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[4..8].copy_from_slice(&width.to_le_bytes());
    logfont[16..20].copy_from_slice(&weight.to_le_bytes());
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
}

const TEXT: &str = "Hello, World";
const LONG: &str = "The quick brown fox jumps over the lazy dog 0123456789 WAVE iiii";

fn utf16(memory: &mut Reads, at: u32, text: &str) -> u32 {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    memory.write_bytes(at, &units);
    text.encode_utf16().count() as u32
}

fn ints(memory: &mut Reads, at: u32, n: usize) -> Vec<i32> {
    words(memory, at, n).into_iter().map(|w| w as i32).collect()
}

/// OTW's values of a line's fields but the ink, as the calls give them.
fn measure(ctx: &ApiContext, memory: &mut Reads, hdc: u32) -> Vec<Vec<i32>> {
    assert_eq!(gdi(ctx, memory, "GetTextMetricsW", &[hdc, 0xA00]), 1);
    let tm = ints(memory, 0xA00, 7);
    let n = utf16(memory, 0x900, TEXT);
    gdi(ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x900, n, 0xB00]);
    let ext = ints(memory, 0xB00, 2);
    gdi(ctx, memory, "GetTextExtentExPointW", &[hdc, 0x900, n, 0, 0, 0xC00, 0xB08]);
    let exex = ints(memory, 0xC00, n as usize);
    let long = utf16(memory, 0x900, LONG);
    gdi(ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x900, long, 0xB00]);
    let long = ints(memory, 0xB00, 1);
    gdi(ctx, memory, "GetCharWidth32W", &[hdc, 'W' as u32, 'W' as u32, 0xB10]);
    gdi(ctx, memory, "GetCharWidth32W", &[hdc, 'i' as u32, 'i' as u32, 0xB14]);
    let cw = ints(memory, 0xB10, 2);
    gdi(ctx, memory, "GetCharABCWidthsW", &[hdc, 'W' as u32, 'W' as u32, 0xB20]);
    gdi(ctx, memory, "GetCharABCWidthsW", &[hdc, 'i' as u32, 'i' as u32, 0xB2C]);
    let abc = ints(memory, 0xB20, 6);
    // The identity MAT2.
    memory.write_bytes(0xB40, &[0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]);
    gdi(ctx, memory, "GetGlyphOutlineW", &[hdc, 'W' as u32, 0, 0xB60, 0, 0, 0xB40]);
    let g = ints(memory, 0xB60, 5);
    let gm = vec![g[0], g[1], g[2], g[3], g[4] as i16 as i32, (g[4] >> 16) as i16 as i32];
    gdi(ctx, memory, "GetOutlineTextMetricsW", &[hdc, 0x800, 0x2000]);
    let o = |at: u32| ints(memory, 0x2000 + at, 1)[0];
    let otm = [96, 100, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140, 144, 192, 196, 184, 188].map(o).to_vec();
    vec![tm, ext, exex, long, cw, abc, gm, otm]
}

/// The device box of the ink of "Hello" drawn by TextOutW at the logical
/// origin, which is device (20, 20) here, moved to the probe's (400, 400).
fn ink(ctx: &ApiContext, memory: &mut Reads, mode: &Mode, face: &str, weight: i32, height: i32, width: i32) -> Vec<i32> {
    const W: i32 = 320;
    const H: i32 = 160;
    let (dc, bits) = section_dc(ctx, memory, W as u32, &vec![0x00FF_FFFF; (W * H) as usize], 0x1_0000);
    set_mode(ctx, memory, dc, mode);
    gdi(ctx, memory, "SetViewportOrgEx", &[dc, 20, 20, 0]);
    select_font(ctx, memory, dc, face, weight, height, width);
    gdi(ctx, memory, "SetBkMode", &[dc, 1]);
    let n = utf16(memory, 0x900, "Hello");
    assert_eq!(gdi(ctx, memory, "TextOutW", &[dc, 0, 0, 0x900, n]), 1);
    let pixels = words(memory, bits, (W * H) as usize);
    let mut bounds = [W, H, -1, -1];
    for (i, p) in pixels.iter().enumerate() {
        if p & 0xFF_FFFF != 0xFF_FFFF {
            let (x, y) = (i as i32 % W, i as i32 / W);
            bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x + 1), bounds[3].max(y + 1)];
        }
    }
    if bounds[2] < 0 {
        return Vec::new();
    }
    bounds.iter().map(|v| v + 380).collect()
}

fn ours(face: &str) -> bool {
    let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, face: face.as_bytes().to_vec() };
    ttfont::Font::realize(&ttfont::State::default(), &lf).is_some_and(|f| f.face.family == face || f.face.win_family == face)
}

/// Per mode, how many of the measured lines differ in each field (the ink
/// of DejaVu Sans and Liberation Sans only, by its box).
fn differences() -> Vec<(&'static str, [usize; 9])> {
    let (ctx, mut memory) = setup();
    let lines = measured();
    let mut out = Vec::new();
    for mode in &MODES {
        let mut counts = [0usize; 9];
        for line in lines.iter().filter(|l| l.mode == mode.name) {
            let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
            set_mode(&ctx, &mut memory, hdc, mode);
            select_font(&ctx, &mut memory, hdc, &line.face, line.weight, line.height, line.width);
            let got = measure(&ctx, &mut memory, hdc);
            for (k, values) in got.iter().enumerate() {
                // (OUTLINETEXTMETRIC's cap and x heights are not Windows'
                // in MM_TEXT either: left out.)
                let skip = |v: &[i32]| v.iter().enumerate().filter(|&(i, _)| k != 7 || !(4..=5).contains(&i)).map(|(_, v)| *v).collect::<Vec<i32>>();
                if skip(values) != skip(&line.values[k]) {
                    counts[k] += 1;
                    if std::env::var_os("OTW_SHOW_1254").is_some_and(|f| f == FIELDS[k].0) {
                        eprintln!("{} {} {} h {} w {}: {:?} windows {:?}", line.face, line.weight, mode.name, line.height, line.width, values, line.values[k]);
                    }
                }
            }
            if line.face == "DejaVu Sans" || (line.face == "Liberation Sans" && line.weight == 400) {
                let windows = line.field("ink");
                let got = ink(&ctx, &mut memory, mode, &line.face, line.weight, line.height, line.width);
                if got[..] != windows[..windows.len().min(4)] {
                    counts[8] += 1;
                    if std::env::var_os("OTW_SHOW_1254").is_some_and(|f| f == "ink") {
                        eprintln!("{} {} h {} w {}: ink {:?} windows {:?}", line.face, mode.name, line.height, line.width, got, windows);
                    }
                }
            }
        }
        out.push((mode.name, counts));
    }
    out
}

#[test]
fn the_measurements_are_all_there() {
    let lines = measured();
    assert_eq!(lines.len(), 6 * MODES.len() * 16);
    assert!(lines.iter().all(|l| l.values.iter().zip(FIELDS).all(|(v, (name, n))| v.len() == n || (name == "ink" && v.is_empty()))));
    assert_eq!(WINDOWS.lines().find(|l| l.starts_with("dpi")), Some("dpi 96 96"));
}

/// Per mode, the lines (of 96) where OTW is not Windows, by field: TEXTMETRIC,
/// the extent, GetTextExtentExPoint's extents, the long line's extent,
/// GetCharWidth32, GetCharABCWidths, GetGlyphOutline, OUTLINETEXTMETRIC
/// (but its cap and x heights) and the ink's box (of 32). Before #1254, in
/// logical units, x2 was [45, 76, 91, 92, 57, 87, 96, 96, 32], half [77,
/// 95, 95, 94, 84, 94, 96, 96, 32], d3 [66, 94, 96, 91, 74, 92, 96, 96,
/// 31], MM_LOMETRIC [76, 92, 96, 95, 86, 95, 96, 96, 32]. MM_TEXT's own
/// differences (the ABC widths, the glyph boxes and the ink of smoothing
/// OTW does not do as Windows, positive heights' OUTLINETEXTMETRIC) are in
/// every mode; MM_HIMETRIC and MM_TWIPS make fonts of one or two device
/// pixels of the explicit heights, which Windows sizes otherwise; a world
/// transform of 1 by 3 is not made on the device (`ttfont::device_scale`).
#[test]
fn a_truetype_font_on_a_scaled_dc_is_windows_but_in_these_lines() {
    if !ours("DejaVu Sans") {
        return;
    }
    let expected: [(&str, [usize; 9]); 18] = [
        ("text", [5, 2, 2, 2, 2, 42, 36, 24, 25]),
        ("x2", [3, 0, 0, 1, 0, 41, 27, 4, 26]),
        ("x3", [1, 0, 0, 0, 0, 42, 28, 0, 28]),
        ("half", [3, 0, 0, 3, 0, 34, 28, 3, 25]),
        ("d3", [9, 0, 0, 1, 0, 43, 26, 7, 25]),
        ("x3by2", [7, 0, 0, 2, 0, 43, 29, 6, 28]),
        ("x2y3", [1, 0, 0, 1, 0, 38, 27, 0, 29]),
        ("x3y2", [3, 0, 0, 0, 0, 40, 27, 4, 25]),
        ("x1y2", [5, 2, 2, 2, 2, 39, 29, 4, 25]),
        ("x2y1", [3, 0, 0, 1, 0, 41, 33, 2, 25]),
        ("x2yneg2", [3, 0, 0, 1, 0, 41, 27, 4, 26]),
        ("lometric", [7, 2, 20, 11, 0, 33, 24, 10, 25]),
        ("himetric", [87, 85, 88, 87, 84, 87, 87, 90, 31]),
        ("loenglish", [12, 0, 2, 14, 0, 41, 37, 15, 27]),
        ("twips", [80, 78, 78, 78, 78, 84, 84, 80, 31]),
        ("w2", [3, 0, 0, 1, 0, 41, 27, 4, 26]),
        ("w1y3", [21, 49, 39, 46, 26, 61, 46, 24, 32]),
        ("whalf", [3, 0, 0, 3, 0, 34, 28, 3, 25]),
    ];
    assert_eq!(differences(), expected);
}

/// The line of Windows' for a face at a size in a mode.
fn windows_line<'a>(lines: &'a [Line], face: &str, mode: &str, height: i32, width: i32) -> &'a Line {
    lines.iter().find(|l| l.face == face && l.weight == 400 && l.mode == mode && l.height == height && l.width == width).unwrap()
}

/// OTW's values of a line.
fn ours_at(ctx: &ApiContext, memory: &mut Reads, mode: &str, face: &str, height: i32, width: i32) -> Vec<Vec<i32>> {
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    set_mode(ctx, memory, hdc, MODES.iter().find(|m| m.name == mode).unwrap());
    select_font(ctx, memory, hdc, face, 400, height, width);
    measure(ctx, memory, hdc)
}

/// DejaVu Sans with no height where two device pixels are a logical unit
/// is its 16 pixel em on the device: TEXTMETRIC 10 8 2 2 (19 15 4 halved,
/// halves up, not the 8 pixel em's 9 7 2 1), the extents the device
/// advances halved as the line goes, GetCharWidth32 and GetCharABCWidths
/// scaled back, GetGlyphOutline the device glyph itself, as MM_TEXT's at
/// -16; the same with y flipped and under a world transform doubling.
#[test]
fn no_height_doubled_is_the_16_pixel_em_scaled_back() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let lines = measured();
    let text = ours_at(&ctx, &mut memory, "text", "DejaVu Sans", -16, 0);
    for mode in ["x2", "x2yneg2", "w2"] {
        let windows = windows_line(&lines, "DejaVu Sans", mode, 0, 0);
        let got = ours_at(&ctx, &mut memory, mode, "DejaVu Sans", 0, 0);
        assert_eq!(got[0], [10, 8, 2, 2, 0, 4, 23], "{mode}");
        for field in ["tm", "ext", "exex", "long", "cw"] {
            let k = FIELDS.iter().position(|f| f.0 == field).unwrap();
            assert_eq!(got[k], windows.field(field), "{mode} {field}");
        }
        assert_eq!(windows.field("gm"), windows_line(&lines, "DejaVu Sans", "text", -16, 0).field("gm"), "Windows: {mode}");
        assert_eq!(got[6], text[6], "{mode}: the glyph");
        // ABC: the device glyph's A and B halved, halves up, C what the
        // advance leaves (Windows' rule in 1320 of the 1344 scaled lines).
        let (gm, cw) = (&got[6], got[4][0]);
        let (a, b) = (half_up(f64::from(gm[2]) / 2.0), half_up(f64::from(gm[0]) / 2.0));
        assert_eq!(got[5][..3], [a, b, cw - a - b], "{mode}");
    }
}

/// An em height on the device keeps its fraction where TEXTMETRIC is
/// measured (lfHeight -7 where a logical unit is half a pixel: the em of
/// 3.5, its cell 4 pixels, 8 units, where an em of 4 would be 10), and a
/// cell height too (16 where it is two thirds of a pixel: the cell of
/// 10.67, 10 pixels high, 15 units); the internal leading is the height
/// over the em asked for in logical units (-16 there: 20 high, 4 over).
#[test]
fn a_height_on_the_device_keeps_its_fraction() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let lines = measured();
    for (mode, height, tm) in [("half", -7, [8, 6, 2, 1]), ("half", -11, [12, 10, 2, 1]), ("d3", 16, [15, 12, 3, 1]), ("d3", -16, [20, 15, 5, 4])] {
        let got = ours_at(&ctx, &mut memory, mode, "DejaVu Sans", height, 0);
        assert_eq!(windows_line(&lines, "DejaVu Sans", mode, height, 0).field("tm")[..4], tm, "Windows: {mode} {height}");
        assert_eq!(got[0][..4], tm, "{mode} {height}");
    }
    // Selawik allows fractions of a pixel per em: its glyphs are at 3.5.
    let got = ours_at(&ctx, &mut memory, "half", "Selawik", -7, 0);
    assert_eq!(got[1], windows_line(&lines, "Selawik", "half", -7, 0).field("ext"));
}

/// Where x and y scale apart the font is square on the device: DejaVu
/// Sans of 16 where a logical unit is 2 by 3 pixels is the 48 pixel em,
/// its widths halved (an average of 12, "Hello, World" 145 long).
#[test]
fn a_font_is_square_on_the_device() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let lines = measured();
    let got = ours_at(&ctx, &mut memory, "x2y3", "DejaVu Sans", -16, 0);
    let windows = windows_line(&lines, "DejaVu Sans", "x2y3", -16, 0);
    assert_eq!((got[0][5], got[1][0]), (12, 145));
    assert_eq!((&got[0], &got[1], &got[2]), (&windows.field("tm").to_vec(), &windows.field("ext").to_vec(), &windows.field("exex").to_vec()));
}

/// The ink of a font made on the device is MM_TEXT's at the device size,
/// upright where y is flipped: DejaVu Sans with no height doubled is drawn
/// as MM_TEXT draws -16 (Windows' boxes the same too).
#[test]
fn a_font_on_a_scaled_dc_is_drawn_at_its_device_size() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let lines = measured();
    let text = ink(&ctx, &mut memory, &MODES[0], "DejaVu Sans", 400, -16, 0);
    assert!(text[3] - text[1] > 9, "{text:?}");
    for mode in [&MODES[1], &MODES[10], &MODES[15]] {
        assert_eq!(windows_line(&lines, "DejaVu Sans", mode.name, 0, 0).field("ink"), windows_line(&lines, "DejaVu Sans", "text", -16, 0).field("ink"), "Windows: {}", mode.name);
        assert_eq!(ink(&ctx, &mut memory, mode, "DejaVu Sans", 400, 0, 0), text, "{}", mode.name);
    }
}

/// MM_TEXT and the DCs that turn, shear or scale x and y apart by a world
/// transform keep the font in logical units.
#[test]
fn only_a_dc_that_scales_without_turning_makes_the_font_on_the_device() {
    let (ctx, mut memory) = setup();
    let scale = |memory: &mut Reads, mode: &Mode| {
        let hdc = gdi(&ctx, memory, "CreateCompatibleDC", &[0]);
        set_mode(&ctx, memory, hdc, mode);
        ttfont::device_scale(&ctx.shared.borrow().gdi.dcs[&hdc].attrs)
    };
    let of = |name: &str| MODES.iter().find(|m| m.name == name).unwrap();
    assert_eq!(scale(&mut memory, of("text")), (1.0, 1.0));
    assert_eq!(scale(&mut memory, of("x2y3")), (2.0, 3.0));
    assert_eq!(scale(&mut memory, of("w2")), (2.0, 2.0));
    assert_eq!(scale(&mut memory, of("w1y3")), (1.0, 1.0));
    let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 2]);
    let xform: Vec<u8> = [0.0f32, 1.0, -1.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(0x600, &xform);
    gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc, 0x600]);
    assert_eq!(ttfont::device_scale(&ctx.shared.borrow().gdi.dcs[&hdc].attrs), (1.0, 1.0), "turned");
}
