//! The font of a LOGFONT with no height (#1181):
//! `testdata/hfont1181-windows.txt` is what
//! scripts/windows-oracle/hfont1181.c printed on Windows Server 2025 (run
//! 50836403315; Server 2022 the same, line for line): for the fonts OTW
//! ships, Windows' own, the raster fonts and names no font has, TEXTMETRIC
//! at lfHeight 0, -8..-24 and 8..32, at 0 with a width and at 0 in a
//! mapping mode of two device units a logical one; then the stock fonts
//! and the fonts of the system metrics.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/hfont1181-windows.txt");

/// TMPF_VECTOR and TMPF_TRUETYPE of tmPitchAndFamily.
const VECTOR: i32 = 2;
const TRUETYPE: i32 = 4;

/// A measured face: the name and weight asked for, the face Windows
/// selected, and TEXTMETRIC (height, ascent, descent, internal and
/// external leading, average and greatest width, pitch and family) per
/// height, per width at height 0, and at height 0 in the doubling mode.
struct Measured {
    face: String,
    weight: i32,
    got: String,
    heights: Vec<(i32, Vec<i32>)>,
    widths: Vec<(i32, Vec<i32>)>,
    doubled: Vec<i32>,
}

impl Measured {
    fn at(&self, height: i32) -> &[i32] {
        &self.heights.iter().find(|h| h.0 == height).unwrap().1
    }

    fn truetype(&self) -> bool {
        self.at(0)[7] & TRUETYPE != 0
    }

    /// A raster font: neither TrueType nor one of the vector fonts
    /// (Modern, Roman, Script).
    fn raster(&self) -> bool {
        self.at(0)[7] & (TRUETYPE | VECTOR) == 0
    }
}

fn numbers(text: &str) -> Vec<i32> {
    text.split_whitespace().map(|n| n.parse().unwrap()).collect()
}

fn measured() -> Vec<Measured> {
    let mut faces: Vec<Measured> = Vec::new();
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (face, rest) = rest.split_once("\" weight ").unwrap();
            let (weight, got) = rest.split_once(": face \"").unwrap();
            faces.push(Measured {
                face: face.to_string(),
                weight: weight.parse().unwrap(),
                got: got.trim_end_matches('"').to_string(),
                heights: Vec::new(),
                widths: Vec::new(),
                doubled: Vec::new(),
            });
        } else if let Some(rest) = line.strip_prefix("h0w ") {
            let (width, tm) = rest.split_once(" tm ").unwrap();
            faces.last_mut().unwrap().widths.push((width.parse().unwrap(), numbers(tm)));
        } else if let Some(tm) = line.strip_prefix("h0x2 tm ") {
            faces.last_mut().unwrap().doubled = numbers(tm);
        } else if let Some(rest) = line.strip_prefix("h ") {
            let (height, tm) = rest.split_once(" tm ").unwrap();
            faces.last_mut().unwrap().heights.push((height.parse().unwrap(), numbers(tm)));
        }
    }
    faces
}

fn logfont(face: &str, height: i32, width: i32, weight: i32) -> LogFont {
    LogFont { height, width, escapement: 0, weight, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() }
}

/// The families of the font files the probe added on Windows: OTW's own.
const OURS: [&str; 11] = [
    "DejaVu Sans",
    "DejaVu Serif",
    "DejaVu Sans Mono",
    "Liberation Sans",
    "Liberation Serif",
    "Liberation Mono",
    "Carlito",
    "Caladea",
    "Gelasio",
    "Selawik",
    "Inconsolata SemiExpanded",
];

/// OTW's font for a measured face that is one of its own fonts by its
/// name (the very file measured on Windows), when it is there.
fn ours(face: &Measured, height: i32, width: i32) -> Option<Font> {
    if !OURS.contains(&face.face.as_str()) {
        return None;
    }
    Font::realize(&State::default(), &logfont(&face.face, height, width, face.weight)).filter(|font| font.face.family == face.face || font.face.win_family == face.face)
}

fn cell(font: &Font) -> [i32; 5] {
    let m = font.text_metrics();
    [m.height, m.ascent, m.descent, m.internal_leading, m.external_leading]
}

#[test]
fn the_measurements_are_all_there() {
    let faces = measured();
    assert_eq!(faces.len(), 48);
    assert!(faces.iter().all(|f| f.heights.len() == 43 && f.widths.len() == 3 && f.doubled.len() == 8 && f.heights.iter().all(|h| h.1.len() == 8)));
    assert_eq!(WINDOWS.lines().find(|l| l.starts_with("dpi")), Some("dpi 96"));
    assert_eq!((faces.iter().filter(|f| f.truetype()).count(), faces.iter().filter(|f| f.raster()).count()), (35, 10));
    // A name no font has, and no name, is Arial.
    for name in ["", "No Such Font 1181"] {
        assert!(faces.iter().filter(|f| f.face == name).all(|f| f.got == "Arial" && f.truetype()), "{name}");
    }
}

