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
/// hfont1254.c's round 1281 on Windows Server 2025 (run 51016820799;
/// Server 2022 the same, line for line): DejaVu Sans and Liberation Sans
/// under world transforms and GM_ADVANCED mappings that scale x and y
/// apart or flip (`MODES_1281`), at 21 heights and widths (#1281).
const WINDOWS_1281: &str = include_str!("testdata/hfont1281-windows.txt");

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
    measured_in(WINDOWS)
}

fn measured_in(windows: &str) -> Vec<Line> {
    let (mut face, mut weight) = (String::new(), 0);
    let mut lines = Vec::new();
    for line in windows.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (name, rest) = rest.split_once("\" weight ").unwrap();
            face = name.to_string();
            // (Round 1374 prints no face got.)
            weight = rest.split_once(':').map_or(rest, |r| r.0).parse().unwrap();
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

/// Round 1281's modes, in its order: GM_ADVANCED in all but MM_TEXT (an
/// identity world transform where only the mapping scales).
const MODES_1281: [Mode; 20] = [
    mode("text", MM_TEXT, (1, 1), (1, 1), None),
    mode("w2y1", MM_TEXT, (1, 1), (1, 1), Some((2.0, 1.0))),
    mode("w1y2", MM_TEXT, (1, 1), (1, 1), Some((1.0, 2.0))),
    mode("w1y3", MM_TEXT, (1, 1), (1, 1), Some((1.0, 3.0))),
    mode("w3y1", MM_TEXT, (1, 1), (1, 1), Some((3.0, 1.0))),
    mode("w2y3", MM_TEXT, (1, 1), (1, 1), Some((2.0, 3.0))),
    mode("w3y2", MM_TEXT, (1, 1), (1, 1), Some((3.0, 2.0))),
    mode("w1.5y1", MM_TEXT, (1, 1), (1, 1), Some((1.5, 1.0))),
    mode("w1y1.5", MM_TEXT, (1, 1), (1, 1), Some((1.0, 1.5))),
    mode("whalfy1", MM_TEXT, (1, 1), (1, 1), Some((0.5, 1.0))),
    mode("w2yneg1", MM_TEXT, (1, 1), (1, 1), Some((2.0, -1.0))),
    mode("adv+x2y1", MM_ANISOTROPIC, (1, 1), (2, 1), Some((1.0, 1.0))),
    mode("adv+x1y3", MM_ANISOTROPIC, (1, 1), (1, 3), Some((1.0, 1.0))),
    mode("w2y1+x1y2", MM_ANISOTROPIC, (1, 1), (1, 2), Some((2.0, 1.0))),
    mode("w1y2+x2y1", MM_ANISOTROPIC, (1, 1), (2, 1), Some((1.0, 2.0))),
    mode("w1y3+x2", MM_ANISOTROPIC, (1, 1), (2, 2), Some((1.0, 3.0))),
    mode("w2yneg2", MM_TEXT, (1, 1), (1, 1), Some((2.0, -2.0))),
    mode("wneg2y1", MM_TEXT, (1, 1), (1, 1), Some((-2.0, 1.0))),
    mode("adv+x2yneg2", MM_ANISOTROPIC, (1, 1), (2, -2), Some((1.0, 1.0))),
    mode("adv+lometric", 2, (1, 1), (1, 1), Some((1.0, 1.0))),
];

/// Where `ink` draws: a DC this wide and high whose logical origin is at
/// this device point, the probe's (400, 400).
struct Frame {
    width: i32,
    height: i32,
    origin: (i32, i32),
}

const FRAME: Frame = Frame { width: 320, height: 160, origin: (20, 20) };
/// (Round 1281's ink lies from device (214, 330) to (676, 609).)
const FRAME_1281: Frame = Frame { width: 480, height: 290, origin: (190, 72) };

fn set_mode(ctx: &ApiContext, memory: &mut Reads, hdc: u32, mode: &Mode) {
    gdi(ctx, memory, "SetMapMode", &[hdc, mode.map]);
    // (MM_ISOTROPIC too.)
    if mode.map == MM_ANISOTROPIC || mode.map == 7 {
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

/// Where a line's UTF-16 text goes when a W function OTW serves through
/// its A function (GetTextExtentPoint32W in a raster font) reads it: at
/// 0x10000 or above, as a program's text is; below, the W to A wrapper
/// takes the value for an atom and passes the UTF-16 bytes on as they
/// are (at 0x900 "Hello" measured "H\0e\0l", 58 for Windows' 63 on
/// MM_LOMETRIC, #1467).
const WIDE_TEXT: u32 = 0x1_0200;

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
    let mut canvas = Canvas::new(ctx, memory, &FRAME);
    ink_in(ctx, memory, &mut canvas, mode, face, weight, height, width)
}

/// A DIB section a frame large that the ink is drawn on, made once: a
/// section's bits stay in the guest's heap when it is deleted, and one a
/// line ran the test's memory out after some two hundred lines (nothing
/// drawn: the ink of most of round 1281's modes went unchecked so).
struct Canvas<'a> {
    frame: &'a Frame,
    section: u32,
    bits: u32,
    dc: u32,
}

impl<'a> Canvas<'a> {
    fn new(ctx: &ApiContext, memory: &mut Reads, frame: &'a Frame) -> Canvas<'a> {
        let (dc, bits) = section_dc(ctx, memory, frame.width as u32, &vec![0x00FF_FFFF; (frame.width * frame.height) as usize], 0x1_0000);
        // (OBJ_BITMAP.)
        let section = gdi(ctx, memory, "GetCurrentObject", &[dc, 7]);
        Canvas { frame, section, bits, dc }
    }

    /// A new DC on the section, all white again.
    fn dc(&mut self, ctx: &ApiContext, memory: &mut Reads) -> u32 {
        gdi(ctx, memory, "DeleteDC", &[self.dc]);
        let white = vec![0xFFu8; (self.frame.width * self.frame.height * 4) as usize];
        memory.write_bytes(self.bits, &white);
        self.dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
        gdi(ctx, memory, "SelectObject", &[self.dc, self.section]);
        self.dc
    }

    fn pixels(&self, memory: &mut Reads) -> Vec<u32> {
        words(memory, self.bits, (self.frame.width * self.frame.height) as usize)
    }
}

#[allow(clippy::too_many_arguments)]
fn ink_in(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, mode: &Mode, face: &str, weight: i32, height: i32, width: i32) -> Vec<i32> {
    let frame = canvas.frame;
    let (w, h) = (frame.width, frame.height);
    let dc = canvas.dc(ctx, memory);
    set_mode(ctx, memory, dc, mode);
    gdi(ctx, memory, "SetViewportOrgEx", &[dc, frame.origin.0 as u32, frame.origin.1 as u32, 0]);
    select_font(ctx, memory, dc, face, weight, height, width);
    gdi(ctx, memory, "SetBkMode", &[dc, 1]);
    let n = utf16(memory, 0x900, "Hello");
    assert_eq!(gdi(ctx, memory, "TextOutW", &[dc, 0, 0, 0x900, n]), 1);
    let pixels = canvas.pixels(memory);
    let mut bounds = [w, h, -1, -1];
    for (i, p) in pixels.iter().enumerate() {
        if p & 0xFF_FFFF != 0xFF_FFFF {
            let (x, y) = (i as i32 % w, i as i32 / w);
            bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x + 1), bounds[3].max(y + 1)];
        }
    }
    if bounds[2] < 0 {
        return Vec::new();
    }
    [bounds[0] + 400 - frame.origin.0, bounds[1] + 400 - frame.origin.1, bounds[2] + 400 - frame.origin.0, bounds[3] + 400 - frame.origin.1].to_vec()
}

