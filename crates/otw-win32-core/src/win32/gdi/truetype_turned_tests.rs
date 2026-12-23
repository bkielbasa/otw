//! TrueType fonts turned or sheared (#1374): `testdata/hfont1374-windows.txt`
//! is hfont1254.c's round 1374 on Windows Server 2025 (run 51071273706;
//! Server 2022 the same, line for line): for DejaVu Sans, Liberation Sans,
//! Carlito, Caladea and Selawik, in 29 modes that turn, scale and turn,
//! shear or set an escapement (`MODES_1374`), at sixteen heights and
//! widths, the fields of round 1254's lines.
//!
//! Windows makes such a font on the device, stretched along its baseline,
//! never fitted, with a cell of its own (`ttfont::turned`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS_1374: &str = include_str!("testdata/hfont1374-windows.txt");

/// A mode of round 1374: the mapping (MM_ANISOTROPIC's extents), the world
/// transform's linear part (GM_ADVANCED) and the escapement, tenths of a
/// degree.
struct Turned {
    name: &'static str,
    map: u32,
    window: (i32, i32),
    viewport: (i32, i32),
    world: Option<[f32; 4]>,
    escapement: i32,
}

const fn turned(name: &'static str, world: Option<[f32; 4]>, escapement: i32) -> Turned {
    Turned { name, map: MM_TEXT, window: (1, 1), viewport: (1, 1), world, escapement }
}

const C30: f32 = 0.866_025_4;
const S45: f32 = 0.707_106_77;

/// Round 1374's modes, in its order.
const MODES_1374: [Turned; 29] = [
    turned("text", None, 0),
    turned("r30", Some([C30, 0.5, -0.5, C30]), 0),
    turned("r45", Some([S45, S45, -S45, S45]), 0),
    turned("r90", Some([0.0, 1.0, -1.0, 0.0]), 0),
    turned("r180", Some([-1.0, 0.0, 0.0, -1.0]), 0),
    turned("r270", Some([0.0, -1.0, 1.0, 0.0]), 0),
    turned("r330", Some([C30, -0.5, 0.5, C30]), 0),
    turned("r30x2", Some([2.0 * C30, 1.0, -1.0, 2.0 * C30]), 0),
    turned("s23r30", Some([2.0 * C30, 1.0, -1.5, 3.0 * C30]), 0),
    turned("r30s23", Some([2.0 * C30, 1.5, -1.0, 3.0 * C30]), 0),
    turned("s23r45", Some([2.0 * S45, 2.0 * S45, -3.0 * S45, 3.0 * S45]), 0),
    turned("r45s23", Some([2.0 * S45, 3.0 * S45, -2.0 * S45, 3.0 * S45]), 0),
    turned("s23r90", Some([0.0, 2.0, -3.0, 0.0]), 0),
    turned("r90s23", Some([0.0, 3.0, -2.0, 0.0]), 0),
    turned("s21r30", Some([2.0 * C30, 1.0, -0.5, C30]), 0),
    turned("r30s21", Some([2.0 * C30, 0.5, -1.0, C30]), 0),
    turned("s12r90", Some([0.0, 1.0, -2.0, 0.0]), 0),
    turned("shx", Some([1.0, 0.0, 0.5, 1.0]), 0),
    turned("shxq", Some([1.0, 0.0, 0.25, 1.0]), 0),
    turned("shy", Some([1.0, 0.5, 0.0, 1.0]), 0),
    Turned { name: "x2+r30", map: MM_ANISOTROPIC, window: (1, 1), viewport: (2, 2), world: Some([C30, 0.5, -0.5, C30]), escapement: 0 },
    turned("esc900", None, 900),
    turned("esc300", None, 300),
    turned("adv+esc900", Some([1.0, 0.0, 0.0, 1.0]), 900),
    turned("adv+esc300", Some([1.0, 0.0, 0.0, 1.0]), 300),
    turned("w2y3+esc900", Some([2.0, 0.0, 0.0, 3.0]), 900),
    turned("w2y3+esc300", Some([2.0, 0.0, 0.0, 3.0]), 300),
    turned("r90+esc900", Some([0.0, 1.0, -1.0, 0.0]), 900),
    turned("r30+esc300", Some([C30, 0.5, -0.5, C30]), 300),
];