/// No height is an em of 16 pixels in every TrueType font (and in the
/// vector fonts): TEXTMETRIC at lfHeight 0 is the one at -16, whole. A
/// cell of 16 is another size in all of them but the two whose cell is
/// their em (Lucida Console, Marlett).
#[test]
fn windows_gives_a_truetype_font_without_a_height_the_16_pixel_em() {
    let faces = measured();
    for face in faces.iter().filter(|f| !f.raster()) {
        assert_eq!(face.at(0), face.at(-16), "{} {}", face.face, face.weight);
        assert_eq!(face.at(0) != face.at(16), !matches!(face.face.as_str(), "Lucida Console" | "Marlett"), "{}", face.face);
    }
    let segoe = faces.iter().find(|f| f.face == "Segoe UI").unwrap();
    assert_eq!((&segoe.at(0)[..4], &segoe.at(16)[..4]), (&[21, 17, 4, 5][..], &[15, 12, 3, 3][..]));
}

/// OTW's TEXTMETRIC (height, ascent, descent, internal leading) of a font
/// drawn with its bitmap faces, as GetTextMetrics answers it, at
/// DEFAULT_CHARSET as hfont1181.c asks (Terminal is Arial at ANSI_CHARSET,
/// #1394).
fn bitmap_cell(face: &str, height: i32, weight: i32) -> [i32; 4] {
    let bytes = crate::win32::gdi::textmetric_bytes(&LogFont { charset: 1, ..logfont(face, height, 0, weight) });
    let v = |i: usize| i32::from_le_bytes([bytes[4 * i], bytes[4 * i + 1], bytes[4 * i + 2], bytes[4 * i + 3]]);
    [v(0), v(1), v(2), v(3)]
}

/// A raster font without a height is the size its cell of 16 selects (the
/// System font's one size, Fixedsys' 15), which is not its em of 16 where
/// it has a larger size too. OTW's bitmap faces (`gdi::LogFont::cell_height`)
/// give 0 what they give 16, as Windows does: the 16 pixel face, Windows'
/// whole cell where Windows' face is that shape (MS Sans Serif, MS Serif,
/// System, Helv, Tms Rmn). (OTW has no 15 pixel face: its Fixedsys of 15,
/// the stock font, is 16 high, and so is its Fixedsys of 0.)
#[test]
fn a_raster_font_without_a_height_is_its_cell_of_16_as_on_windows() {
    let faces = measured();
    let mut exact = 0;
    for face in faces.iter().filter(|f| f.raster()) {
        assert_eq!(face.at(0), face.at(16), "Windows: {}", face.face);
        assert_eq!(face.at(0)[0], if face.face == "Fixedsys" { 15 } else { 16 }, "Windows: {}", face.face);
        let ours = bitmap_cell(&face.face, 0, face.weight);
        assert_eq!(ours, bitmap_cell(&face.face, 16, face.weight), "{}", face.face);
        assert_eq!(ours[0], 16, "{}", face.face);
        if face.face == "Fixedsys" {
            // (Its internal leading, the cell asked for less the face's
            // em, is 4 there and Windows' 3 here.)
            assert_eq!((&ours[..3], ours[3]), (&bitmap_cell("Fixedsys", 15, 400)[..3], face.at(0)[3]), "OTW's Fixedsys of 15 is that face too");
        }
        if matches!(face.face.as_str(), "MS Sans Serif" | "MS Serif" | "System" | "Helv" | "Tms Rmn") {
            assert_eq!(ours[..], face.at(0)[..4], "{} {}", face.face, face.weight);
            exact += 1;
        }
    }
    assert_eq!(exact, 6);
    let sans = faces.iter().find(|f| f.face == "MS Sans Serif").unwrap();
    assert_eq!((sans.at(0)[0], sans.at(-16)[0]), (16, 20));
    let lf = logfont("MS Sans Serif", 0, 0, 400);
    assert_eq!((lf.raster(), lf.cell_height()), (true, 16));
}