fn ours(face: &str) -> bool {
    let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
    ttfont::Font::realize(&ttfont::State::default(), &lf).is_some_and(|f| f.face.family == face || f.face.win_family == face)
}

/// Per mode, how many of the measured lines differ in each field (the ink
/// of DejaVu Sans and Liberation Sans only, by its box).
fn differences() -> Vec<(&'static str, [usize; 9])> {
    differences_in(WINDOWS, &MODES, &FRAME)
}

fn differences_in(windows: &str, modes: &[Mode], frame: &Frame) -> Vec<(&'static str, [usize; 9])> {
    let (ctx, mut memory) = setup();
    let lines = measured_in(windows);
    let mut canvas = Canvas::new(&ctx, &mut memory, frame);
    let mut out = Vec::new();
    for mode in modes {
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
                let got = ink_in(&ctx, &mut memory, &mut canvas, mode, &line.face, line.weight, line.height, line.width);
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
    let lines = measured_in(WINDOWS_1281);
    assert_eq!(lines.len(), 2 * MODES_1281.len() * 21);
    assert!(lines.iter().all(|l| l.values.iter().zip(FIELDS).all(|(v, (name, n))| v.len() == n || (name == "ink" && v.len() == 5))));
    assert!(MODES_1281.iter().all(|m| lines.iter().any(|l| l.mode == m.name)));
}

/// Round 1281's lines (of 42 a mode) where OTW is not Windows, by field
/// as `a_truetype_font_on_a_scaled_dc_is_windows_but_in_these_lines`
/// (the ink of both faces). In GM_ADVANCED a font is stretched on the
/// device as a logical unit is (`ttfont::device_stretched`): its extents
/// are Windows' but where MM_TEXT's are not (a width given) and in one
/// line (DejaVu Sans with a cell of 11 a half again as wide, 58 where
/// Windows has 59); the ABC widths, glyph boxes and ink are off as much
/// as MM_TEXT's (the ink by a pixel at its edges). Flipped (#1354:
/// `flip_tests`), the font is stretched though x and y scale alike, never
/// fitted (w2yneg2's "Hello, World" at no height 49 long, w2's 47), the
/// text drawn and GetGlyphOutline's glyph mirrored: as far from Windows as
/// the upright modes. (Before #1354 the ink of all modes from w2y3 on was
/// drawn on no DIB section, the test's memory spent: 42 each.) Before
/// #1283 (ABC widths from the device glyph's edges, the greatest width at
/// a LOGFONT width's own scale) w2y1 was [2, 0, 0, 2, 0, 24, ...], w3y1
/// [2, ..., 17, ...], w3y2 [1, ..., 13, ...].
#[test]
fn a_stretched_truetype_font_is_windows_but_in_these_lines() {
    if !ours("DejaVu Sans") {
        return;
    }
    let expected: [(&str, [usize; 9]); 20] = [
        // (#1775: the ink's differing pixels, the last count, fell in
        // every line drawn upright in the default quality, ClearType now
        // as on the runner.)
        ("text", [0, 2, 2, 2, 2, 30, 21, 9, 7]),
        ("w2y1", [0, 0, 0, 2, 0, 19, 17, 1, 40]),
        ("w1y2", [0, 2, 2, 2, 2, 16, 12, 2, 36]),
        ("w1y3", [0, 2, 2, 2, 2, 14, 14, 0, 35]),
        ("w3y1", [0, 0, 0, 0, 0, 9, 16, 1, 39]),
        ("w2y3", [0, 0, 0, 2, 0, 11, 13, 0, 35]),
        ("w3y2", [0, 0, 1, 1, 0, 6, 10, 2, 35]),
        ("w1.5y1", [0, 1, 1, 1, 0, 15, 21, 1, 37]),
        ("w1y1.5", [0, 2, 2, 2, 2, 20, 17, 2, 37]),
        ("whalfy1", [0, 0, 0, 0, 0, 19, 16, 1, 38]),
        ("w2yneg1", [0, 0, 0, 2, 0, 19, 17, 1, 40]),
        ("adv+x2y1", [0, 0, 0, 2, 0, 19, 17, 1, 40]),
        ("adv+x1y3", [0, 2, 2, 2, 2, 14, 14, 0, 35]),
        ("w2y1+x1y2", [0, 0, 0, 1, 0, 21, 18, 2, 6]),
        ("w1y2+x2y1", [0, 0, 0, 1, 0, 21, 18, 2, 6]),
        ("w1y3+x2", [0, 0, 0, 2, 0, 7, 11, 0, 36]),
        ("w2yneg2", [0, 0, 0, 1, 0, 18, 20, 2, 41]),
        ("wneg2y1", [0, 0, 0, 2, 0, 19, 17, 1, 40]),
        ("adv+x2yneg2", [0, 0, 0, 1, 0, 18, 20, 2, 41]),
        // (34 before #1396: taken with OTW drawing at a nonzero origin,
        // where the scale read as two device points' difference made the
        // font look stretched; TEXTMETRIC 1 before #1282 took the internal
        // leading from the 16.16 scale's em.)
        // ([0, 2, 16, 10, 1, 24, 10, 5, 33] at 254 to 96, before #1454's
        // 2709 by 2032 to 1024 by 768.)
        ("adv+lometric", [0, 2, 2, 5, 1, 24, 10, 4, 7]),
    ];
    assert_eq!(differences_in(WINDOWS_1281, &MODES_1281, &FRAME_1281), expected);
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
/// every mode. MM_HIMETRIC and MM_TWIPS make fonts of one or two device
/// pixels of the explicit heights, which are the 2 pixel em (#1282;
/// before, MM_HIMETRIC was [84, 85, 88, 87, 84, 86, 87, 90, 31], MM_TWIPS
/// [78, 78, 78, 78, 78, 84, 84, 80, 31]; the internal leading is the em's
/// 16.16 scale's since, MM_LOMETRIC's TEXTMETRIC 2 off before). A world
/// transform of 1 by 3 is stretched on the device (#1281; before, in
/// logical units, [21, 49, 39, 46, 26, 61, 46, 24, 32]). The ABC widths
/// are the device glyph's edges scaled back and the greatest width with a
/// width given the design box at the width's scale (#1283; before, x2 was
/// [3, 0, 0, 1, 0, 41, ...], x3 [1, ..., 42, ...], d3 [9, ..., 43, ...],
/// x3by2 [7, ..., 43, ...], MM_TEXT's TEXTMETRIC 5 off): what is left of
/// the ABC widths is MM_TEXT's own device glyphs (#1287).
#[test]
fn a_truetype_font_on_a_scaled_dc_is_windows_but_in_these_lines() {
    if !ours("DejaVu Sans") {
        return;
    }
    let expected: [(&str, [usize; 9]); 18] = [
        // (#1775: the ink's differing pixels, the last count, fell in
        // every line drawn upright in the default quality, ClearType now
        // as on the runner.)
        ("text", [0, 2, 2, 2, 2, 42, 36, 24, 7]),
        ("x2", [0, 0, 0, 1, 0, 29, 27, 4, 6]),
        ("x3", [0, 0, 0, 0, 0, 20, 28, 0, 8]),
        ("half", [0, 0, 0, 3, 0, 34, 28, 3, 7]),
        ("d3", [0, 0, 0, 1, 0, 40, 26, 7, 6]),
        ("x3by2", [0, 0, 0, 2, 0, 32, 29, 6, 9]),
        ("x2y3", [0, 0, 0, 1, 0, 23, 27, 0, 9]),
        ("x3y2", [0, 0, 0, 0, 0, 21, 27, 4, 5]),
        ("x1y2", [0, 2, 2, 2, 2, 39, 29, 4, 5]),
        ("x2y1", [0, 0, 0, 1, 0, 30, 33, 2, 7]),
        ("x2yneg2", [0, 0, 0, 1, 0, 29, 27, 4, 6]),
        // (The metric modes at the screen's extents since #1454; at 254,
        // 2540 and 100 to 96: [0, 2, 20, 11, 0, 30, 24, 10, 25], [0, 1,
        // 46, 3, 0, 16, 17, 6, 31], [1, 0, 2, 14, 0, 41, 37, 15, 27].)
        ("lometric", [0, 1, 1, 4, 0, 30, 24, 9, 5]),
        ("himetric", [0, 0, 0, 2, 0, 16, 17, 6, 2]),
        ("loenglish", [0, 0, 0, 0, 0, 41, 37, 14, 6]),
        ("twips", [0, 0, 0, 0, 0, 20, 21, 2, 4]),
        ("w2", [0, 0, 0, 1, 0, 29, 27, 4, 6]),
        ("w1y3", [0, 2, 2, 2, 2, 29, 39, 1, 27]),
        ("whalf", [0, 0, 0, 3, 0, 34, 28, 3, 7]),
    ];
    assert_eq!(differences(), expected);
}

/// The line of Windows' for a face at a size in a mode.
fn windows_line<'a>(lines: &'a [Line], face: &str, mode: &str, height: i32, width: i32) -> &'a Line {
    lines.iter().find(|l| l.face == face && l.weight == 400 && l.mode == mode && l.height == height && l.width == width).unwrap()
}