/// (Round 1374's ink lies from device (292, 125) to (600, 683).)
const FRAME_1374: Frame = Frame { width: 320, height: 570, origin: (110, 280) };

fn set_turned(ctx: &ApiContext, memory: &mut Reads, hdc: u32, mode: &Turned) {
    gdi(ctx, memory, "SetMapMode", &[hdc, mode.map]);
    if mode.map == MM_ANISOTROPIC {
        gdi(ctx, memory, "SetWindowExtEx", &[hdc, mode.window.0 as u32, mode.window.1 as u32, 0]);
        gdi(ctx, memory, "SetViewportExtEx", &[hdc, mode.viewport.0 as u32, mode.viewport.1 as u32, 0]);
    }
    if let Some(world) = mode.world {
        gdi(ctx, memory, "SetGraphicsMode", &[hdc, 2]);
        let xform: Vec<u8> = [world[0], world[1], world[2], world[3], 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x600, &xform);
        assert_eq!(gdi(ctx, memory, "SetWorldTransform", &[hdc, 0x600]), 1, "{}", mode.name);
    }
}

/// `select_font` with the mode's escapement (and orientation).
fn select_turned(ctx: &ApiContext, memory: &mut Reads, hdc: u32, mode: &Turned, line: &Line) {
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&line.height.to_le_bytes());
    logfont[4..8].copy_from_slice(&line.width.to_le_bytes());
    logfont[8..12].copy_from_slice(&mode.escapement.to_le_bytes());
    logfont[12..16].copy_from_slice(&mode.escapement.to_le_bytes());
    logfont[16..20].copy_from_slice(&line.weight.to_le_bytes());
    logfont[23] = 1;
    logfont[28..28 + line.face.len()].copy_from_slice(line.face.as_bytes());
    memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
}

