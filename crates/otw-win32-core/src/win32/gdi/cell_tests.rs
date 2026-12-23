//! The OPAQUE background (the cell) ExtTextOut fills behind its text
//! (#1360): `testdata/cell1360-windows.txt` is scripts/windows-oracle/
//! cell1360.c on Windows Server 2025 (run 51061627445; Server 2022 the
//! same but for one turned line not kept), for DejaVu Sans in
//! ANTIALIASED, NONANTIALIASED (and its oblique) and CLEARTYPE quality
//! and the raster MS Sans Serif, in GM_COMPATIBLE and GM_ADVANCED under
//! scaling, mirroring, flipping and moving world transforms and mappings
//! and on a mirrored DC: "Hello", "f", " f", "f ", " ", "" and "Wf" with
//! TA_LEFT, TA_RIGHT, TA_CENTER and TA_UPDATECP, then "Hello" with lpDx,
//! SetTextCharacterExtra, ETO_OPAQUE's rectangle, ETO_CLIPPED's and
//! ETO_OPAQUE with none.
//!
//! What Windows fills (`gdi::background`, `mirror::opaque_extra`): the
//! cell, the text's advance by the font's height, widened to the glyphs'
//! black boxes where they overhang it (an italic 'f'); a column more at
//! each end in ClearType (CLEARTYPE_QUALITY, or the default quality where
//! the system smooths with ClearType, as the runners do: why round 1354's
//! cells were a pixel wider, not GM_ADVANCED), one more at the right
//! where the DC mirrors or the transform flips x or y; nothing for an
//! empty string; ETO_OPAQUE's rectangle as it is, with OPAQUE the cell
//! too. TA_UPDATECP moves the position by the text's extent, not the
//! cell's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS_1360: &str = include_str!("testdata/cell1360-windows.txt");
const WINDOWS_1407: &str = include_str!("testdata/cell1407-windows.txt");

/// cell1360.c's modes: GM_ADVANCED, the mapping mode, its window and
/// viewport extents, the world transform, a mirrored DC.
struct CellMode {
    name: &'static str,
    advanced: bool,
    map: u32,
    window: (i32, i32),
    viewport: (i32, i32),
    world: [f32; 6],
    rtl: bool,
}

const ID: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

const fn cm(name: &'static str, advanced: bool, map: u32, window: (i32, i32), viewport: (i32, i32), world: [f32; 6]) -> CellMode {
    CellMode { name, advanced, map, window, viewport, world, rtl: false }
}