/// OTW's values of a line.
fn ours_at(ctx: &ApiContext, memory: &mut Reads, mode: &str, face: &str, height: i32, width: i32) -> Vec<Vec<i32>> {
    ours_at_weight(ctx, memory, mode, face, 400, height, width)
}

#[allow(clippy::too_many_arguments)]
fn ours_at_weight(ctx: &ApiContext, memory: &mut Reads, mode: &str, face: &str, weight: i32, height: i32, width: i32) -> Vec<Vec<i32>> {
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    set_mode(ctx, memory, hdc, MODES.iter().find(|m| m.name == mode).unwrap());
    select_font(ctx, memory, hdc, face, weight, height, width);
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
        // ABC: the device glyph's left and right edges halved, halves up,
        // C what the advance leaves (#1283).
        let (gm, cw) = (&got[6], got[4][0]);
        let a = half_up(f64::from(gm[2]) / 2.0);
        let b = half_up(f64::from(gm[2] + gm[0]) / 2.0) - a;
        assert_eq!(got[5][..3], [a, b, cw - a - b], "{mode}");
    }
}

/// Device pixels a logical unit is along the page in the modes of both
/// rounds that scale it (not 1, not flipped).
fn across_of(mode: &str) -> Option<f32> {
    let across = match mode {
        "x2" | "x2y3" | "x2y1" | "x2yneg2" | "w2" | "w2y1" | "w2y3" | "w2yneg1" | "adv+x2y1" | "w2y1+x1y2" | "w1y2+x2y1" | "w1y3+x2" | "w2yneg2" | "adv+x2yneg2" => 2.0,
        "x3" | "x3y2" | "w3y1" | "w3y2" => 3.0,
        "half" | "whalf" | "whalfy1" => 0.5,
        "d3" => 2.0 / 3.0,
        "x3by2" | "w1.5y1" => 1.5,
        "lometric" | "adv+lometric" => 96.0 / 254.0,
        "himetric" => 96.0 / 2540.0,
        "loenglish" => 0.96,
        "twips" => 96.0 / 1440.0,
        _ => return None,
    };
    Some(across)
}