/// The ink's box of "Hello" drawn at the logical origin, as `ink_in`.
fn turned_ink(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, mode: &Turned, line: &Line) -> Vec<i32> {
    let frame = canvas.frame;
    let (w, h) = (frame.width, frame.height);
    let dc = canvas.dc(ctx, memory);
    set_turned(ctx, memory, dc, mode);
    gdi(ctx, memory, "SetViewportOrgEx", &[dc, frame.origin.0 as u32, frame.origin.1 as u32, 0]);
    select_turned(ctx, memory, dc, mode, line);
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

/// Per mode, how many of round 1374's lines (80 a mode) differ in each
/// field, as `differences_in` (the ink of DejaVu Sans and Liberation Sans
/// only); OTW_SHOW_1374=FIELD prints them.
fn turned_differences() -> Vec<(&'static str, [usize; 9])> {
    let (ctx, mut memory) = setup();
    let lines = measured_in(WINDOWS_1374);
    let mut canvas = Canvas::new(&ctx, &mut memory, &FRAME_1374);
    let show = std::env::var("OTW_SHOW_1374").ok();
    let mut out = Vec::new();
    for mode in &MODES_1374 {
        let mut counts = [0usize; 9];
        for line in lines.iter().filter(|l| l.mode == mode.name) {
            let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
            set_turned(&ctx, &mut memory, hdc, mode);
            select_turned(&ctx, &mut memory, hdc, mode, line);
            let got = measure(&ctx, &mut memory, hdc);
            for (k, values) in got.iter().enumerate() {
                let skip = |v: &[i32]| v.iter().enumerate().filter(|&(i, _)| k != 7 || !(4..=5).contains(&i)).map(|(_, v)| *v).collect::<Vec<i32>>();
                if skip(values) != skip(&line.values[k]) {
                    counts[k] += 1;
                    if show.as_deref() == Some(FIELDS[k].0) {
                        eprintln!("{} {} h {} w {}: {:?} windows {:?}", line.face, mode.name, line.height, line.width, values, line.values[k]);
                    }
                }
            }
            if line.face == "DejaVu Sans" || line.face == "Liberation Sans" {
                let windows = line.field("ink");
                let got = turned_ink(&ctx, &mut memory, &mut canvas, mode, line);
                if got[..] != windows[..windows.len().min(4)] {
                    counts[8] += 1;
                    if show.as_deref() == Some("ink") {
                        eprintln!("{} {} h {} w {}: ink {:?} windows {:?}", line.face, mode.name, line.height, line.width, got, windows);
                    }
                }
            }
        }
        out.push((mode.name, counts));
    }
    out
}

/// Windows' line and OTW's fields (but the ink) for a face, mode, height
/// and width of round 1374.
fn turned_line(mode: &str, face: &str, height: i32, width: i32) -> (Vec<Vec<i32>>, Vec<Vec<i32>>) {
    let (ctx, mut memory) = setup();
    let lines = measured_in(WINDOWS_1374);
    let line = lines.into_iter().find(|l| l.mode == mode && l.face == face && l.height == height && l.width == width).unwrap();
    let mode = MODES_1374.iter().find(|m| m.name == mode).unwrap();
    let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    set_turned(&ctx, &mut memory, hdc, mode);
    select_turned(&ctx, &mut memory, hdc, mode, &line);
    (line.values, measure(&ctx, &mut memory, hdc))
}

/// TEXTMETRIC's cell of a turned font is its own: the Windows ascent and
/// descent turned by a right angle, the design box at other angles and
/// sheared, each with 28/2048 of the em more and rounded up on the device
/// (DejaVu Sans at -16, upright 19 15 4 3).
#[test]
fn a_turned_font_has_a_cell_of_its_own() {
    if !ours("DejaVu Sans") {
        return;
    }
    for (mode, tm) in [
        ("r90", [20, 16, 4, 4, 0, 8, 45]),
        ("r270", [20, 16, 4, 4, 0, 8, 45]),
        ("esc900", [20, 16, 4, 4, 0, 8, 45]),
        ("r30", [28, 20, 8, 12, 0, 8, 45]),
        ("r45", [28, 20, 8, 12, 0, 8, 45]),
        ("esc300", [28, 20, 8, 12, 0, 8, 45]),
        ("shx", [29, 21, 8, 13, 0, 8, 45]),
        // Turned and doubled: the 32 pixel em, scaled back.
        ("r30x2", [28, 20, 8, 12, 0, 8, 45]),
        // Turned back by the escapement: upright.
        ("r90+esc900", [19, 15, 4, 3, 0, 8, 45]),
    ] {
        let (windows, ours) = turned_line(mode, "DejaVu Sans", -16, 0);
        assert_eq!((&windows[0][..], &ours[0][..]), (&tm[..], &tm[..]), "{mode}");
    }
    // No height is 16 pixels up the page, not up the font: an em of 5
    // where a logical unit is 3 pixels high, though the font's up is 2.
    let (windows, ours) = turned_line("w2y3+esc900", "DejaVu Sans", 0, 0);
    assert_eq!((&windows[0][..], &ours[0][..]), (&[7, 5, 2, 2, 0, 3, 14][..], &[7, 5, 2, 2, 0, 3, 14][..]));
}

/// A turned font is not fitted to the grid: "Hello, World" in DejaVu Sans
/// at -16 is the design widths at 16 pixels, each rounded to a pixel where
/// it is turned by a right angle (97), to a sixteenth at other angles and
/// sheared (98), where upright and fitted it is 94.
#[test]
fn a_turned_font_places_its_glyphs_at_the_design_widths() {
    if !ours("DejaVu Sans") {
        return;
    }
    for (mode, ext) in [("text", 94), ("r90", 97), ("esc900", 97), ("r30", 98), ("r45", 98), ("r330", 98), ("esc300", 98), ("r90+esc900", 94)] {
        let (windows, ours) = turned_line(mode, "DejaVu Sans", -16, 0);
        assert_eq!((windows[1][0], ours[1][0]), (ext, ext), "{mode}");
    }
    // GetTextExtentExPoint's extents are the sums so far, scaled back.
    let (windows, ours) = turned_line("r30", "DejaVu Sans", -16, 0);
    assert_eq!(ours[2], windows[2]);
    assert_eq!(ours[2], [12, 22, 26, 31, 41, 46, 51, 67, 76, 83, 87, 98]);
}

#[test]
fn round_1374_is_all_there() {
    let lines = measured_in(WINDOWS_1374);
    assert_eq!(lines.len(), 5 * MODES_1374.len() * 16);
    for (line, mode) in lines.iter().step_by(16).zip(MODES_1374.iter().cycle()) {
        assert_eq!(line.mode, mode.name);
    }
}

/// Round 1374's lines where OTW is not Windows, by field (tm, ext, exex,
/// long, cw, abc, gm, otm, ink). Before (the font in logical units, fitted
/// and upright), r30 had [76, 74, 77, 74, 25, 52, 38, 18, 32], r90 [77, 78,
/// 46, 55, 25, 37, 32, 18, 31], s23r90 [69, 75, 78, 73, 45, 66, 41, 18,
/// 32], shx [76, 76, 77, 74, 25, 52, 34, 20, 32], esc900 [77, 78, 46, 55,
/// 25, 41, 32, 18, 31], w2y3+esc300 [75, 69, 74, 66, 40, 65, 80, 0, 32].
/// Left: the cell's rounding at its edges (the margin is a fit: 1568 of
/// 1625 ascents and descents); advances turned by a right angle, which
/// Windows rounds otherwise than to the pixel for some fonts and sizes
/// (Carlito at a cell of 8: "Hello, World" 34, the design widths each
/// rounded 33), and at other angles some sixteenths' rounding; a shear
/// with a width given; GetGlyphOutline's box a pixel off at times, the
/// ink's place; the upright modes as round 1254 has them (Carlito,
/// Caladea and Selawik's ABC widths and glyph boxes).
#[test]
fn a_turned_truetype_font_is_windows_but_in_these_lines() {
    if !ours("DejaVu Sans") {
        return;
    }
    let expected: [(&str, [usize; 9]); 29] = [
        // (#1775: the ink's differing pixels, the last count, fell in
        // every line drawn upright in the default quality, ClearType now
        // as on the runner.)
        ("text", [0, 2, 2, 2, 2, 30, 23, 19, 7]),
        ("r30", [2, 5, 12, 32, 4, 42, 38, 18, 31]),
        ("r45", [2, 5, 16, 33, 4, 42, 42, 18, 29]),
        ("r90", [5, 27, 25, 40, 11, 22, 32, 18, 22]),
        ("r180", [0, 2, 2, 2, 2, 30, 28, 19, 30]),
        ("r270", [5, 27, 25, 40, 11, 22, 32, 18, 22]),
        ("r330", [2, 5, 12, 32, 4, 42, 48, 18, 32]),
        ("r30x2", [1, 9, 5, 14, 1, 16, 43, 3, 31]),
        ("s23r30", [2, 10, 4, 13, 0, 14, 43, 4, 32]),
        ("r30s23", [3, 15, 14, 23, 2, 9, 39, 7, 32]),
        ("s23r45", [2, 9, 9, 13, 0, 14, 50, 4, 32]),
        ("r45s23", [1, 13, 19, 20, 7, 22, 57, 6, 32]),
        ("s23r90", [3, 15, 15, 30, 3, 12, 35, 4, 19]),
        ("r90s23", [5, 10, 11, 30, 4, 17, 39, 3, 21]),
        ("s21r30", [0, 7, 7, 17, 3, 26, 44, 3, 32]),
        ("r30s21", [4, 15, 22, 28, 5, 20, 44, 6, 30]),
        ("s12r90", [7, 27, 25, 42, 12, 25, 46, 3, 18]),
        ("shx", [4, 13, 22, 42, 5, 39, 44, 9, 30]),
        ("shxq", [3, 18, 23, 43, 7, 44, 42, 10, 32]),
        ("shy", [0, 12, 13, 24, 4, 28, 33, 3, 32]),
        ("x2+r30", [1, 9, 5, 14, 1, 16, 43, 3, 31]),
        ("esc900", [5, 27, 25, 40, 11, 33, 32, 18, 22]),
        ("esc300", [2, 6, 21, 32, 4, 20, 48, 20, 32]),
        ("adv+esc900", [5, 27, 25, 40, 11, 33, 32, 18, 22]),
        ("adv+esc300", [2, 6, 21, 32, 4, 20, 48, 20, 32]),
        ("w2y3+esc900", [5, 10, 11, 29, 4, 16, 39, 5, 22]),
        ("w2y3+esc300", [2, 15, 20, 33, 2, 12, 44, 7, 30]),
        ("r90+esc900", [0, 2, 2, 2, 2, 36, 35, 19, 29]),
        ("r30+esc300", [0, 2, 2, 3, 2, 36, 35, 20, 29]),
    ];
    assert_eq!(turned_differences(), expected);
}