/// No name, a name no font has, the vector fonts and MS Shell Dlg are the
/// 16 pixel em without a height on Windows (Arial for the first two): what
/// lfHeight -16 gives. OTW draws those as TrueType (`mapping_tests`, #1252);
/// where its bitmap faces stand in for them (no TrueType font) it gives 0
/// what it gives -16 (its cell of that em, 19), not a cell of 13.
#[test]
fn a_font_without_a_height_that_is_no_raster_font_is_the_16_pixel_em() {
    let faces = measured();
    for face in faces.iter().filter(|f| ["", "No Such Font 1181", "Modern", "Roman", "Script", "MS Shell Dlg"].contains(&f.face.as_str())) {
        assert_eq!(face.at(0), face.at(-16), "Windows: {}", face.face);
        let lf = logfont(&face.face, 0, 0, face.weight);
        assert!(!lf.raster(), "{}", face.face);
        assert_eq!(lf.cell_height(), logfont(&face.face, -16, 0, face.weight).cell_height(), "{}", face.face);
        assert_eq!(bitmap_cell(&face.face, 0, face.weight), bitmap_cell(&face.face, -16, face.weight), "{}", face.face);
        assert!(face.at(0)[0] > 16, "Windows: {} is higher than a raster font's 16", face.face);
    }
    assert_eq!(logfont("", 0, 0, 400).cell_height(), 19);
}

/// OTW's fonts by their own names: no height is the font lfHeight -16
/// selects, with Windows' cell (height, ascent, descent and both
/// leadings) and average width.
#[test]
fn no_height_is_the_16_pixel_em_as_on_windows() {
    let mut checked = 0;
    for face in measured() {
        let Some(font) = ours(&face, 0, 0) else { continue };
        let em = ours(&face, -16, 0).unwrap();
        assert_eq!((font.ppem, font.metric, font.vdmx), (16.0, em.metric, em.vdmx), "{}", face.face);
        let tm = face.at(0);
        assert_eq!(cell(&font)[..], tm[..5], "{} {}", face.face, face.weight);
        assert_eq!(font.text_metrics().average_width, tm[5], "{} {}", face.face, face.weight);
        checked += 1;
    }
    if Font::realize(&State::default(), &logfont("DejaVu Sans", 0, 0, 400)).is_some_and(|f| f.face.family == "DejaVu Sans") {
        assert_eq!(checked, 13);
    }
}

/// Segoe UI without a height, Selawik standing in: the 16 pixel em and
/// its cell of 21 (17 and 4), not the cell of 16's 12 pixel em.
#[test]
fn segoe_ui_without_a_height_is_21_high() {
    let segoe = |height: i32, weight: i32| Font::realize(&State::default(), &logfont("Segoe UI", height, 0, weight)).filter(|font| font.face.family == "Selawik");
    for face in measured().iter().filter(|f| f.face.starts_with("Segoe UI")) {
        let Some(font) = segoe(0, face.weight) else { return };
        assert_eq!(font.ppem, 16.0);
        assert_eq!(cell(&font)[..], face.at(0)[..5], "{} {}", face.face, face.weight);
        assert_eq!(cell(&font), [21, 17, 4, 5, 0]);
    }
    let Some(font) = segoe(16, 400) else { return };
    assert_eq!((font.ppem, cell(&font)), (12.0, [15, 12, 3, 3, 0]), "a cell of 16 stays the 12 pixel em");
}

/// A width with no height stretches that same 16 pixel em: the cell is
/// the one without a width and the average width the one asked for.
#[test]
fn a_width_without_a_height_stretches_the_16_pixel_em() {
    for face in measured() {
        if !face.raster() {
            for (width, tm) in &face.widths {
                assert_eq!((&tm[..5], tm[5]), (&face.at(0)[..5], *width), "Windows: {} at {width}", face.face);
            }
        }
        for (width, tm) in &face.widths {
            let Some(font) = ours(&face, 0, *width) else { continue };
            assert_eq!(font.ppem, 16.0);
            assert_eq!((cell(&font)[..].to_vec(), font.text_metrics().average_width), (tm[..5].to_vec(), tm[5]), "{} at {width}", face.face);
        }
    }
}

/// The default is in device units: where two device units are a logical
/// one, TEXTMETRIC (in logical units) is that of an em of 8 (hfont1181's
/// `h0x2`: its height less its internal leading), and OTW makes the font
/// so (`gdi::LogFont::on_dc`, #1228).
#[test]
fn the_default_em_is_16_device_pixels_in_a_doubling_mode() {
    let doubling = Mode { name: "x2", map: MM_ANISOTROPIC, window: (1, 1), viewport: (2, 2), world: None };
    let (ctx, mut memory) = runner();
    for face in measured().iter().filter(|f| !f.raster()) {
        assert_eq!(face.doubled[0] - face.doubled[3], 8, "Windows: {}", face.face);
        let hdc = scaled_dc(&ctx, &mut memory, &doubling, &face.face, 0, 0, face.weight);
        assert_eq!(dc_logfont(&ctx, hdc).height, -8, "{}", face.face);
    }
    for face in measured().iter().filter(|f| f.raster() && f.face != "Fixedsys") {
        assert_eq!(face.doubled[0], 8, "Windows: {}", face.face);
        let hdc = scaled_dc(&ctx, &mut memory, &doubling, &face.face, 0, 0, face.weight);
        assert_eq!(dc_logfont(&ctx, hdc).height, 8, "{}", face.face);
    }
}