const CELL_MODES: [CellMode; 23] = [
    cm("comp", false, MM_TEXT, (1, 1), (1, 1), ID),
    cm("adv", true, MM_TEXT, (1, 1), (1, 1), ID),
    cm("w2y1", true, MM_TEXT, (1, 1), (1, 1), [2.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    cm("w2y2", true, MM_TEXT, (1, 1), (1, 1), [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
    cm("w1.5y1", true, MM_TEXT, (1, 1), (1, 1), [1.5, 0.0, 0.0, 1.0, 0.0, 0.0]),
    cm("w1.25", true, MM_TEXT, (1, 1), (1, 1), [1.25, 0.0, 0.0, 1.25, 0.0, 0.0]),
    cm("wneg1y1", true, MM_TEXT, (1, 1), (1, 1), [-1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    cm("w1yneg1", true, MM_TEXT, (1, 1), (1, 1), [1.0, 0.0, 0.0, -1.0, 0.0, 0.0]),
    cm("wneg2y1", true, MM_TEXT, (1, 1), (1, 1), [-2.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    cm("w2yneg1", true, MM_TEXT, (1, 1), (1, 1), [2.0, 0.0, 0.0, -1.0, 0.0, 0.0]),
    cm("moved", true, MM_TEXT, (1, 1), (1, 1), [1.0, 0.0, 0.0, 1.0, 0.5, 0.25]),
    cm("moved3q", true, MM_TEXT, (1, 1), (1, 1), [1.0, 0.0, 0.0, 1.0, 0.75, 0.75]),
    cm("comp+x2y1", false, MM_ANISOTROPIC, (1, 1), (2, 1), ID),
    cm("adv+x2y1", true, MM_ANISOTROPIC, (1, 1), (2, 1), ID),
    cm("comp+xneg1y1", false, MM_ANISOTROPIC, (1, 1), (-1, 1), ID),
    // (MM_LOMETRIC.)
    cm("comp+lometric", false, 2, (1, 1), (1, 1), ID),
    cm("adv+lometric", true, 2, (1, 1), (1, 1), ID),
    cm("comp+x1yneg1", false, MM_ANISOTROPIC, (1, 1), (1, -1), ID),
    cm("wneg1yneg1", true, MM_TEXT, (1, 1), (1, 1), [-1.0, 0.0, 0.0, -1.0, 0.0, 0.0]),
    CellMode { name: "rtl", advanced: false, map: MM_TEXT, window: (1, 1), viewport: (1, 1), world: ID, rtl: true },
    CellMode { name: "adv+rtl", advanced: true, map: MM_TEXT, window: (1, 1), viewport: (1, 1), world: ID, rtl: true },
    // (Round 1502's.)
    cm("adv+xneg1y1", true, MM_ANISOTROPIC, (1, 1), (-1, 1), ID),
    cm("comp+xneg2y1", false, MM_ANISOTROPIC, (1, 1), (-2, 1), ID),
];

/// cell1360.c's fonts kept: face, height, italic, lfQuality.
const CELL_FONTS: [(&str, &str, i32, bool, u8); 6] = [
    ("dejavuOA", "DejaVu Sans", -16, true, 4),
    ("dejavuA", "DejaVu Sans", -16, false, 4),
    ("dejavuN", "DejaVu Sans", -16, false, 3),
    ("dejavuON", "DejaVu Sans", -16, true, 3),
    ("dejavuC", "DejaVu Sans", -16, false, 5),
    ("mssans", "MS Sans Serif", -11, false, 0),
];

/// One line: mode, font, text, alignment (or the extra case) and what it
/// measured: extent, ink box, cell box, position.
#[derive(Debug, Clone, PartialEq)]
struct CellLine {
    mode: String,
    font: String,
    text: String,
    align: String,
    /// The logical x drawn from (round 1512's lines; 0 elsewhere).
    at: i32,
    ext: Vec<i32>,
    ink: Vec<i32>,
    cell: Vec<i32>,
    pos: Vec<i32>,
}

fn box_of(words: &[&str], at: usize) -> (Vec<i32>, usize) {
    if words[at] == "-" {
        return (Vec::new(), at + 1);
    }
    (words[at..at + 4].iter().map(|v| v.parse().unwrap()).collect(), at + 4)
}

fn windows_cells() -> Vec<CellLine> {
    cells_in(WINDOWS_1360)
}

fn cells_in(kept: &str) -> Vec<CellLine> {
    let mut out = Vec::new();
    for line in kept.lines() {
        let Some((head, rest)) = line.split_once(": ext ") else { continue };
        let (mode, rest_head) = head.split_once(' ').unwrap();
        let (font, rest_head) = rest_head.split_once(' ').unwrap();
        let (text, tail) = rest_head[1..].split_once('|').unwrap();
        let mut words = tail.trim().split(' ');
        let align = words.next().unwrap();
        let from = words.nth(1).map_or(0, |at| at.parse().unwrap());
        let w: Vec<&str> = rest.split(' ').collect();
        let ext = vec![w[0].parse().unwrap(), w[1].parse().unwrap()];
        assert_eq!(w[2], "ink");
        let (ink, at) = box_of(&w, 3);
        assert_eq!(w[at], "cell");
        let (cell, at) = box_of(&w, at + 1);
        assert_eq!(w[at], "pos");
        let pos = vec![w[at + 1].parse().unwrap(), w[at + 2].parse().unwrap()];
        out.push(CellLine { mode: mode.into(), font: font.into(), text: text.replace('_', " "), align: align.into(), at: from, ext, ink, cell, pos });
    }
    out
}

/// The DC: logical origin at the frame's origin (on a mirrored DC its
/// mirror image there), green, the text blue, the background red. At
/// the probe's device x of 400: where TA_UPDATECP leaves the position
/// depends on it (`cp`).
const CELL_FRAME: Frame = Frame { width: 600, height: 100, origin: (400, 45) };
const GREEN: u32 = 0x0000_FF00;

fn cell_dc(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, mode: &CellMode) -> u32 {
    let frame = canvas.frame;
    let dc = canvas.dc(ctx, memory);
    let green: Vec<u8> = (0..frame.width * frame.height).flat_map(|_| GREEN.to_le_bytes()).collect();
    memory.write_bytes(canvas.bits, &green);
    gdi(ctx, memory, "SetGraphicsMode", &[dc, if mode.advanced { 2 } else { 1 }]);
    gdi(ctx, memory, "SetMapMode", &[dc, mode.map]);
    if mode.map == MM_ANISOTROPIC {
        gdi(ctx, memory, "SetWindowExtEx", &[dc, mode.window.0 as u32, mode.window.1 as u32, 0]);
        gdi(ctx, memory, "SetViewportExtEx", &[dc, mode.viewport.0 as u32, mode.viewport.1 as u32, 0]);
    }
    let ox = if mode.rtl {
        gdi(ctx, memory, "SetLayout", &[dc, 1]);
        frame.width - 1 - frame.origin.0
    } else {
        frame.origin.0
    };
    gdi(ctx, memory, "SetViewportOrgEx", &[dc, ox as u32, frame.origin.1 as u32, 0]);
    if mode.advanced {
        let xform: Vec<u8> = mode.world.iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x600, &xform);
        assert_eq!(gdi(ctx, memory, "SetWorldTransform", &[dc, 0x600]), 1, "{}", mode.name);
    }
    gdi(ctx, memory, "SetTextColor", &[dc, 0x00FF_0000]);
    gdi(ctx, memory, "SetBkColor", &[dc, 0x0000_00FF]);
    dc
}

fn cell_font(ctx: &ApiContext, memory: &mut Reads, dc: u32, font: &str) {
    cell_font_at(ctx, memory, dc, font, None);
}

/// `cell_font`, at a logical `height` other than its own.
fn cell_font_at(ctx: &ApiContext, memory: &mut Reads, dc: u32, font: &str, height: Option<i32>) {
    let &(_, face, own, italic, quality) = CELL_FONTS.iter().find(|f| f.0 == font).unwrap();
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.unwrap_or(own).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[20] = u8::from(italic);
    logfont[23] = 1;
    logfont[26] = quality;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[dc, font]);
}

/// The probe's box of the pixels `hit` takes, in its device coordinates.
fn cell_box(canvas: &Canvas, memory: &mut Reads, hit: impl Fn(u32) -> bool) -> Vec<i32> {
    let frame = canvas.frame;
    let w = frame.width;
    let mut b = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for (i, p) in canvas.pixels(memory).iter().enumerate() {
        if hit(p & 0xFF_FFFF) {
            let (x, y) = (i as i32 % w, i as i32 / w);
            b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
        }
    }
    if b[2] < 0 {
        return Vec::new();
    }
    let (dx, dy) = (400 - frame.origin.0, 400 - frame.origin.1);
    vec![b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy]
}

/// OTW's line for a Windows line's case.
fn ours_cell(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, windows: &CellLine) -> CellLine {
    let mode = CELL_MODES.iter().chain(&cp_tests::MORE_1388).find(|m| m.name == windows.mode).unwrap();
    // (Rounds 1502's and 1512's "eN" then L, R, C, U, UR or UC (none:
    // L): SetTextCharacterExtra(N) with TA_LEFT, TA_RIGHT, TA_CENTER, and
    // each with TA_UPDATECP, of the line's own text.)
    let extra_case = windows.align.strip_prefix('e').filter(|_| windows.align != "extra3");
    let text = if windows.align.len() > 2 && extra_case.is_none() { "Hello" } else { windows.text.as_str() };
    let (align, options, rect, dx, opaque, extra) = match windows.align.as_str() {
        _ if extra_case.is_some() => {
            let case = extra_case.unwrap();
            let how = case.trim_start_matches(['-', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9']);
            let side = if how.ends_with('R') { 2 } else if how.ends_with('C') { 6 } else { 0 };
            (side | u32::from(how.starts_with('U')), 0, None, false, true, case[..case.len() - how.len()].parse::<i32>().unwrap() as u32)
        }
        "L" => (0, 0, None, false, true, 0),
        "R" => (2, 0, None, false, true, 0),
        "C" => (6, 0, None, false, true, 0),
        "U" => (1, 0, None, false, true, 0),
        "dx" => (0, 0, None, true, true, 0),
        "dxR" => (2, 0, None, true, true, 0),
        "extra3" => (0, 0, None, false, true, 3),
        "rect" => (0, 2, Some([-3, -2, 50, 20]), false, false, 0),
        "rectbk" => (0, 2, Some([10, 5, 20, 8]), false, true, 0),
        "clip" => (0, 4, Some([10, 5, 20, 8]), false, true, 0),
        "null" => (0, 2, None, false, true, 0),
        other => panic!("{other}"),
    };
    let n = utf16(memory, WIDE_TEXT, text);
    if let Some(r) = rect {
        let bytes: Vec<u8> = r.iter().flat_map(|v: &i32| v.to_le_bytes()).collect();
        memory.write_bytes(0x980, &bytes);
    }
    let tens: Vec<u8> = (0..5).flat_map(|_| 10i32.to_le_bytes()).collect();
    memory.write_bytes(0x9C0, &tens);
    let draw = |memory: &mut Reads, canvas: &mut Canvas, bk: bool, options: u32| {
        let dc = cell_dc(ctx, memory, canvas, mode);
        cell_font(ctx, memory, dc, &windows.font);
        gdi(ctx, memory, "SetTextCharacterExtra", &[dc, extra]);
        gdi(ctx, memory, "SetTextAlign", &[dc, align]);
        gdi(ctx, memory, "SetBkMode", &[dc, if bk { 2 } else { 1 }]);
        gdi(ctx, memory, "MoveToEx", &[dc, windows.at as u32, 0, 0]);
        gdi(ctx, memory, "ExtTextOutW", &[dc, windows.at as u32, 0, options, if rect.is_some() { 0x980 } else { 0 }, WIDE_TEXT, n, if dx { 0x9C0 } else { 0 }]);
        dc
    };
    let dc = draw(memory, canvas, false, options & !2);
    let ink = cell_box(canvas, memory, |p| p != GREEN);
    gdi(ctx, memory, "GetTextExtentPoint32W", &[dc, WIDE_TEXT, n, 0xB00]);
    let ext = ints(memory, 0xB00, 2);
    let dc = draw(memory, canvas, opaque, options);
    let cell = cell_box(canvas, memory, |p| p >> 16 != 0);
    gdi(ctx, memory, "GetCurrentPositionEx", &[dc, 0xB10]);
    let pos = ints(memory, 0xB10, 2);
    CellLine { ext, ink, cell, pos, ..windows.clone() }
}

/// Why a line is left out of the check, where OTW does not draw what
/// Windows does for a reason other than its background: an issue each.
fn left_out(line: &CellLine) -> Option<u32> {
    let truetype = line.font != "mssans";
    match (line.mode.as_str(), line.align.as_str()) {
        // (ETO_CLIPPED's background is the red its text leaves inside
        // the rectangle: the glyphs' own pixels, `glyphs_differ_in_clip`.)
        (mode, "clip") if truetype => glyphs_differ_in_clip(mode, &line.font),
        ("wneg1yneg1", _) if !truetype => Some(1392),
        _ => None,
    }
}

/// Where the pixels DejaVu Sans' "Hello" covers wholly inside the clip
/// line's rectangle are not Windows' (`clip_tests`, round 1439):
/// ClearType where the world scales, flips or mirrors it (#1202; OTW
/// draws that grey; upright since #1775 by subpixels, as Windows: the
/// comp, moved and moved3q lines), and the world scales and flips
/// (#1515). ETO_CLIPPED itself cuts the text as Windows does.
fn glyphs_differ_in_clip(mode: &str, font: &str) -> Option<u32> {
    const SCALED_OR_FLIPPED: [&str; 8] = ["w2y1", "w1.5y1", "adv+x2y1", "wneg1y1", "w1yneg1", "wneg2y1", "w2yneg1", "wneg1yneg1"];
    const CLEARTYPE: [&str; 3] = ["comp", "moved", "moved3q"];
    if font == "dejavuC" && !CLEARTYPE.contains(&mode) {
        Some(1202)
    } else if SCALED_OR_FLIPPED.contains(&mode) {
        Some(1515)
    } else {
        None
    }
}

/// Where OTW draws the text as Windows does (its extent and the box of
/// its ink Windows'), the background it fills and the position it leaves
/// are Windows' in every kept line but those `left_out`; a mirrored DC's
/// oblique "f " too, its 'f' drawn at the run's end and not widened for:
/// only the logically first and last characters are (#1407, `mirror::
/// overhangs`). TA_UPDATECP's position is Windows' in every line
/// (`cp`, #1388; before it the 35 lines of each of comp+xneg1y1, w1.5y1
/// and wneg2y1 went unchecked and the 56 TrueType lines of the flipping
/// mappings were left out; MM_LOMETRIC's too since its extents are
/// Windows', #1454, #1462). TA_CENTER's run of odd length starts half of it before the point
/// rounded up, down where the DC mirrors or the transform flips (#1386,
/// `mirror::centred_left`). And how many lines that is: of the 3675 kept,
/// 3326 backgrounds are Windows' outright (3318 before #1407; 3226
/// before #1425, the pin below says; 3210 before lpDx on MM_LOMETRIC
/// was placed as Windows places it, #1391; 3044 before #1386; 3029 before
/// ETO_OPAQUE's rectangle rounded its halves up, #1389; 2690 before
/// #1396 and a mirrored DC in GM_ADVANCED
/// running the other way, #1390; 2797 before GM_COMPATIBLE's flipping
/// mappings drew TrueType text upright, #1387).
#[test]
fn the_opaque_background_is_windows_where_the_text_is() {
    let dejavu = ours("DejaVu Sans");
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let windows = windows_cells();
    assert_eq!(windows.len(), 3675);
    let (mut same_text, mut cells_same, mut wrong) = (0, 0, Vec::new());
    for line in windows.iter().filter(|l| dejavu || l.font == "mssans") {
        let ours = ours_cell(&ctx, &mut memory, &mut canvas, line);
        cells_same += usize::from(ours.cell == line.cell);
        if ours.ext != line.ext || ours.ink != line.ink {
            continue;
        }
        same_text += 1;
        if left_out(line).is_some() {
            continue;
        }
        if ours.cell != line.cell || ours.pos != line.pos {
            wrong.push(format!("{} {} |{}| {}: windows {:?} {:?}, ours {:?} {:?}", line.mode, line.font, line.text, line.align, line.cell, line.pos, ours.cell, ours.pos));
        }
    }
    if !dejavu {
        assert_eq!(wrong, Vec::<String>::new());
        return;
    }
    // (Before #1407 three: a mirrored DC's oblique "f " widened for its 'f'.)
    assert_eq!(wrong, Vec::<String>::new());
    // (1784 before #1405, when the extent of "" was the font's height,
    // not Windows' 0 by 0, and its lines were left out; (1550, 2690)
    // before #1396: taken with OTW drawing at a nonzero
    // origin, where the scale read as two device points' difference made
    // MM_LOMETRIC's and MM_LOENGLISH's fonts look stretched; and before
    // #1390; (1605, 2797) before #1387; 3029 before #1389; (2204, 3044) before #1386;
    // (2282, 3210) before #1391; (2285, 3226) before #1425, when MS Sans Serif
    // under the cell of 13 was drawn in the cell of 11; (2325, 3282)
    // before #1269, when MS Sans Serif past 25 was OTW's nearest face, not
    // Windows' strike stretched; (2345, 3310) before #1467, when MS Sans
    // Serif's extent was measured of the text's UTF-16 bytes as ANSI
    // text, "Hello" as "H\0e\0l": `WIDE_TEXT`; (2501, 3310) before #1499,
    // when MS Sans Serif's SetTextCharacterExtra on a scaled DC added its
    // logical extra as device pixels: `DeviceFont::extra_steps`; (2509,
    // 3318) before #1407, when every glyph's overhang widened the
    // background, a mirrored DC's oblique "f " for its 'f'; (2509, 3326)
    // before #1502, when GetTextExtentPoint32 added the extra where the
    // transform flips x, which takes it off: `extent_steps`, the extra3
    // lines of comp+xneg1y1 in MS Sans Serif and DejaVu Sans' four fonts
    // and of wneg2y1 in DejaVu Sans NONANTIALIASED and its oblique. MS
    // Sans Serif's other flipping modes' lines are its TrueType
    // stand-in's on Windows, #1511; (2516, 3326) before ClearType's lines
    // were drawn by subpixels, #1775, their ink Windows' now.)
    assert_eq!((same_text, cells_same), (2706, 3354));
}

/// Which glyphs' overhangs widen the background (#1407, `mirror::
/// overhangs`): `testdata/cell1407-windows.txt` is cell1360.c's round 1407
/// (run 51149647619, Windows Server 2025): "f", "ff", "fW", "Wf", "f ",
/// " f", "jf", "fj", "j", " j", "j ", "W" in DejaVu Sans upright and
/// oblique, NONANTIALIASED and ANTIALIASED, with TA_LEFT, TA_RIGHT and
/// TA_CENTER at x 0 and 1, in GM_COMPATIBLE and GM_ADVANCED, under a world
/// flip of x and a mapping of -1 by 1, and on a mirrored DC. The left edge
/// is widened for the logically first character's ink, the right for the
/// last's, where they are drawn: "jf" for both, a mirrored DC's "f " (drawn
/// " f") for neither, its " j" (drawn "j ") not for the 'j' at the left;
/// mirrored, the sides swap. Where OTW's text is Windows' (its extent and
/// ink), every background is; the rest is ink a pixel off (#1406).
#[test]
fn the_logically_first_and_last_glyphs_overhang_the_background() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    // (Drawn at x 0; the lines at 1 are kept for #1406.)
    let at_0: String = WINDOWS_1407.lines().filter(|l| !l.contains(" at 1:")).flat_map(|l| [l, "\n"]).collect();
    let lines = cells_in(&at_0);
    assert_eq!(lines.len(), 864);
    let (mut same_text, mut wrong) = (0, Vec::new());
    for line in &lines {
        let ours = ours_cell(&ctx, &mut memory, &mut canvas, line);
        if ours.ext != line.ext || ours.ink != line.ink {
            continue;
        }
        same_text += 1;
        if ours.cell != line.cell {
            wrong.push(format!("{} {} |{}| {}: windows {:?}, ours {:?}", line.mode, line.font, line.text, line.align, line.cell, ours.cell));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    // (The other 276 lines' ink differs from Windows', mirrored glyphs a
    // pixel off, #1406.)
    assert_eq!(same_text, 588);
}

/// ETO_OPAQUE's rectangle (-3, -2, 50, 20) under a fractional world
/// transform (#1389): each edge where the transform puts it, rounded to
/// the nearest pixel, halves up, as FillRect rounds (`DrawCtx::
/// rect_rounded`): under 1.5 by 1 its left, -4.5, is -4; under 1.25 its
/// top, -2.5, is -2 and its right, 62.5, 63; moved by (0.5, 0.25) its
/// left, -2.5, is -2 and its right, 50.5, 51; moved by (0.75, 0.75) its
/// top, -1.25, is -1 and its bottom, 20.75, 21. Every font, whatever its
/// text: the rectangle is what is red.
#[test]
fn eto_opaques_rectangle_rounds_its_halves_up() {
    let dejavu = ours("DejaVu Sans");
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let fractional = |l: &&CellLine| matches!(l.mode.as_str(), "w1.5y1" | "w1.25" | "moved" | "moved3q") && l.align == "rect";
    let lines: Vec<CellLine> = windows_cells().into_iter().filter(|l| fractional(&l) && (dejavu || l.font == "mssans")).collect();
    assert_eq!(lines.len(), if dejavu { 20 } else { 4 });
    for line in &lines {
        let ours = ours_cell(&ctx, &mut memory, &mut canvas, line);
        assert_eq!(ours.cell, line.cell, "{} {}", line.mode, line.font);
    }
    let cells: Vec<&[i32]> = lines.iter().filter(|l| l.font == "mssans").map(|l| l.cell.as_slice()).collect();
    assert_eq!(cells, [[396, 398, 475, 420], [396, 398, 463, 425], [398, 398, 451, 420], [398, 399, 451, 421]]);
}

/// A mapping of -1 by 1 or 1 by -1 in GM_COMPATIBLE (#1387): TrueType
/// text is drawn upright and unmirrored from the point (`mirror::
/// flips_upright`), the fitted font's, MM_TEXT's ink to the pixel, lpDx and
/// SetTextCharacterExtra rightwards; its OPAQUE background a column wider
/// at the right; ETO_OPAQUE's and ETO_CLIPPED's rectangles mapped (one at
/// logical 10..20 lies left of the text, so it clips all of it away). Each
/// line's background Windows' (TA_UPDATECP's too since #1388: 216 lines
/// checked before, 24 of them fringed), TA_CENTER's
/// run of odd length half of it before the point rounded down (#1386), and
/// its ink but ClearType's colour fringe left of an 'f' (OTW smooths in
/// grey: the ink a column right of Windows', as in MM_TEXT's lines, 12 per
/// mapping).
#[test]
fn a_flipping_mapping_in_gm_compatible_draws_text_upright() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let (mut checked, mut fringe, mut wrong) = (0, 0, Vec::new());
    let cases = windows_cells();
    let cases = cases.iter().filter(|l| matches!(l.mode.as_str(), "comp+xneg1y1" | "comp+x1yneg1") && l.font != "mssans" && left_out(l).is_none());
    for line in cases {
        let ours = ours_cell(&ctx, &mut memory, &mut canvas, line);
        checked += 1;
        let cleartype_fringe = line.font == "dejavuC" && line.text.contains('f') && ours.ink.len() == 4 && line.ink.len() == 4 && ours.ink[0] == line.ink[0] + 1 && ours.ink[1..] == line.ink[1..];
        fringe += usize::from(cleartype_fringe);
        if ours.cell != line.cell || (ours.ink != line.ink && !cleartype_fringe) {
            wrong.push(format!("{} {} |{}| {}: windows {:?} {:?}, ours {:?} {:?}", line.mode, line.font, line.text, line.align, line.ink, line.cell, ours.ink, ours.cell));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    // (272 before #1439 took the six ETO_CLIPPED lines but ClearType's in.)
    assert_eq!((checked, fringe), (278, 32));
}

/// A mirrored DC in GM_ADVANCED (#1390): its TrueType text runs from the
/// point the other way than GM_COMPATIBLE's (TA_LEFT to the right on the
/// device), unfitted (DejaVu Sans' "Hello" 40 long), its glyphs mirror
/// images, TA_UPDATECP's position moved to the logical left; its extent,
/// background and position Windows' (TA_CENTER's odd run too, #1386) in
/// every TrueType line but ClearType's ETO_CLIPPED one (#1202), the empty string's
/// extent (#1405) and these: the oblique 'f', mirrored, a column left of
/// Windows' (#1406, as under a world flip of x), its background with it.
/// ("f " is not widened for its 'f', not the last character, #1407: four
/// lines more before.)
/// (MS Sans Serif is drawn by a TrueType stand-in there, as under world
/// flips.)
#[test]
fn a_mirrored_dc_in_gm_advanced_runs_the_other_way() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let (mut checked, mut wrong) = (0, Vec::new());
    let cases = windows_cells();
    let cases = cases.iter().filter(|l| l.mode == "adv+rtl" && l.font != "mssans" && left_out(l).is_none());
    for line in cases {
        let ours = ours_cell(&ctx, &mut memory, &mut canvas, line);
        checked += 1;
        if (&ours.ext, &ours.cell, &ours.pos) != (&line.ext, &line.cell, &line.pos) {
            wrong.push(format!("{} |{}| {}: windows {:?} {:?} {:?}, ours {:?} {:?} {:?}", line.font, line.text, line.align, line.ext, line.cell, line.pos, ours.ext, ours.cell, ours.pos));
        }
    }
    assert_eq!(
        wrong,
        [
            "dejavuON |f| L: windows [6, 19] [399, 400, 407, 419] [0, 0], ours [6, 19] [398, 400, 407, 419] [0, 0]",
            "dejavuON |f| R: windows [6, 19] [393, 400, 401, 419] [0, 0], ours [6, 19] [392, 400, 401, 419] [0, 0]",
            "dejavuON |f| C: windows [6, 19] [396, 400, 404, 419] [0, 0], ours [6, 19] [395, 400, 404, 419] [0, 0]",
            "dejavuON |f| U: windows [6, 19] [399, 400, 407, 419] [-6, 0], ours [6, 19] [398, 400, 407, 419] [-6, 0]",
            "dejavuON |Wf| L: windows [22, 19] [399, 400, 423, 419] [0, 0], ours [22, 19] [398, 400, 423, 419] [0, 0]",
            "dejavuON |Wf| R: windows [22, 19] [377, 400, 401, 419] [0, 0], ours [22, 19] [376, 400, 401, 419] [0, 0]",
            "dejavuON |Wf| C: windows [22, 19] [388, 400, 412, 419] [0, 0], ours [22, 19] [387, 400, 412, 419] [0, 0]",
            "dejavuON |Wf| U: windows [22, 19] [399, 400, 423, 419] [-22, 0], ours [22, 19] [398, 400, 423, 419] [-22, 0]",
        ]
    );
    // (98 before #1405 took the lines of "" in and #1386 the odd TA_CENTER
    // ones; 136 before #1439 took the three ETO_CLIPPED ones in.)
    assert_eq!(checked, 139);
}

/// lpDx where a logical unit is not a whole pixel (#1391), with these
/// helpers.
#[path = "cell_dx_tests.rs"]
mod dx_mappings;

/// Where TA_UPDATECP leaves the position (#1388, #1438).
#[path = "cp_tests.rs"]
mod cp_tests;

/// SetTextCharacterExtra where the transform flips (#1502).
#[path = "cell_extra_tests.rs"]
mod extra_tests;

/// ETO_CLIPPED's text, cut in device pixels (#1439).
#[path = "cell_clip_tests.rs"]
mod clip_tests;
