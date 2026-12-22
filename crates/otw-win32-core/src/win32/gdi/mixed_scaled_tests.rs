//! Text a raster font lacks on a scaled DC (#1270):
//! `testdata/hfont1270-windows.txt` is what
//! scripts/windows-oracle/hfont1270.c printed on Windows Server 2025 (run
//! 50887471432; Server 2022 the same, line for line): for MS Sans Serif,
//! System and Courier, in MM_TEXT at nineteen heights and in six modes
//! that scale without turning (x2, x3, half, d3, MM_LOMETRIC and a world
//! transform of 2) at heights 0, -11, -16 and 13, for "Ab cd" and five
//! wide strings mixing ASCII with Greek, Cyrillic, CJK and symbols (or of
//! those alone): TEXTMETRIC's height and ascent, GetTextExtentPoint32W,
//! GetTextExtentExPointW's extents and GetCharWidth32W of each code unit
//! (logical units), and the device box of the ink of TextOutW at the
//! logical origin, device (400, 400).
//!
//! Windows draws the CJK and symbol characters in a TrueType font linked
//! to the raster one, and Greek and Cyrillic as the raster font's default
//! character; OTW draws all of them in DejaVu Sans and the fonts linked to
//! it (`gdi::mixed`), so its absolute numbers are its own. What the probe
//! shows, and the tests pin, is the rule: the line on a scaled DC is the
//! line MM_TEXT gives at the device height, drawn at its device size and
//! measured in logical units by scaling it back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/hfont1270-windows.txt");

/// The probe's strings.
const STRINGS: [(&str, &str); 6] = [
    ("ascii", "Ab cd"),
    ("greek", "Ab \u{3B1}\u{3B2}\u{3B3} cd"),
    ("cyrillic", "Ab \u{436}\u{438}\u{43B} cd"),
    ("cjk", "Ab \u{6F22}\u{5B57} cd"),
    ("symbol", "Ab \u{2605}\u{2192} cd"),
    ("only", "\u{3B1}\u{436}\u{6F22}\u{2605}"),
];

/// A line of the probe: the extent, each code unit's extent and width,
/// the ink.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    ext: [i32; 2],
    exex: Vec<i32>,
    cw: Vec<i32>,
    ink: Option<[i32; 4]>,
}

/// Each face's lines by (mode, height, string).
fn measured() -> Vec<(String, Vec<((String, i32, String), Line)>)> {
    let mut faces: Vec<(String, Vec<_>)> = Vec::new();
    let numbers = |text: &str| -> Vec<i32> { text.split_whitespace().map(|n| n.parse().unwrap()).collect() };
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            faces.push((rest.trim_end_matches('"').to_string(), Vec::new()));
            continue;
        }
        let Some((mode, rest)) = line.split_once(" h ").filter(|_| !line.starts_with("dpi")) else { continue };
        let (height, rest) = rest.split_once(" s ").unwrap();
        let (string, rest) = rest.split_once(" tm ").unwrap();
        let (_, rest) = rest.split_once(" ext ").unwrap();
        let (ext, rest) = rest.split_once(" exex ").unwrap();
        let (exex, rest) = rest.split_once(" cw").unwrap();
        let (cw, ink) = rest.split_once(" ink ").unwrap();
        let ext = numbers(ext);
        let ink = (ink != "none").then(|| numbers(ink).try_into().unwrap());
        let key = (mode.to_string(), height.parse().unwrap(), string.to_string());
        faces.last_mut().unwrap().1.push((key, Line { ext: [ext[0], ext[1]], exex: numbers(exex), cw: numbers(cw), ink }));
    }
    faces
}

fn find<'a>(lines: &'a [((String, i32, String), Line)], mode: &str, height: i32, string: &str) -> &'a Line {
    &lines.iter().find(|(k, _)| k.0 == mode && k.1 == height && k.2 == string).unwrap_or_else(|| panic!("{mode} {height} {string}")).1
}

/// A scaling mode of the probe: the mapping mode, window and viewport
/// extents, the world transform's scale, and how many device pixels a
/// logical unit is.
struct Mode {
    name: &'static str,
    map: u32,
    window: i32,
    viewport: i32,
    world: f32,
    scale: f64,
    /// (Across: MM_LOMETRIC's 1024 pixels to 2709 tenths, #1454; `scale`
    /// is down, 768 to 2032.)
    across: f64,
}