/// GetCharABCWidths on a DC that scales along the page is the device
/// glyph's left and right edges scaled back, halves up, B between them and
/// C what the advance scaled back leaves: so in every line of both rounds
/// where Windows' device glyph (GetGlyphOutline's 'W') is known, 2028 of
/// them. Scaling A and B back each, as OTW did before #1283, is Windows in
/// 1416 of round 1254's 1440 and 535 of round 1281's 588 ('W' of DejaVu
/// Sans at 24 doubled: 1 39 1 advancing 41 on the device, 1 19 1 scaled
/// back, not 1 20 0).
#[test]
fn abc_widths_on_a_scaled_dc_are_the_device_glyphs_edges_scaled_back() {
    let mut checked = 0;
    for windows in [WINDOWS, WINDOWS_1281] {
        for line in measured_in(windows) {
            let Some(across) = across_of(&line.mode) else { continue };
            let (gm, abc, cw) = (line.field("gm"), line.field("abc"), line.field("cw"));
            let got = ttfont::abc_scaled_back(gm[2], gm[0] as u32, cw[0], across);
            assert_eq!([got.0, got.1 as i32, got.2], abc[..3], "{} {} {} h {} w {}", line.face, line.weight, line.mode, line.height, line.width);
            checked += 1;
        }
    }
    assert_eq!(checked, 1440 + 588);
    // The issue's two lines.
    assert_eq!(ttfont::abc_scaled_back(1, 39, 21, 2.0), (1, 19, 1));
    assert_eq!(ttfont::abc_scaled_back(1, 45, 16, 3.0), (0, 15, 1));
}