// ── No height on a scaled DC (#1228) ─────────────────────────────────────

/// `testdata/hfont1228-windows.txt`: what scripts/windows-oracle/hfont1228.c
/// printed on Windows Server 2025 (run 50866546863; Server 2022 the same,
/// line for line): TEXTMETRIC and the extent of "Hello, World" at
/// lfHeight 0, -16 and 16 and at 0 with lfWidth 10, in mapping modes and
/// world transforms, for 26 faces.
const SCALED: &str = include_str!("testdata/hfont1228-windows.txt");

const MM_TEXT: u32 = 1;
const MM_ANISOTROPIC: u32 = 8;

/// A mode of the probe: the mapping mode, the window and viewport extents
/// (MM_ANISOTROPIC) and the world transform's linear part (GM_ADVANCED).
struct Mode {
    name: &'static str,
    map: u32,
    window: (i32, i32),
    viewport: (i32, i32),
    world: Option<[f32; 4]>,
}

const fn mode(name: &'static str, map: u32, window: (i32, i32), viewport: (i32, i32), world: Option<[f32; 4]>) -> Mode {
    Mode { name, map, window, viewport, world }
}

const C30: f32 = 0.866_025_4;
/// hfont1228.c's modes, in its order.
const MODES: [Mode; 27] = [
    mode("text", MM_TEXT, (1, 1), (1, 1), None),
    mode("x2", MM_ANISOTROPIC, (1, 1), (2, 2), None),
    mode("x2y3", MM_ANISOTROPIC, (1, 1), (2, 3), None),
    mode("x3y2", MM_ANISOTROPIC, (1, 1), (3, 2), None),
    mode("x1y2", MM_ANISOTROPIC, (1, 1), (1, 2), None),
    mode("x2y1", MM_ANISOTROPIC, (1, 1), (2, 1), None),
    mode("x2yneg2", MM_ANISOTROPIC, (1, 1), (2, -2), None),
    mode("x3", MM_ANISOTROPIC, (1, 1), (3, 3), None),
    mode("d3", MM_ANISOTROPIC, (3, 3), (2, 2), None),
    mode("half", MM_ANISOTROPIC, (2, 2), (1, 1), None),
    mode("x3by2", MM_ANISOTROPIC, (2, 2), (3, 3), None),
    mode("lometric", 2, (1, 1), (1, 1), None),
    mode("himetric", 3, (1, 1), (1, 1), None),
    mode("loenglish", 4, (1, 1), (1, 1), None),
    mode("hienglish", 5, (1, 1), (1, 1), None),
    mode("twips", 6, (1, 1), (1, 1), None),
    mode("w2", MM_TEXT, (1, 1), (1, 1), Some([2.0, 0.0, 0.0, 2.0])),
    mode("w2y1", MM_TEXT, (1, 1), (1, 1), Some([2.0, 0.0, 0.0, 1.0])),
    mode("w1y3", MM_TEXT, (1, 1), (1, 1), Some([1.0, 0.0, 0.0, 3.0])),
    mode("whalf", MM_TEXT, (1, 1), (1, 1), Some([0.5, 0.0, 0.0, 0.5])),
    mode("w1.5", MM_TEXT, (1, 1), (1, 1), Some([1.5, 0.0, 0.0, 1.5])),
    mode("rot30", MM_TEXT, (1, 1), (1, 1), Some([C30, 0.5, -0.5, C30])),
    mode("rot30x2", MM_TEXT, (1, 1), (1, 1), Some([2.0 * C30, 1.0, -1.0, 2.0 * C30])),
    mode("rot90", MM_TEXT, (1, 1), (1, 1), Some([0.0, 1.0, -1.0, 0.0])),
    mode("rot90x2y3", MM_TEXT, (1, 1), (1, 1), Some([0.0, 2.0, -3.0, 0.0])),
    mode("shear", MM_TEXT, (1, 1), (1, 1), Some([1.0, 0.0, 0.5, 1.0])),
    mode("w2+x2", MM_ANISOTROPIC, (1, 1), (2, 2), Some([2.0, 0.0, 0.0, 2.0])),
];

/// A face of hfont1228's: per mode, per (height, width), TEXTMETRIC's
/// eight values then the extent's two.
struct ScaledFace {
    face: String,
    weight: i32,
    lines: Vec<(String, i32, i32, Vec<i32>)>,
}

