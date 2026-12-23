//! Raster fonts on a scaled DC (#1255): `testdata/hfont1255-windows.txt`
//! is what scripts/windows-oracle/hfont1255.c printed on Windows Server
//! 2025 (run 50876637159; Server 2022 the same, line for line): for MS
//! Sans Serif, MS Serif, Courier, System, Fixedsys, Terminal and Small
//! Fonts, the TEXTMETRIC each height (-60..100) and width (1..40 at
//! heights 0 and 32) selects in MM_TEXT (`pick` lines), then in fourteen
//! modes, at eighteen heights and two widths, TEXTMETRIC, the extent of
//! "Hello, World", GetCharWidth32 of 'W' and 'i' (logical units), the
//! face and the device bounding box of the ink of "Hello" drawn by
//! TextOut at the logical origin, device (400, 400).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/hfont1255-windows.txt");

/// A line of a mode: TEXTMETRIC's eight values (height, ascent, descent,
/// internal and external leading, average and greatest width, pitch and
/// family), the extent, the widths of 'W' and 'i', the face, the ink.
struct Line {
    mode: String,
    height: i32,
    width: i32,
    tm: Vec<i32>,
    ext: [i32; 2],
    cw: [i32; 2],
    face: String,
    ink: Option<[i32; 4]>,
}

struct Face {
    name: String,
    picks: Vec<((i32, i32), Vec<i32>)>,
    lines: Vec<Line>,
}

impl Face {
    fn pick(&self, height: i32, width: i32) -> Option<&[i32]> {
        self.picks.iter().find(|p| p.0 == (height, width)).map(|p| &p.1[..])
    }

    fn line(&self, mode: &str, height: i32, width: i32) -> Option<&Line> {
        self.lines.iter().find(|l| l.mode == mode && l.height == height && l.width == width)
    }
}

fn numbers(text: &str) -> Vec<i32> {
    text.split_whitespace().map(|n| n.parse().unwrap()).collect()
}

fn measured() -> Vec<Face> {
    let mut faces: Vec<Face> = Vec::new();
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            faces.push(Face { name: rest.trim_end_matches('"').to_string(), picks: Vec::new(), lines: Vec::new() });
        } else if let Some(rest) = line.strip_prefix("pick h ") {
            let n = numbers(&rest.replace(" w ", " ").replace(" tm ", " "));
            faces.last_mut().unwrap().picks.push(((n[0], n[1]), n[2..].to_vec()));
        } else if let Some((mode, rest)) = line.split_once(" h ").filter(|_| !line.starts_with("dpi")) {
            let (numbers_part, rest) = rest.split_once(" face \"").unwrap();
            let (face, ink) = rest.split_once("\" ink ").unwrap();
            let n = numbers(&numbers_part.replace(" w ", " ").replace(" tm ", " ").replace(" ext ", " ").replace(" cw ", " "));
            let ink = (ink != "none").then(|| numbers(ink).try_into().unwrap());
            faces.last_mut().unwrap().lines.push(Line {
                mode: mode.to_string(),
                height: n[0],
                width: n[1],
                tm: n[2..10].to_vec(),
                ext: [n[10], n[11]],
                cw: [n[12], n[13]],
                face: face.to_string(),
                ink,
            });
        }
    }
    faces
}

const MM_TEXT: u32 = 1;
const MM_ISOTROPIC: u32 = 7;
const MM_ANISOTROPIC: u32 = 8;

/// A mode of the probe: the mapping mode, window and viewport extents,
/// the world transform's linear part, and how many device pixels a
/// logical unit is along the page and up it.
struct Mode {
    name: &'static str,
    map: u32,
    window: (i32, i32),
    viewport: (i32, i32),
    world: Option<[f32; 4]>,
    across: f64,
    up: f64,
}

const fn mode(name: &'static str, map: u32, window: (i32, i32), viewport: (i32, i32), world: Option<[f32; 4]>, across: f64, up: f64) -> Mode {
    Mode { name, map, window, viewport, world, across, up }
}