/// With a LOGFONT width TEXTMETRIC's greatest width is the design box at
/// the width's own 16.16 scale (the width on the device over the design's
/// average width), scaled back, halves up: Windows' in every line of
/// round 1254 with a width given in a mode that scales without turning
/// (DejaVu Sans with a width of 10: 55 in MM_TEXT, 56 where a logical
/// unit is a pixel and a half; #1283).
#[test]
fn the_greatest_width_with_a_width_given_is_the_box_at_the_widths_scale() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut checked = 0;
    for line in measured().iter().filter(|l| l.width != 0 && !matches!(l.mode.as_str(), "himetric" | "twips")) {
        let got = ours_at_weight(&ctx, &mut memory, &line.mode, &line.face, line.weight, line.height, line.width);
        assert_eq!(got[0][6], line.field("tm")[6], "{} {} {} h {} w {}", line.face, line.weight, line.mode, line.height, line.width);
        checked += 1;
    }
    assert_eq!(checked, 6 * 16 * 3);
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

/// In GM_ADVANCED a font is stretched on the device as a logical unit is:
/// DejaVu Sans of -16 under a world transform of 1 by 3 is the 48 pixel
/// em a third as wide, its TEXTMETRIC MM_TEXT's, its advances the design
/// widths at 16 pixels rounded ("Hello, World" 97, where the 16 pixel em
/// fitted to the grid has 94; 'W' 16, 'i' 4), 'W' 16 by 35 pixels; under
/// 2 by 1, and with no world transform on a mapping of 2 by 1, the 32
/// pixel em's widths halved (98; average width 8, where GM_COMPATIBLE's
/// mapping of 2 by 1 has 4); a cell height at the em it asks for,
/// unrounded (16 under 2 by 1: the em of 13.74 twice as wide, 85, where
/// the whole em of 14 would give 86).
#[test]
fn a_font_in_gm_advanced_is_stretched_on_the_device() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let lines = measured_in(WINDOWS_1281);
    let at = |memory: &mut Reads, mode: &str, height: i32| {
        let hdc = gdi(&ctx, memory, "CreateCompatibleDC", &[0]);
        set_mode(&ctx, memory, hdc, MODES.iter().chain(&MODES_1281).find(|m| m.name == mode).unwrap());
        select_font(&ctx, memory, hdc, "DejaVu Sans", 400, height, 0);
        measure(&ctx, memory, hdc)
    };
    let windows = |mode: &str, height: i32| lines.iter().find(|l| l.face == "DejaVu Sans" && l.mode == mode && l.height == height && l.width == 0).unwrap();
    let text = at(&mut memory, "text", -16);
    let got = at(&mut memory, "w1y3", -16);
    assert_eq!((&got[0], got[1][0], &got[4], &got[6][..2]), (&text[0], 97, &vec![16, 4], &[16, 35][..]));
    for (k, field) in ["tm", "ext", "exex", "long", "cw"].iter().enumerate() {
        assert_eq!(got[k], windows("w1y3", -16).field(field), "w1y3 {field}");
    }
    for mode in ["w2y1", "adv+x2y1"] {
        let got = at(&mut memory, mode, -16);
        assert_eq!((got[0][5], got[1][0]), (8, 98), "{mode}");
        assert_eq!(got[2], windows(mode, -16).field("exex"), "{mode}");
    }
    assert_eq!(at(&mut memory, "x2y1", -16)[0][5], 4);
    assert_eq!(at(&mut memory, "w2y1", 16)[1][0], 85);
    assert_eq!(windows("w2y1", 16).field("ext")[0], 85);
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