const MODES: [Mode; 6] = [
    Mode { name: "x2", map: 7, window: 1, viewport: 2, world: 1.0, scale: 2.0, across: 2.0 },
    Mode { name: "x3", map: 7, window: 1, viewport: 3, world: 1.0, scale: 3.0, across: 3.0 },
    Mode { name: "half", map: 7, window: 2, viewport: 1, world: 1.0, scale: 0.5, across: 0.5 },
    Mode { name: "d3", map: 7, window: 3, viewport: 2, world: 1.0, scale: 2.0 / 3.0, across: 2.0 / 3.0 },
    Mode { name: "lometric", map: 2, window: 1, viewport: 1, world: 1.0, scale: 96.0 / 254.0, across: 1024.0 / 2709.0 },
    Mode { name: "w2", map: 1, window: 1, viewport: 1, world: 2.0, scale: 2.0, across: 2.0 },
];

/// The device height a raster font's height selects (`LogFont::on_device`).
fn device_height(height: i32, scale: f64) -> i32 {
    if height == 0 {
        return 0;
    }
    half_up(f64::from(height.unsigned_abs()) * scale).max(1) * height.signum()
}

/// Windows draws the run it links to a raster font at the device size,
/// and measures the line in logical units: on every scaled DC of the
/// probe the ink of a line with CJK or symbols is within a few pixels of
/// MM_TEXT's at the device height, and its extent, scaled to the device,
/// near MM_TEXT's there (its linked TrueType font is made from the
/// LOGFONT on the device, #1254, not quite the size MM_TEXT links at, so
/// the two are not equal); where it does not link (Greek and Cyrillic,
/// the raster font's default character) the extent is MM_TEXT's at the
/// device height scaled back, within a unit.
#[test]
fn windows_draws_a_raster_fonts_linked_run_at_the_device_size() {
    let mut checked = 0;
    for (face, lines) in measured() {
        for mode in &MODES {
            for height in [0, -11, -16, 13] {
                for (string, _) in STRINGS {
                    let line = find(&lines, mode.name, height, string);
                    let text = find(&lines, "text", device_height(height, mode.scale), string);
                    let at = format!("{face} {} h {height} {string}", mode.name);
                    let back = half_up(f64::from(text.ext[0]) / mode.across);
                    if matches!(string, "cjk" | "symbol" | "only") {
                        let (ink, near) = (line.ink.unwrap(), text.ink.unwrap());
                        let ratio = f64::from(ink[2] - ink[0]) / f64::from(near[2] - near[0]);
                        assert!((0.85..1.65).contains(&ratio), "{at}: ink {ink:?}, MM_TEXT's {near:?}");
                        assert!(((ink[3] - ink[1]) - (near[3] - near[1])).abs() <= 4, "{at}: ink {ink:?}, MM_TEXT's {near:?}");
                        let ratio = f64::from(line.ext[0]) / f64::from(back);
                        assert!((0.85..1.65).contains(&ratio), "{at}: {} for {back}", line.ext[0]);
                    } else {
                        assert!((line.ext[0] - back).abs() <= 1, "{at}: {} for {back}", line.ext[0]);
                    }
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 3 * MODES.len() * 4 * STRINGS.len());
}

const TEXT: u32 = 0x900;
const W: i32 = 400;
const H: i32 = 110;

fn font(ctx: &ApiContext, memory: &mut Reads, face: &str, height: i32) -> u32 {
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    memory.write_bytes(0x200, &logfont);
    gdi(ctx, memory, "CreateFontIndirectA", &[0x200])
}

fn set_mode(ctx: &ApiContext, memory: &mut Reads, hdc: u32, mode: Option<&Mode>) {
    let Some(mode) = mode else { return };
    gdi(ctx, memory, "SetMapMode", &[hdc, mode.map]);
    if mode.map == 7 {
        gdi(ctx, memory, "SetWindowExtEx", &[hdc, mode.window as u32, mode.window as u32, 0]);
        gdi(ctx, memory, "SetViewportExtEx", &[hdc, mode.viewport as u32, mode.viewport as u32, 0]);
    }
    if mode.world != 1.0 {
        gdi(ctx, memory, "SetGraphicsMode", &[hdc, 2]);
        let xform: Vec<u8> = [mode.world, 0.0, 0.0, mode.world, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x600, &xform);
        assert_eq!(gdi(ctx, memory, "SetWorldTransform", &[hdc, 0x600]), 1);
    }
}

/// A white section DC in `mode` (or MM_TEXT), its logical origin at
/// device (20, 20), with a font of this face and height, and its bits.
fn dc_in(ctx: &ApiContext, memory: &mut Reads, mode: Option<&Mode>, face: &str, height: i32) -> (u32, u32) {
    let (dc, bits) = section_dc(ctx, memory, W as u32, &vec![0x00FF_FFFF; (W * H) as usize], 0x1_0000);
    set_mode(ctx, memory, dc, mode);
    gdi(ctx, memory, "SetViewportOrgEx", &[dc, 20, 20, 0]);
    let font = font(ctx, memory, face, height);
    gdi(ctx, memory, "SelectObject", &[dc, font]);
    gdi(ctx, memory, "SetBkMode", &[dc, 1]);
    (dc, bits)
}

fn wide(memory: &mut Reads, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(TEXT, &bytes);
    units.len() as u32
}

fn ink_of(memory: &mut Reads, bits: u32) -> Option<[i32; 4]> {
    let pixels = words(memory, bits, (W * H) as usize);
    let mut bounds = [W, H, -1, -1];
    for (i, p) in pixels.iter().enumerate() {
        if p & 0xFF_FFFF != 0xFF_FFFF {
            let (x, y) = (i as i32 % W, i as i32 / W);
            bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x + 1), bounds[3].max(y + 1)];
        }
    }
    (bounds[2] >= 0).then_some(bounds)
}

/// What the probe asks of `text` on a DC: the extent, the extents of
/// each code unit, the width of each and the ink of TextOutW at the
/// logical origin.
fn measure(ctx: &ApiContext, memory: &mut Reads, dc: u32, bits: u32, text: &str) -> Line {
    let n = wide(memory, text);
    assert_eq!(gdi(ctx, memory, "GetTextExtentPoint32W", &[dc, TEXT, n, 0xB00]), 1);
    let ext = words(memory, 0xB00, 2).iter().map(|&v| v as i32).collect::<Vec<_>>();
    assert_eq!(gdi(ctx, memory, "GetTextExtentExPointW", &[dc, TEXT, n, 0, 0, 0xC00, 0xB08]), 1);
    let exex = words(memory, 0xC00, n as usize).iter().map(|&v| v as i32).collect();
    let units: Vec<u16> = text.encode_utf16().collect();
    let cw = units
        .iter()
        .map(|&u| {
            assert_eq!(gdi(ctx, memory, "GetCharWidth32W", &[dc, u32::from(u), u32::from(u), 0xB10]), 1);
            words(memory, 0xB10, 1)[0] as i32
        })
        .collect();
    assert_eq!(gdi(ctx, memory, "TextOutW", &[dc, 0, 0, TEXT, n]), 1);
    Line { ext: [ext[0], ext[1]], exex, cw, ink: ink_of(memory, bits) }
}

fn fonts_present() -> bool {
    let ok = crate::win32::fonts::db().family_index(super::mixed::FIRST).is_some();
    if !ok {
        eprintln!("skipping: no DejaVu Sans");
    }
    ok
}

/// OTW does as Windows: replaying the probe, on each scaled DC, at each
/// height, for each string, GetTextExtentPoint32W, GetTextExtentExPointW
/// and GetCharWidth32W are what MM_TEXT gives at the device height
/// scaled back, halves up (each extent its own place scaled back, so the
/// last is the whole line's), and TextOutW's ink is MM_TEXT's at the
/// device height to the pixel: the characters the face lacks in TrueType
/// at the device face's cell, at their device places. (Before, a line
/// with characters past the face took the face at the logical height and
/// drew it there: half size where two device pixels are a logical unit.)
#[test]
fn a_line_past_a_raster_face_on_a_scaled_dc_is_mm_texts_at_the_device_size_scaled_back() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = setup();
    let back = |v: i32, scale: f64| half_up(f64::from(v) / scale);
    let mut checked = 0;
    for (face, lines) in measured() {
        for mode in &MODES {
            for height in [0, -11, -16, 13] {
                for (name, text) in STRINGS {
                    // (Each probe line replayed: its mode, face, height and string.)
                    find(&lines, mode.name, height, name);
                    let (dc, bits) = dc_in(&ctx, &mut memory, Some(mode), &face, height);
                    let ours = measure(&ctx, &mut memory, dc, bits, text);
                    let (dc, bits) = dc_in(&ctx, &mut memory, None, &face, device_height(height, mode.scale));
                    let device = measure(&ctx, &mut memory, dc, bits, text);
                    let at = format!("{face} {} h {height} {name}", mode.name);
                    let want = Line {
                        ext: [back(device.ext[0], mode.across), back(device.ext[1], mode.scale)],
                        exex: device.exex.iter().map(|&e| back(e, mode.across)).collect(),
                        cw: device.cw.iter().map(|&w| back(w, mode.across)).collect(),
                        ink: device.ink,
                    };
                    assert_eq!(ours, want, "{at}");
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 3 * MODES.len() * 4 * STRINGS.len());
}

/// MS Sans Serif with no height where two device pixels are a logical
/// unit: "Ab 漢字 cd" is drawn as MM_TEXT draws it (its cell of 16, not
/// 8), twice as wide as the logical line, which GetTextExtentPoint32W
/// gives half MM_TEXT's (Windows: 34 of 68, ink 400 401 467 414 in both).
#[test]
fn ms_sans_serifs_cjk_line_doubled_is_mm_texts_measured_in_half() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = setup();
    let text = "Ab \u{6F22}\u{5B57} cd";
    let (dc, bits) = dc_in(&ctx, &mut memory, None, "MS Sans Serif", 0);
    let plain = measure(&ctx, &mut memory, dc, bits, text);
    let (dc, bits) = dc_in(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 0);
    let doubled = measure(&ctx, &mut memory, dc, bits, text);
    assert_eq!(doubled.ink, plain.ink);
    assert_eq!(doubled.ext, [half_up(f64::from(plain.ext[0]) / 2.0), 8]);
    let windows = measured();
    let sans = &windows[0].1;
    assert_eq!(find(sans, "x2", 0, "cjk").ink, find(sans, "text", 0, "cjk").ink);
    assert_eq!(find(sans, "x2", 0, "cjk").ext, [34, 8]);
    assert_eq!(find(sans, "text", 0, "cjk").ext, [68, 16]);
}

/// lpDx and the current position of a line past the face are logical
/// on a scaled DC: ExtTextOutW's places are the logical ones on the
/// device (as MM_TEXT's with lpDx doubled where a logical unit is two
/// pixels), TA_UPDATECP moves by the logical width, and DrawTextW's
/// DT_CALCRECT measures the line as GetTextExtentPoint32W.
#[test]
fn a_scaled_lines_advances_position_and_draw_text_are_logical() {
    if !fonts_present() {
        return;
    }
    let (ctx, mut memory) = setup();
    let text = "Ab \u{6F22}\u{5B57} cd";
    let dx = [5, 4, 2, 8, 8, 2, 4, 4];
    let dx_bytes: Vec<u8> = dx.iter().flat_map(|v: &i32| v.to_le_bytes()).collect();
    let doubled_bytes: Vec<u8> = dx.iter().flat_map(|v: &i32| (v * 2).to_le_bytes()).collect();
    let (dc, bits) = dc_in(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 0);
    let n = wide(&mut memory, text);
    memory.write_bytes(0xE00, &dx_bytes);
    assert_eq!(gdi(&ctx, &mut memory, "ExtTextOutW", &[dc, 0, 0, 0, 0, TEXT, n, 0xE00]), 1);
    let ours = ink_of(&mut memory, bits);
    let (plain, plain_bits) = dc_in(&ctx, &mut memory, None, "MS Sans Serif", 0);
    memory.write_bytes(0xE00, &doubled_bytes);
    assert_eq!(gdi(&ctx, &mut memory, "ExtTextOutW", &[plain, 0, 0, 0, 0, TEXT, n, 0xE00]), 1);
    assert_eq!(ours, ink_of(&mut memory, plain_bits));

    let (dc, _) = dc_in(&ctx, &mut memory, Some(&MODES[0]), "MS Sans Serif", 0);
    assert_eq!(gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[dc, TEXT, n, 0xB00]), 1);
    let extent = words(&mut memory, 0xB00, 2);
    gdi(&ctx, &mut memory, "SetTextAlign", &[dc, 1]);
    assert_eq!(gdi(&ctx, &mut memory, "TextOutW", &[dc, 0, 0, TEXT, n]), 1);
    gdi(&ctx, &mut memory, "GetCurrentPositionEx", &[dc, 0xC00]);
    assert_eq!(words(&mut memory, 0xC00, 2), [extent[0], 0]);
    gdi(&ctx, &mut memory, "SetTextAlign", &[dc, 0]);
    memory.write_bytes(0xD00, &[0u8; 16]);
    let call = crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &ImportName::ByName("DrawTextW".into()), &[dc, TEXT, n, 0xD00, 0x400 | 0x20], 0);
    assert!(call.is_some_and(|c| c.value == extent[1]));
    assert_eq!(words(&mut memory, 0xD00, 4), [0, 0, extent[0], extent[1]]);
}