/// hfont1255.c's modes that scale and do not turn.
const MODES: [Mode; 11] = [
    mode("x2", MM_ISOTROPIC, (1, 1), (2, 2), None, 2.0, 2.0),
    mode("x3", MM_ISOTROPIC, (1, 1), (3, 3), None, 3.0, 3.0),
    mode("half", MM_ISOTROPIC, (2, 2), (1, 1), None, 0.5, 0.5),
    mode("d3", MM_ISOTROPIC, (3, 3), (2, 2), None, 2.0 / 3.0, 2.0 / 3.0),
    mode("x2y1", MM_ANISOTROPIC, (1, 1), (2, 1), None, 2.0, 1.0),
    mode("x1y2", MM_ANISOTROPIC, (1, 1), (1, 2), None, 1.0, 2.0),
    mode("x2yneg2", MM_ANISOTROPIC, (1, 1), (2, -2), None, 2.0, 2.0),
    mode("lometric", 2, (1, 1), (1, 1), None, 96.0 / 254.0, 96.0 / 254.0),
    mode("twips", 6, (1, 1), (1, 1), None, 96.0 / 1440.0, 96.0 / 1440.0),
    mode("w2", MM_TEXT, (1, 1), (1, 1), Some([2.0, 0.0, 0.0, 2.0]), 2.0, 2.0),
    mode("w3y1", MM_TEXT, (1, 1), (1, 1), Some([3.0, 0.0, 0.0, 1.0]), 3.0, 1.0),
];

const TEXT: u32 = 0x900;

fn round(v: f64) -> i32 {
    half_up(v)
}

/// A height or width in device pixels: rounded, at least 1, its sign
/// kept; none stays none.
fn device(v: i32, scale: f64) -> i32 {
    if v == 0 {
        return 0;
    }
    round(f64::from(v.abs()) * scale).max(1) * v.signum()
}

/// A device font's TEXTMETRIC (seven values) in logical units: halves
/// up, the descent the height less the ascent.
fn scaled_back(tm: &[i32], across: f64, up: f64) -> Vec<i32> {
    let y = |v: i32| round(f64::from(v) / up);
    let x = |v: i32| round(f64::from(v) / across);
    let (height, ascent) = (y(tm[0]), y(tm[1]));
    vec![height, ascent, height - ascent, y(tm[3]), y(tm[4]), x(tm[5]), x(tm[6])]
}

/// Windows realizes a raster font on the device: in every mode that
/// scales without turning, the font a height and width select is the
/// one MM_TEXT selects at the height in device pixels (by the length of
/// a logical unit up the page, rounded; no height MM_TEXT's no height)
/// and the width in device pixels (along it), stretched as MM_TEXT
/// stretches it, drawn at its device size, and TEXTMETRIC, the extent and
/// GetCharWidth are that font's scaled back to logical units, halves up:
/// MS Sans Serif with no height where two device pixels are a logical
/// unit is the cell of 16, 8 7 1 2 and an average width of 4 of 7, its
/// ink MM_TEXT's; at -16 the 37 pixel cell of -32, 19 high; at 16 MM_TEXT's
/// 32, its cell of 16 stretched twice.
#[test]
fn windows_realizes_a_raster_font_on_the_device_and_scales_it_back() {
    let faces = measured();
    assert_eq!(faces.len(), 7);
    let (mut checked, mut extents, mut inks) = (0, 0, 0);
    for face in &faces {
        assert_eq!(face.picks.len(), 161 + 80, "{}", face.name);
        for mode in &MODES {
            for line in face.lines.iter().filter(|l| l.mode == mode.name) {
                let (height, width) = (device(line.height, mode.up), device(line.width, mode.across));
                let Some(pick) = face.pick(height, width) else { continue };
                assert_eq!(line.tm[..7], scaled_back(pick, mode.across, mode.up)[..], "{} {} h {} w {}", face.name, mode.name, line.height, line.width);
                assert_eq!(line.tm[7], pick[7], "raster still: {} {}", face.name, mode.name);
                assert_eq!(line.face, face.name);
                checked += 1;
                let Some(text) = face.line("text", height, width) else { continue };
                // (The metric modes' units are not quite 96/254 and
                // 96/1440 of a pixel: Terminal's 72 pixels of extent at
                // 8 high is 190 tenths of a millimetre, 190.5 by 96/254.)
                let near = if mode.map == 2 || mode.map == 6 { 1 } else { 0 };
                let want = round(f64::from(text.ext[0]) / mode.across);
                assert!((line.ext[0] - want).abs() <= near, "{} {} h {}: extent {} for {want}", face.name, mode.name, line.height, line.ext[0]);
                assert_eq!(line.ext[1], line.tm[0]);
                assert_eq!(line.cw, text.cw.map(|w| round(f64::from(w) / mode.across)), "{} {} h {}", face.name, mode.name, line.height);
                extents += 1;
                // Drawn at the device size: the ink is MM_TEXT's where
                // the transform keeps x and y alike and upright.
                if ["x2", "x3", "half", "d3", "w2"].contains(&mode.name) {
                    let size = |ink: [i32; 4]| (ink[2] - ink[0], ink[3] - ink[1]);
                    assert_eq!(size(line.ink.unwrap()), size(text.ink.unwrap()), "{} {} h {}", face.name, mode.name, line.height);
                    inks += 1;
                }
            }
        }
    }
    assert_eq!((checked, extents, inks), (1477, 616, 217));
    // The headline cases.
    let sans = &faces[0];
    assert_eq!(sans.line("x2", 0, 0).unwrap().tm[..7], [8, 7, 1, 2, 0, 4, 7]);
    assert_eq!(sans.line("x2", 0, 0).unwrap().ink, sans.line("text", 16, 0).unwrap().ink);
    assert_eq!(sans.line("x2", -16, 0).unwrap().tm[0], 19);
    assert_eq!(sans.pick(-32, 0).unwrap()[0], 37);
    assert_eq!(sans.pick(32, 0).unwrap()[..2], [32, 26], "MM_TEXT stretches the cell of 16 twice");
    // A width picks the size too: 10 is 20 device pixels, the cell of
    // 16 stretched three times along the page (an average width of 21).
    assert_eq!(sans.pick(0, 20).unwrap()[5], 21);
    assert_eq!(sans.line("x2", 0, 10).unwrap().tm[5], 11);
}