impl ScaledFace {
    fn at(&self, mode: &str, height: i32, width: i32) -> &[i32] {
        &self.lines.iter().find(|l| l.0 == mode && l.1 == height && l.2 == width).unwrap_or_else(|| panic!("{} {mode} {height} {width}", self.face)).3
    }

    fn pitch(&self) -> i32 {
        self.at("text", 0, 0)[7]
    }
}

fn scaled_measured() -> Vec<ScaledFace> {
    let mut faces: Vec<ScaledFace> = Vec::new();
    for line in SCALED.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (face, rest) = rest.split_once("\" weight ").unwrap();
            let (weight, _) = rest.split_once(':').unwrap();
            faces.push(ScaledFace { face: face.to_string(), weight: weight.parse().unwrap(), lines: Vec::new() });
        } else if let Some((mode, rest)) = line.split_once(" h ").filter(|_| !line.starts_with("file") && !line.starts_with("dpi")) {
            let (height, rest) = rest.split_once(" w ").unwrap();
            let (width, rest) = rest.split_once(" tm ").unwrap();
            let values = numbers(&rest.replace(" ext ", " "));
            faces.last_mut().unwrap().lines.push((mode.to_string(), height.parse().unwrap(), width.parse().unwrap(), values));
        }
    }
    faces
}

/// A context on the runners' 1024 x 768 screen, whose size the metric
/// mapping modes' extents are taken from (#1454).
fn runner() -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    (ctx, Sparse::new(4))
}

/// A memory DC in `mode` with a font of this height, width, weight and
/// face selected.
#[allow(clippy::too_many_arguments)]
fn scaled_dc(ctx: &ApiContext, memory: &mut Sparse, mode: &Mode, face: &str, height: i32, width: i32, weight: i32) -> u32 {
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value;
    let hdc = call(memory, "CreateCompatibleDC", &[0]);
    call(memory, "SetMapMode", &[hdc, mode.map]);
    if mode.map == MM_ANISOTROPIC {
        call(memory, "SetWindowExtEx", &[hdc, mode.window.0 as u32, mode.window.1 as u32, 0]);
        call(memory, "SetViewportExtEx", &[hdc, mode.viewport.0 as u32, mode.viewport.1 as u32, 0]);
    }
    if let Some(world) = mode.world {
        call(memory, "SetGraphicsMode", &[hdc, 2]);
        let xform: Vec<u8> = [world[0], world[1], world[2], world[3], 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x600, &xform);
        assert_eq!(call(memory, "SetWorldTransform", &[hdc, 0x600]), 1, "{}", mode.name);
    }
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[4..8].copy_from_slice(&width.to_le_bytes());
    logfont[16..20].copy_from_slice(&weight.to_le_bytes());
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = call(memory, "CreateFontIndirectA", &[0x200]);
    call(memory, "SelectObject", &[hdc, font]);
    hdc
}

/// The LOGFONT the DC makes its font of.
fn dc_logfont(ctx: &ApiContext, hdc: u32) -> LogFont {
    let shared = ctx.shared.borrow();
    shared.gdi.dc_font(&shared.gdi.dcs[&hdc].attrs)
}

/// The em Windows made a font of: TEXTMETRIC's height less its internal
/// leading.
fn em(tm: &[i32]) -> i32 {
    tm[0] - tm[3]
}