/// MM_TEXT keeps the font in logical units; GM_ADVANCED stretches it where
/// x and y scale apart, GM_COMPATIBLE's mapping does not. (A DC that turns
/// or shears is `ttfont::device_turn`'s, #1374: `turned_tests`.)
#[test]
fn only_a_dc_that_scales_without_turning_makes_the_font_on_the_device() {
    let (ctx, mut memory) = setup();
    let scale = |memory: &mut Reads, mode: &Mode| {
        let hdc = gdi(&ctx, memory, "CreateCompatibleDC", &[0]);
        set_mode(&ctx, memory, hdc, mode);
        let shared = ctx.shared.borrow();
        let attrs = &shared.gdi.dcs[&hdc].attrs;
        (ttfont::device_scale(attrs), ttfont::device_stretched(attrs))
    };
    let of = |name: &str| MODES.iter().chain(&MODES_1281).find(|m| m.name == name).unwrap();
    assert_eq!(scale(&mut memory, of("text")), ((1.0, 1.0), false));
    assert_eq!(scale(&mut memory, of("x2y3")), ((2.0, 3.0), false));
    assert_eq!(scale(&mut memory, of("w2")), ((2.0, 2.0), false));
    assert_eq!(scale(&mut memory, of("w1y3")), ((1.0, 3.0), true));
    assert_eq!(scale(&mut memory, of("adv+x2y1")), ((2.0, 1.0), true));
    assert_eq!(scale(&mut memory, of("w2y1+x1y2")), ((2.0, 2.0), false));
    let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    gdi(&ctx, &mut memory, "SetGraphicsMode", &[hdc, 2]);
    let xform: Vec<u8> = [0.0f32, 1.0, -1.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(0x600, &xform);
    gdi(&ctx, &mut memory, "SetWorldTransform", &[hdc, 0x600]);
    assert_eq!(ttfont::device_scale(&ctx.shared.borrow().gdi.dcs[&hdc].attrs), (1.0, 1.0), "turned");
}

/// Flips in GM_ADVANCED (#1354), with these helpers.
#[path = "truetype_flip_tests.rs"]
mod flip_tests;

/// The OPAQUE background behind text (#1360), with these helpers.
#[path = "cell_tests.rs"]
mod cell_tests;

/// Turns and shears (#1374), with these helpers.
#[path = "truetype_turned_tests.rs"]
mod turned_tests;

/// What the extent calls answer for no text (#1405), with these helpers.
#[path = "empty_extent_tests.rs"]
mod empty_extent_tests;

/// A device measure that comes to a half logical unit (#1441, #1472),
/// with these helpers.
#[path = "half_tests.rs"]
mod half_tests;

/// Halves where both scales are alike, the System font's widths (#1487,
/// #1488), with these helpers.
#[path = "half1487_tests.rs"]
mod half1487_tests;

/// Fonts of a device pixel or two (#1282), with these helpers.
#[path = "truetype_small_tests.rs"]
mod small_tests;