/// A DC in `mode` (or MM_TEXT) with a font of this face, height and width.
fn dc_in(ctx: &ApiContext, memory: &mut Reads, mode: Option<&Mode>, face: &str, height: i32, width: i32) -> u32 {
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    set_mode(ctx, memory, hdc, mode);
    let font = font(ctx, memory, face, height, width);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    hdc
}

fn set_mode(ctx: &ApiContext, memory: &mut Reads, hdc: u32, mode: Option<&Mode>) {
    if let Some(mode) = mode {
        gdi(ctx, memory, "SetMapMode", &[hdc, mode.map]);
        if matches!(mode.map, MM_ISOTROPIC | MM_ANISOTROPIC) {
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
}

/// CreateFontIndirectA of a LOGFONT with this face, height and width.
fn font(ctx: &ApiContext, memory: &mut Reads, face: &str, height: i32, width: i32) -> u32 {
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[4..8].copy_from_slice(&width.to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    memory.write_bytes(0x200, &logfont);
    gdi(ctx, memory, "CreateFontIndirectA", &[0x200])
}

/// TEXTMETRIC's seven values, the extent of "Hello, World" and the widths
/// of 'W' and 'i', as the calls give them.
fn measure(ctx: &ApiContext, memory: &mut Reads, hdc: u32) -> (Vec<i32>, [i32; 2], [i32; 2]) {
    memory.write_bytes(TEXT, b"Hello, World");
    assert_eq!(gdi(ctx, memory, "GetTextMetricsA", &[hdc, 0xA00]), 1);
    assert_eq!(gdi(ctx, memory, "GetTextExtentPoint32A", &[hdc, TEXT, 12, 0xB00]), 1);
    assert_eq!(gdi(ctx, memory, "GetCharWidth32A", &[hdc, 'W' as u32, 'W' as u32, 0xB10]), 1);
    assert_eq!(gdi(ctx, memory, "GetCharWidth32A", &[hdc, 'i' as u32, 'i' as u32, 0xB14]), 1);
    let word = |memory: &mut Reads, va: u32| words(memory, va, 1)[0] as i32;
    let tm = (0..7).map(|i| word(memory, 0xA00 + 4 * i)).collect();
    (tm, [word(memory, 0xB00), word(memory, 0xB04)], [word(memory, 0xB10), word(memory, 0xB14)])
}

/// How many device pixels a logical unit is along the page and up it on
/// this DC.
fn scales(ctx: &ApiContext, hdc: u32) -> (f64, f64) {
    let [xx, yx, xy, yy] = crate::win32::gdipath::linear(&ctx.shared.borrow().gdi.dcs[&hdc].attrs).map(f64::from);
    (xx.hypot(yx), xy.hypot(yy))
}

/// OTW does as Windows: in each of the probe's scaling modes, at each of
/// its heights and widths, every raster face's TEXTMETRIC, extent and
/// widths are those MM_TEXT gives at the device height and width, scaled
/// back halves up. (OTW's bitmap faces are its own, not Windows' fonts,
/// and MM_TEXT picks among them by the cell height without stretching
/// them: that is left as it was.)
#[test]
fn a_raster_font_on_a_scaled_dc_is_mm_texts_at_the_device_size_scaled_back() {
    let (ctx, mut memory) = setup();
    let mut checked = 0;
    for face in measured() {
        for mode in &MODES {
            for line in face.lines.iter().filter(|l| l.mode == mode.name) {
                let hdc = dc_in(&ctx, &mut memory, Some(mode), &face.name, line.height, line.width);
                let (across, up) = scales(&ctx, hdc);
                let ours = measure(&ctx, &mut memory, hdc);
                let text = dc_in(&ctx, &mut memory, None, &face.name, device(line.height, up), device(line.width, across));
                let (tm, ext, cw) = measure(&ctx, &mut memory, text);
                let at = format!("{} {} h {} w {}", face.name, mode.name, line.height, line.width);
                assert_eq!(ours.0, scaled_back(&tm, across, up), "{at}");
                assert_eq!(ours.1, [round(f64::from(ext[0]) / across), ours.0[0]], "{at}");
                assert_eq!(ours.2, cw.map(|w| round(f64::from(w) / across)), "{at}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 7 * MODES.len() * 20);
}

/// Where OTW's face at the device height gives Windows' MM_TEXT
/// TEXTMETRIC (MS Sans Serif's cells of 13 and 16 are Wine's MS Sans
/// Serif with Windows' widths), OTW's on the scaled DC is Windows' to
/// the unit:
/// the doubling mode's no height 8 7 1 2 0 4 7, the extent 37.
#[test]
fn ms_sans_serif_on_a_scaled_dc_is_windows_where_the_device_face_is() {
    let (ctx, mut memory) = setup();
    let faces = measured();
    let sans = &faces[0];
    let mut same = 0;
    for mode in &MODES {
        for line in sans.lines.iter().filter(|l| l.mode == mode.name && l.width == 0) {
            let height = device(line.height, mode.up);
            let text = dc_in(&ctx, &mut memory, None, &sans.name, height, 0);
            let (tm, ..) = measure(&ctx, &mut memory, text);
            if sans.pick(height, 0).is_none_or(|pick| pick[..7] != tm[..]) {
                continue;
            }
            let hdc = dc_in(&ctx, &mut memory, Some(mode), &sans.name, line.height, 0);
            let (ours, ext, cw) = measure(&ctx, &mut memory, hdc);
            assert_eq!(ours[..], line.tm[..7], "{} h {}", mode.name, line.height);
            if sans.line("text", height, 0).is_some_and(|t| t.ext[0] == measure(&ctx, &mut memory, text).1[0]) && mode.map != 2 && mode.map != 6 {
                assert_eq!((ext, cw), (line.ext, line.cw), "{} h {}", mode.name, line.height);
            }
            same += 1;
        }
    }
    // (Of the 198 lines; the cell of 20's internal leading is a unit
    // more in OTW, so it is not among them. 29 before #1269, when MM_TEXT
    // did not stretch the cells of 13 and 16 as Windows does.)
    assert_eq!(same, 55);
    let hdc = dc_in(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 0, 0);
    assert_eq!(measure(&ctx, &mut memory, hdc), (vec![8, 7, 1, 2, 0, 4, 7], [37, 8], [7, 2]));
}

/// The device bounding box of the ink of "Hello" drawn by TextOutA at
/// the logical origin, which is device (20, 20).
fn ink(ctx: &ApiContext, memory: &mut Reads, mode: Option<&Mode>, face: &str, height: i32) -> [i32; 4] {
    const W: i32 = 240;
    const H: i32 = 120;
    let (dc, bits) = section_dc(ctx, memory, W as u32, &vec![0x00FF_FFFF; (W * H) as usize], 0x1_0000);
    set_mode(ctx, memory, dc, mode);
    gdi(ctx, memory, "SetViewportOrgEx", &[dc, 20, 20, 0]);
    let font = font(ctx, memory, face, height, 0);
    gdi(ctx, memory, "SelectObject", &[dc, font]);
    gdi(ctx, memory, "SetBkMode", &[dc, 1]);
    memory.write_bytes(TEXT, b"Hello");
    assert_eq!(gdi(ctx, memory, "TextOutA", &[dc, 0, 0, TEXT, 5]), 1);
    let pixels = words(memory, bits, (W * H) as usize);
    let mut bounds = [W, H, -1, -1];
    for (i, p) in pixels.iter().enumerate() {
        if p & 0xFF_FFFF != 0xFF_FFFF {
            let (x, y) = (i as i32 % W, i as i32 / W);
            bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x + 1), bounds[3].max(y + 1)];
        }
    }
    bounds
}

/// A raster font on a scaled DC is drawn at its device size: MS Sans
/// Serif with no height where two or three device pixels are a logical
/// unit, or half of one, or two thirds, is drawn as MM_TEXT draws its
/// cell of 16, not 8 (or 5, 32, 24) pixels high; at 16 where a logical
/// unit is two pixels as MM_TEXT's 32. Windows' ink at no height
/// doubled is that of MM_TEXT's 16 too (1, 3 to 31, 13 from the origin).
#[test]
fn a_raster_font_on_a_scaled_dc_is_drawn_at_its_device_size() {
    let (ctx, mut memory) = setup();
    let text16 = ink(&ctx, &mut memory, None, "MS Sans Serif", 16);
    assert!(text16[3] - text16[1] > 8, "{text16:?}");
    for mode in &MODES[..4] {
        assert_eq!(ink(&ctx, &mut memory, Some(mode), "MS Sans Serif", 0), text16, "{}", mode.name);
    }
    assert_eq!(ink(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 16), ink(&ctx, &mut memory, None, "MS Sans Serif", 32));
    assert_eq!(ink(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", -6), ink(&ctx, &mut memory, None, "MS Sans Serif", -12));
    // In MM_TEXT as before: the logical height is the device's.
    assert_eq!(ink(&ctx, &mut memory, None, "MS Sans Serif", 0), text16);
}

/// ExtTextOut's lpDx and the current position are logical: on a scaled
/// DC a character's place is its logical place on the device, and
/// TA_UPDATECP moves the position by the logical width (the extent).
#[test]
fn a_scaled_dcs_advances_and_current_position_are_logical() {
    let (ctx, mut memory) = setup();
    let doubled = &MODES[0];
    let dc = dc_in(&ctx, &mut memory, Some(doubled), "MS Sans Serif", 0, 0);
    assert_eq!(dc_font_raster(&ctx, dc).device_advances(&[5, 5, 3]), [10, 10, 6]);
    let thirds = dc_in(&ctx, &mut memory, Some(&MODES[3]), "MS Sans Serif", 0, 0);
    assert_eq!(dc_font_raster(&ctx, thirds).device_advances(&[2, 2, 2]), [1, 2, 1], "each place rounded, halves up");
    memory.write_bytes(TEXT, b"Hello");
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[dc, TEXT, 5, 0xB00]), 1);
    let width = words(&mut memory, 0xB00, 1)[0];
    gdi(&ctx, &mut memory, "SetTextAlign", &[dc, 1]);
    assert_eq!(gdi(&ctx, &mut memory, "TextOutA", &[dc, 3, 4, TEXT, 5]), 1);
    gdi(&ctx, &mut memory, "GetCurrentPositionEx", &[dc, 0xC00]);
    assert_eq!(words(&mut memory, 0xC00, 2), [width, 0]);
}

fn dc_font_raster(ctx: &ApiContext, hdc: u32) -> DeviceFont {
    let shared = ctx.shared.borrow();
    shared.gdi.dc_raster(&shared.gdi.dcs[&hdc].attrs)
}

/// ScriptPlace's raster advances where a unit is finer than a pixel:
/// each glyph's device advance scaled back, then each sum along the run
/// taken to the device and back, halves up (usp1289.c 1366b, #1366, MS
/// Sans Serif's 'l' of 3 pixels and 'A' of 9 in runs of twelve, window
/// 3, 5, 5, 7 to viewport 2, 2, 4, 4); where a pixel is finer, nothing
/// moves (window 2 to viewport 3: 2s and 6s).
#[test]
fn logical_advances_scale_places_back_over_the_single_precision_reciprocal() {
    let (ctx, mut memory) = setup();
    let dc = dc_in(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 0, 0);
    let mut font = dc_font_raster(&ctx, dc);
    // MS Sans Serif's "Hello" on the device: 10 8 3 3 8.
    let hello = [10, 8, 3, 3, 8];
    let mut at = |viewport: f32, window: f32| {
        font.across = f64::from(viewport / window);
        font.logical_advances(&hello)
    };
    // 1 / f32(4/7) is 1.7499999: 17.5 and 31.5 go down.
    assert_eq!(at(4.0, 7.0), [17, 14, 6, 5, 14]);
    // 1 / f32(2/7) is 3.4999998: 73.5 goes down.
    assert_eq!(at(2.0, 7.0), [35, 28, 10, 11, 28]);
    // 1 / f32(8/9) is 1.125 exactly: 23.625 is 24, a half would go up.
    assert_eq!(at(8.0, 9.0), [11, 9, 4, 3, 9]);
    // 1 / f32(2/3) is 1.5: 31.5 goes up.
    assert_eq!(at(2.0, 3.0), [15, 12, 5, 4, 12]);
    // 1 / f32(2/9) is 4.5: 94.5 goes up.
    assert_eq!(at(2.0, 9.0), [45, 36, 14, 13, 36]);
}

/// SetTextCharacterExtra's extra on a scaled DC: each running sum of it
/// scaled to the device, halves up, the steps between (cell1360.c,
/// `extra3`, #1499: MS Sans Serif's "Hello" with an extra of 3, the 'o'
/// placed 4 extras on and the cell 5: MM_LOMETRIC's 5 and 6 pixels, a
/// world scale of 1.5's 18 and 23, 1.25's 15 and 19, 2's 24 and 30).
/// Where a unit is a pixel along the run, or with no extra, nothing
/// moves.
#[test]
fn a_character_extra_on_a_scaled_dc_is_scaled_as_a_running_sum() {
    let (ctx, mut memory) = setup();
    let dc = dc_in(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 0, 0);
    let mut font = dc_font_raster(&ctx, dc);
    let mut at = |across: f64, extra: i32| {
        font.across = across;
        let steps = font.extra_steps(extra, 5);
        (steps[..4].iter().sum::<i32>(), steps.iter().sum::<i32>(), steps)
    };
    // MM_LOMETRIC on Windows' 96 dpi screen: 1.134 pixels a character.
    assert_eq!(at(1024.0 / 2709.0, 3), (5, 6, vec![1, 1, 1, 2, 1]));
    assert_eq!(at(1.5, 3).0..at(1.5, 3).1, 18..23);
    assert_eq!(at(1.25, 3).0..at(1.25, 3).1, 15..19);
    assert_eq!(at(2.0, 3), (24, 30, vec![6; 5]));
    assert_eq!(at(1.0, 3).2, [3; 5]);
    assert_eq!(at(1.0, -2).2, [-2; 5]);
    for across in [1.0, 1024.0 / 2709.0, 1.5, 2.0] {
        assert_eq!(at(across, 0).2, [0; 5]);
    }
}

#[test]
fn snapped_advances_are_scriptplaces_on_a_shrinking_dc() {
    let (ctx, mut memory) = setup();
    let dc = dc_in(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 0, 0);
    let mut font = dc_font_raster(&ctx, dc);
    let mut at = |across: f64, each: i32, n: usize| {
        font.across = across;
        font.snapped_advances(&vec![each; n])
    };
    // 3 * 3/2 = 4.5, 5 each; 9 * 3/2 = 13.5, 14 each.
    assert_eq!(at(2.0 / 3.0, 5, 12), [5, 6, 4, 5, 6, 4, 5, 6, 4, 5, 6, 4]);
    assert_eq!(at(2.0 / 3.0, 14, 6), [14, 15, 13, 14, 15, 13]);
    assert_eq!(at(2.0 / 5.0, 8, 12), [8, 7, 10, 8, 7, 8, 7, 10, 8, 7, 8, 7]);
    assert_eq!(at(2.0 / 5.0, 23, 8), [23, 22, 25, 23, 22, 23, 22, 25]);
    assert_eq!(at(4.0 / 5.0, 4, 12), [4, 4, 5, 3, 4, 4, 4, 5, 3, 4, 4, 4]);
    assert_eq!(at(4.0 / 5.0, 11, 12), [11, 12, 10, 11, 11, 11, 12, 10, 11, 11, 11, 12]);
    assert_eq!(at(4.0 / 7.0, 5, 12), [5, 6, 5, 3, 6, 5, 5, 5, 6, 5, 3, 6]);
    assert_eq!(at(4.0 / 7.0, 16, 12), [16, 16, 15, 18, 16, 15, 16, 16, 16, 15, 18, 16]);
    assert_eq!(at(3.0 / 2.0, 2, 6), [2; 6]);
    assert_eq!(at(3.0 / 2.0, 6, 6), [6; 6]);
    font.across = 2.0 / 3.0;
    // "lAlA..": 5 15 4 14 6 13, a half at every glyph.
    assert_eq!(font.snapped_advances(&[5, 14, 5, 14, 5, 14, 5, 14]), [5, 15, 4, 14, 6, 13, 5, 15]);
}

/// DrawText measures a line in a raster font on a scaled DC as
/// GetTextExtentPoint32 does, in logical units.
#[test]
fn draw_text_measures_a_raster_line_in_logical_units() {
    let (ctx, mut memory) = setup();
    let dc = dc_in(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 0, 0);
    memory.write_bytes(TEXT, b"Hello, World");
    gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[dc, TEXT, 12, 0xB00]);
    let extent = words(&mut memory, 0xB00, 2);
    assert_eq!(extent, [37, 8]);
    memory.write_bytes(0xD00, &[0u8; 16]);
    let call = crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &ImportName::ByName("DrawTextA".into()), &[dc, TEXT, 12, 0xD00, 0x400 | 0x20], 0);
    assert!(call.is_some_and(|c| c.value == 8));
    assert_eq!(words(&mut memory, 0xD00, 4), [0, 0, 37, 8]);
}

/// `pick` lines (`font "FACE"`, `pick h H w W tm ...`) by face: the
/// height and width asked and the TEXTMETRIC given.
fn picks(text: &str) -> Vec<(String, i32, i32, Vec<i32>)> {
    let mut face = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            face = rest.trim_end_matches('"').to_string();
        } else if let Some(rest) = line.strip_prefix("pick h ") {
            let n = numbers(&rest.replace(" w ", " ").replace(" tm ", " "));
            out.push((face.clone(), n[0], n[1], n[2..].to_vec()));
        }
    }
    out
}

const WIDTHS: &str = include_str!("testdata/wid1269-windows.txt");

/// Windows' mapper (`strikes::pick`) against every `pick` line of the six
/// faces with a table (#1269): hfont1255.c's heights -60 to 100 and widths
/// 1 to 40 at heights 0 and 32, and round wid1269's widths 1 to 30 at
/// thirteen heights (`testdata/wid1269-windows.txt`, run 51176785123,
/// Server 2025 and 2022 the same). Each is the strike's cell and internal
/// leading times the stretch up, its average width times the stretch
/// along. With no width all but 24 of 966 (Courier past 57 and at -58,
/// fixed pitch, #1455; MS Serif at 91 and -59, the System font at 92 and
/// 13 of Small Fonts, whose strikes under 8 are its own); with a width
/// 2166 of 2430, the rest counted (#1473).
#[test]
fn the_mapper_stretches_the_strike_windows_stretches() {
    let (mut checked, mut wrong) = ([0; 2], [Vec::new(), Vec::new()]);
    for (face, height, width, tm) in picks(WINDOWS).into_iter().chain(picks(WIDTHS)) {
        let Some(strikes) = strikes::strikes(&face) else { continue };
        let s = strikes::pick(strikes, height, width);
        let kind = usize::from(width != 0);
        checked[kind] += 1;
        if [s.strike.cell * s.up, s.strike.internal * s.up, s.strike.average * s.along] != [tm[0], tm[3], tm[5]] {
            wrong[kind].push(format!("{face} {height} {width}"));
        }
    }
    assert_eq!(checked, [6 * 161, 6 * 80 + 5 * 390]);
    // (With a width most are Small Fonts', none the System font's or
    // Fixedsys'.)
    assert_eq!([wrong[0].len(), wrong[1].len()], [24, 264], "{wrong:?}");
    assert!(wrong[1].iter().all(|w| !w.starts_with("System") && !w.starts_with("Fixedsys")), "{wrong:?}");
    assert!(wrong[1].iter().filter(|w| w.starts_with("Small Fonts")).count() > 150);
    assert!(wrong[0].iter().all(|w| w.starts_with("Courier") || w.starts_with("Small Fonts") || w.starts_with("MS Serif") || w == "System 92 0"), "{wrong:?}");
    // The headline cases: MS Sans Serif at 32 is its cell of 16 twice, at
    // 26 and 39 the cell of 13 two and three times, at 40 the cell of 20
    // twice; with no height a width of 11 to 17 is the cell of 16 twice
    // along the page, 18 to 24 three times.
    let sans = strikes::strikes("MS Sans Serif").unwrap();
    let at = |h, w| {
        let s = strikes::pick(sans, h, w);
        (s.strike.cell, s.along, s.up)
    };
    assert_eq!([at(32, 0), at(26, 0), at(39, 0), at(40, 0)], [(16, 2, 2), (13, 2, 2), (13, 3, 3), (20, 2, 2)]);
    assert_eq!([at(0, 10), at(0, 11), at(0, 17), at(0, 18), at(0, 24)], [(16, 1, 1), (16, 2, 1), (16, 2, 1), (16, 3, 1), (16, 3, 1)]);
    // Past five times up the page a strike stretched as many times both
    // ways is taken over one stretched more up than along: MS Sans Serif
    // -13 where a logical unit is 8 pixels up the page (an em of 104) is
    // the cell of 25 five times on Windows (tmHeight 16, "X" 70: ext1454.c
    // round 1441b, #1489), not the cell of 16 eight times up, five along;
    // at 91 the cell of 29 three times, not 13 seven times up (a `pick`
    // line: tmHeight 87, internal leading 15).
    assert_eq!([at(-104, 0), at(91, 0)], [(25, 5, 5), (29, 3, 3)]);
}

/// With a width, a Small Fonts strike of fewer than 6 rows (3 and 5) costs
/// more (#1473): at 26 and widths 15 to 28 Windows gives the cell of 13
/// twice up, not the cell of 5 five times, and with no height a width of
/// 10 to 15 the cell of 8 twice up (wid1269-windows.txt, hfont1255-
/// windows.txt). With no width nothing changes: 15 is still the cell of 5
/// three times (one of the 30 lines counted above), 25 five times, 5 the
/// cell of 5 and -6 the cell of 3 twice.
#[test]
fn a_width_passes_over_small_fonts_smallest_strikes() {
    let small = strikes::strikes("Small Fonts").unwrap();
    let at = |h, w| {
        let s = strikes::pick(small, h, w);
        (s.strike.cell, s.along, s.up)
    };
    assert_eq!([at(26, 15), at(26, 21), at(26, 28)], [(13, 3, 2), (13, 4, 2), (13, 5, 2)]);
    assert_eq!([at(0, 10), at(0, 14), at(16, 15)], [(8, 3, 2), (8, 4, 2), (8, 4, 2)]);
    assert_eq!([at(15, 0), at(25, 0), at(5, 0), at(-6, 0), at(3, 0)], [(5, 3, 3), (5, 5, 5), (5, 1, 1), (3, 2, 2), (3, 1, 1)]);
}

const ENUMERATED: &str = include_str!("testdata/fon1473-windows.txt");

/// Each face's strikes in `strikes.rs` are the fonts EnumFontFamiliesExW
/// gives for it on Windows (hfont1255.c round fon1473, run 51202673563,
/// Server 2025 and 2022 the same): cell, internal leading and average
/// width, those of the 96 and the 120 dpi file that are alike once.
#[test]
fn the_strikes_are_the_fonts_windows_enumerates() {
    let mut enumerated: Vec<(String, strikes::Strike)> = Vec::new();
    for line in ENUMERATED.lines().filter(|l| l.starts_with("enum \"")) {
        let (face, rest) = line["enum \"".len()..].split_once('"').unwrap();
        let n = numbers(&rest.replace("type", "").replace("tm", "").replace("aspect", ""));
        let strike = strikes::Strike { cell: n[1], internal: n[2], average: n[3] };
        if !enumerated.contains(&(face.to_string(), strike)) {
            enumerated.push((face.to_string(), strike));
        }
    }
    for face in ["MS Sans Serif", "MS Serif", "Courier", "System", "Fixedsys", "Small Fonts"] {
        let mut windows: Vec<_> = enumerated.iter().filter(|(f, _)| f == face).map(|(_, s)| (s.cell, s.internal, s.average)).collect();
        windows.sort();
        let ours: Vec<_> = strikes::strikes(face).unwrap().iter().map(|s| (s.cell, s.internal, s.average)).collect();
        assert_eq!(ours, windows, "{face}");
    }
    assert_eq!(enumerated.len(), 10 + 13 + 4 + 1 + 1 + 9);
}

/// OTW's MM_TEXT TEXTMETRIC is Windows' `pick` line wherever the mapper
/// stretches a strike OTW has Windows' face of (MS Sans Serif's cells of
/// 13 and 16, the System font): the face realized is the strike
/// stretched, its metrics the strike's times the stretch.
#[test]
fn a_stretched_raster_fonts_metrics_are_windows() {
    let (ctx, mut memory) = setup();
    let (mut checked, mut wrong) = (0, Vec::new());
    for face in measured().iter().filter(|f| f.name == "MS Sans Serif" || f.name == "System") {
        let strikes = strikes::strikes(&face.name).unwrap();
        for ((height, width), tm) in &face.picks {
            let s = strikes::pick(strikes, *height, *width);
            if (s.along, s.up) == (1, 1) || ![13, 16].contains(&s.strike.cell) || [s.strike.cell * s.up, s.strike.average * s.along] != [tm[0], tm[5]] {
                continue;
            }
            let hdc = dc_in(&ctx, &mut memory, None, &face.name, *height, *width);
            let (ours, ..) = measure(&ctx, &mut memory, hdc);
            checked += 1;
            // (OTW's cell of 13 is 12 at its widest, a 'W' of 12 where
            // Windows' is 11: not the stretch's.)
            let compared = if s.strike.cell == 13 { 6 } else { 7 };
            if ours[..compared] != tm[..compared] {
                wrong.push(format!("{} h {height} w {width}: ours {ours:?} windows {:?}", face.name, &tm[..7]));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 273);
}