/// No height is 16 device pixels in whole logical units, by the length of
/// a logical unit up the page: in every mode Windows' em (a TrueType or
/// vector font's) and cell (a raster font's) is the height OTW gives the
/// font there; the TrueType and vector fonts' that of -16 in MM_TEXT, the
/// raster fonts' that of 16. (Turned or sheared, a raster font is a
/// TrueType one on Windows, and Fixedsys' cell of 16 is 15 high.)
#[test]
fn no_height_on_a_scaled_dc_is_16_device_pixels_in_whole_logical_units() {
    let (ctx, mut memory) = runner();
    let faces = scaled_measured();
    assert_eq!((faces.len(), faces.iter().map(|f| f.lines.len()).sum::<usize>()), (26, 26 * MODES.len() * 4));
    let mut checked = 0;
    for face in &faces {
        let raster = face.pitch() & (TRUETYPE | VECTOR) == 0;
        for mode in &MODES {
            let lf = dc_logfont(&ctx, scaled_dc(&ctx, &mut memory, mode, &face.face, 0, 0, face.weight));
            // (Where a logical unit is a pixel high the font keeps no
            // height, which is that same 16 pixels.)
            let height = if lf.height == 0 { if raster { 16 } else { -16 } } else { lf.height };
            let tm = face.at(mode.name, 0, 0);
            if !raster {
                assert_eq!(-em(tm), height, "{} in {}", face.face, mode.name);
            } else if tm[7] & TRUETYPE == 0 && face.face != "Fixedsys" {
                assert_eq!(tm[0], height, "{} in {}", face.face, mode.name);
            } else {
                continue;
            }
            // A width given as well is the same em. (A raster font's
            // width picks its size too: Terminal's of 10 is 6 high.)
            let wide = face.at(mode.name, 0, 10);
            if raster {
                checked += 1;
                continue;
            }
            assert_eq!((wide[0], em(wide)), (tm[0], em(tm)), "Windows: {} in {}", face.face, mode.name);
            assert_eq!(dc_logfont(&ctx, scaled_dc(&ctx, &mut memory, mode, &face.face, 0, 10, face.weight)).height, lf.height);
            checked += 1;
        }
        // Explicit heights are not the default's.
        let lf = dc_logfont(&ctx, scaled_dc(&ctx, &mut memory, &MODES[1], &face.face, -16, 0, face.weight));
        assert_eq!(lf.height, -16);
    }
    assert_eq!(checked, 26 * MODES.len() - MODES.len() - 6 * 3);
    // In MM_TEXT the font keeps lfHeight 0.
    assert_eq!(dc_logfont(&ctx, scaled_dc(&ctx, &mut memory, &MODES[0], "DejaVu Sans", 0, 0, 400)).height, 0);
}

/// The modes that scale x and y alike and do not turn.
const ISOTROPIC: [&str; 14] = ["text", "x2", "x2yneg2", "x3", "d3", "half", "x3by2", "lometric", "himetric", "loenglish", "hienglish", "twips", "w2", "whalf"];

/// OTW's fonts by their own names on a scaled DC are made at the em
/// Windows makes them at (on the device where the DC does not turn,
/// #1254: the device em over the length of a logical unit up the page),
/// and where x and y scale alike their external leading and average width
/// (the design's at that em) are Windows'.
#[test]
fn ours_without_a_height_on_a_scaled_dc_have_windows_em() {
    let (ctx, mut memory) = runner();
    let mut checked = 0;
    for face in scaled_measured() {
        if !OURS.contains(&face.face.as_str()) {
            continue;
        }
        for mode in MODES.iter().filter(|m| !m.name.starts_with("rot30") && m.name != "shear") {
            let hdc = scaled_dc(&ctx, &mut memory, mode, &face.face, 0, 0, face.weight);
            let Some((font, _)) = dc_font(&ctx, hdc).filter(|(f, _)| f.face.family == face.face || f.face.win_family == face.face) else { continue };
            let tm = face.at(mode.name, 0, 0);
            let m = font.text_metrics();
            let ours = [m.height, m.ascent, m.descent, m.internal_leading, m.external_leading, m.average_width, m.max_width];
            assert_eq!((font.ppem / font.up).round(), em(tm) as f32, "{} in {}", face.face, mode.name);
            if ISOTROPIC.contains(&mode.name) {
                // From the design at the logical em on Windows too (the
                // average a unit more at times: DejaVu Sans in
                // MM_HIMETRIC 215, 214.4 at the em of 423).
                assert_eq!(ours[4], tm[4], "{} in {}: external leading", face.face, mode.name);
                assert!((ours[5] - tm[5]).abs() <= 1, "{} in {}: average width {} and {}", face.face, mode.name, ours[5], tm[5]);
            }
            checked += 1;
        }
    }
    if Font::realize(&State::default(), &logfont("DejaVu Sans", 0, 0, 400)).is_some_and(|f| f.face.family == "DejaVu Sans") {
        assert_eq!(checked, 13 * (MODES.len() - 3));
    }
}

#[test]
fn the_em_of_a_cell_outside_a_vdmx_table_is_the_one_whose_cell_fits() {
    // Segoe UI: 2724 units of cell in an em of 2048.
    let em = |height: i32| cell_em(height, 2048, 2724);
    assert_eq!([em(3), em(4), em(5), em(6), em(7), em(8), em(9)], [2, 3, 4, 4, 5, 6, 7]);
    assert_eq!([em(340), em(341), em(342), em(343), em(344), em(348), em(400)], [255, 256, 257, 258, 259, 262, 301]);
    assert_eq!((cell_em(1, 2048, 2724), cell_em(0, 2048, 2724)), (1, 1), "never under one pixel");
    // Verdana, another font with the table (Windows' side only): its cell
    // of 8, lower than its 8 pixel em's 10, is the 6 pixel em.
    let faces = measured();
    let verdana = faces.iter().find(|f| f.face == "Verdana").unwrap();
    let em = |height: i32| verdana.at(height)[0] - verdana.at(height)[3];
    assert_eq!((verdana.at(-8)[0], em(8), em(9)), (10, 6, 7));
}

/// OTW's TEXTMETRIC (seven values) and extent of "Hello, World" on a DC.
fn dc_measures(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> (Vec<i32>, Vec<i32>) {
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value;
    call(memory, "GetTextMetricsW", &[hdc, 0x1000]);
    let tm = memory.read_bytes(0x1000, 28).unwrap();
    let tm: Vec<i32> = tm.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let text: Vec<u8> = "Hello, World".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes(0x1100, &text);
    call(memory, "GetTextExtentPoint32W", &[hdc, 0x1100, 12, 0x1200]);
    let ext = memory.read_bytes(0x1200, 8).unwrap();
    (tm, vec![i32::from_le_bytes([ext[0], ext[1], ext[2], ext[3]]), i32::from_le_bytes([ext[4], ext[5], ext[6], ext[7]])])
}

/// OTW's fonts on hfont1228's scaled DCs: TEXTMETRIC and the extent of
/// "Hello, World" against Windows', at lfHeight 0, -16, 16 and 0 with a
/// width of 10, 52 lines a mode. Where the DC scales without turning the
/// font is made on the device and scaled back (#1254); before, in logical
/// units, x2 had 18 and 42 lines off, half 40 and 46, d3 34 and 51, the
/// metric modes all 52. An em under a pixel and a half on the device is
/// the 2 pixel em (`ttfont::small`, #1282; before, MM_HIMETRIC had 26 and
/// 29 lines off, MM_HIENGLISH 14 and 13, MM_TWIPS 26 and 26). Turned and
/// sheared, the font is made on the device too, with a cell of its own
/// (`ttfont::turned`, #1374; before, rot30 had 52 and 51 lines off,
/// rot30x2 50 and 50, rot90 52 and 52, rot90x2y3 41 and 47, shear 51 and
/// 52); left: some advances turned by a right angle, which Windows rounds
/// otherwise than to the pixel, and shears with a width given. One that scales x and y apart is stretched
/// on the device (#1281; before, w2y1 had 0 and 39 lines off, w1y3 12 and
/// 21). With a width given the greatest width is the design box at the
/// width's own scale (`Font::design_max_width`, #1283; before, x3by2 and
/// w1.5 had 8 TEXTMETRICs off, MM_LOENGLISH 9, MM_TEXT 1: DejaVu Sans' 56
/// for 55; rot90x2y3, whose font OTW made in logical units until #1374,
/// one more: DejaVu Sans' 55 for 56).
#[test]
fn ours_on_a_scaled_dc_are_windows_but_in_these_lines() {
    if Font::realize(&State::default(), &logfont("DejaVu Sans", 0, 0, 400)).is_none_or(|f| f.face.family != "DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = runner();
    let mut off = Vec::new();
    for mode in &MODES {
        let (mut tm_off, mut ext_off) = (0, 0);
        for face in scaled_measured().iter().filter(|f| OURS.contains(&f.face.as_str())) {
            for (h, w) in [(0, 0), (-16, 0), (16, 0), (0, 10)] {
                let hdc = scaled_dc(&ctx, &mut memory, mode, &face.face, h, w, face.weight);
                let (tm, ext) = dc_measures(&ctx, &mut memory, hdc);
                let windows = face.at(mode.name, h, w);
                tm_off += usize::from(tm[..] != windows[..7]);
                ext_off += usize::from(ext[..] != windows[8..10]);
            }
        }
        off.push((mode.name, tm_off, ext_off));
    }
    let expected = [
        ("text", 0, 2),
        ("x2", 0, 0),
        ("x2y3", 0, 0),
        ("x3y2", 0, 0),
        ("x1y2", 0, 2),
        ("x2y1", 0, 0),
        ("x2yneg2", 0, 0),
        ("x3", 0, 0),
        ("d3", 0, 1),
        ("half", 0, 0),
        ("x3by2", 0, 1),
        // (At the screen's extents since #1454; at 254, 2540, 100 and
        // 1000 to 96: (0, 4), (0, 9), (1, 1), (1, 0).)
        ("lometric", 0, 1),
        ("himetric", 0, 1),
        ("loenglish", 0, 1),
        ("hienglish", 0, 0),
        ("twips", 0, 0),
        ("w2", 0, 0),
        ("w2y1", 0, 1),
        ("w1y3", 0, 2),
        ("whalf", 0, 0),
        ("w1.5", 0, 1),
        ("rot30", 1, 3),
        ("rot30x2", 1, 1),
        ("rot90", 1, 11),
        ("rot90x2y3", 3, 10),
        ("shear", 1, 15),
        ("w2+x2", 0, 0),
    ];
    assert_eq!(off, expected);
}

/// #1432: Courier New and Times New Roman (regular, bold, italic, bold
/// italic) at ems 6..48 and cells 6..60, as GetTextMetricsW gave them on
/// Windows Server 2025 and 2022, x86 and x64 alike
/// (scripts/windows-oracle/width1377.c round `cells`, run 51143912381,
/// `testdata/cells1432-windows.txt`): HEIGHT ASCENT DESCENT INTERNAL
/// EXTERNAL AVERAGE MAX.
///
/// Windows' cell at every em from 8 is the real font's own, not the
/// design ascent and descent scaled that Liberation Mono and Liberation
/// Serif share with them (Courier New -11 is 11 and 3, the design 9 and
/// 3); at 6 and 7 it is the design one. OTW's stand-ins take Windows'
/// cells and widths by em from `measured_data_mono` and
/// `measured_data_serif` (#1432, #1443), a cell height selecting its em
/// through them (`measured::cell_records`), one lower than the 8 pixel
/// em's at most the 7 pixel em (`measured::under_first`). Every field of
/// every line is Windows' but at a cell of 6: the 5 pixel em, under the
/// table's ems (6 to 64), whose average and greatest widths are the
/// stand-ins' own.
#[test]
fn courier_new_and_times_new_roman_cells_against_windows() {
    let mut same = [0; 7];
    let (mut issue, mut off) = (Vec::new(), Vec::new());
    let (mut face, mut weight, mut italic) = (String::new(), 0, false);
    for line in include_str!("testdata/cells1432-windows.txt").lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (name, rest) = rest.split_once("\" weight ").unwrap();
            let (w, i) = rest.split_once(" italic ").unwrap();
            (face, weight, italic) = (name.to_string(), w.parse().unwrap(), i == "1");
            continue;
        }
        let (kind, rest) = line.split_once(' ').unwrap();
        let (h, tm) = rest.split_once(" tm ").unwrap();
        let h: i32 = h.parse().unwrap();
        let height = if kind == "e" { -h } else { h };
        let windows = numbers(tm);
        let lf = LogFont { italic, ..logfont(&face, height, 0, weight) };
        let m = Font::realize(&State::default(), &lf).unwrap().text_metrics();
        let ours = vec![m.height, m.ascent, m.descent, m.internal_leading, m.external_leading, m.average_width, m.max_width];
        for (n, (o, w)) in same.iter_mut().zip(ours.iter().zip(&windows)) {
            *n += usize::from(o == w);
        }
        if ours[..] != windows[..] {
            off.push(format!("{face} {weight} {italic} {height}: {ours:?} for {windows:?}"));
        }
        if (weight, italic) == (400, false) && matches!(height, -11 | -13) {
            issue.push((face.clone(), height, windows[0], ours[0]));
        }
    }
    let expected = [
        "Courier New 400 false 6: [6, 4, 2, 1, 0, 3, 6] for [6, 4, 2, 1, 0, 3, 4]",
        "Courier New 700 false 6: [6, 4, 2, 1, 0, 3, 6] for [6, 4, 2, 1, 0, 3, 4]",
        "Courier New 400 true 6: [6, 4, 2, 1, 0, 3, 7] for [6, 4, 2, 1, 0, 3, 4]",
        "Courier New 700 true 6: [6, 4, 2, 1, 0, 3, 7] for [6, 4, 2, 1, 0, 3, 5]",
        "Times New Roman 400 false 6: [6, 5, 1, 1, 0, 3, 10] for [6, 5, 1, 1, 0, 2, 13]",
        "Times New Roman 700 false 6: [6, 5, 1, 1, 0, 3, 10] for [6, 5, 1, 1, 0, 2, 13]",
        "Times New Roman 400 true 6: [6, 5, 1, 1, 0, 3, 10] for [6, 5, 1, 1, 0, 2, 9]",
        "Times New Roman 700 true 6: [6, 5, 1, 1, 0, 3, 10] for [6, 5, 1, 1, 0, 2, 10]",
    ];
    assert_eq!(off, expected);
    assert_eq!(same, [784, 784, 784, 784, 784, 780, 777], "height, ascent, descent, internal, external, average, max");
    // The issue's: Windows' tmHeight, and OTW's.
    let face = |f: &str, h, w| (f.to_string(), h, w, w);
    assert_eq!(issue, [face("Courier New", -11, 14), face("Courier New", -13, 16), face("Times New Roman", -11, 14), face("Times New Roman", -13, 15)]);
}
