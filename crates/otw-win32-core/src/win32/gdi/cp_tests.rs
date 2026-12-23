//! Where TA_UPDATECP leaves the current position after ExtTextOut
//! (`gdi::cp`, #1388, #1438), replayed through GDI's own calls:
//!
//! - `testdata/cp1388-windows.txt`: scripts/windows-oracle/cell1360.c's
//!   TA_UPDATECP lines with TA_LEFT ("U"), TA_RIGHT ("UR") and TA_CENTER
//!   ("UC") from logical x 0 and 1 (run 51061627445, the kept fonts and
//!   every mode but the turned ones), then its round 1388 ("1388 ...",
//!   run 51147705071): "Hello" with lpDx, ETO_PDY's pairs and as
//!   ExtTextOutA, from 0, 1 and 7, two more mappings of 3 by 2. Windows
//!   Server 2025's; 2022's the same, line for line.
//! - `testdata/cp1438-windows.txt`: usp1289.c's rounds 1393b and 1393c
//!   (runs 51133510349 and 51135185449): ExtTextOutW of one character of
//!   MS Sans Serif at no height with lpDx N on anisotropic mappings, by
//!   start, viewport and window origin.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS_1388: &str = include_str!("testdata/cp1388-windows.txt");
const WINDOWS_1438: &str = include_str!("testdata/cp1438-windows.txt");

/// The probe's DC: 900 wide (a mirrored DC's width), the logical origin
/// at device (400, 400); one row, the text drawn off it.
const CP_FRAME: Frame = Frame { width: 900, height: 1, origin: (400, 400) };

/// Round 1388's two more modes.
pub(super) const MORE_1388: [CellMode; 2] = [
    cm("comp+x15y1", false, MM_ANISOTROPIC, (2, 1), (3, 1), ID),
    cm("adv+x15y15", true, MM_ANISOTROPIC, (2, 2), (3, 3), ID),
];

/// A line: mode, font, case, alignment, start, Windows' position.
struct CpLine<'a> {
    mode: &'a str,
    font: &'a str,
    case: &'a str,
    align: &'a str,
    at: i32,
    pos: (i32, i32),
    /// GetTextExtentPoint32's, where the line has it (cell1360's).
    ext: Option<i32>,
}

fn cp_lines() -> Vec<CpLine<'static>> {
    WINDOWS_1388
        .lines()
        .map(|line| {
            let (head, tail) = line.split_once(": ").unwrap();
            let pos: Vec<i32> = tail.rsplit(' ').take(2).map(|v| v.parse().unwrap()).collect();
            let ext = tail.strip_prefix("ext ").map(|t| t.split(' ').next().unwrap().parse().unwrap());
            let words: Vec<&str> = head.split(' ').collect();
            let (mode, font, case, align, at) = match words[0] {
                "1388" => (words[1], words[2], words[3], words[4], words[6]),
                _ => (words[0], words[1], words[2], words[3], words[5]),
            };
            CpLine { mode, font, case, align, at: at.parse().unwrap(), pos: (pos[1], pos[0]), ext }
        })
        .collect()
}

/// OTW's position after a line's call, and the extent of its text.
fn ours_cp(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, line: &CpLine) -> ((i32, i32), i32) {
    let mode = CELL_MODES.iter().chain(&MORE_1388).find(|m| m.name == line.mode).unwrap();
    let dc = cell_dc(ctx, memory, canvas, mode);
    cell_font(ctx, memory, dc, line.font);
    let align = match line.align {
        "U" => 1,
        "UR" => 3,
        "UC" => 7,
        other => panic!("{other}"),
    };
    gdi(ctx, memory, "SetTextAlign", &[dc, align]);
    gdi(ctx, memory, "SetBkMode", &[dc, 1]);
    gdi(ctx, memory, "MoveToEx", &[dc, line.at as u32, 0, 0]);
    let dx: &[i32] = match line.case {
        "dx7" => &[7, 7, 7, 7, 7],
        "dx35" | "adx35" => &[3, 5, 3, 5, 3],
        "pdy" => &[7, 2, 7, -3, 7, 0, 7, 5, 7, 1],
        _ => &[],
    };
    let bytes: Vec<u8> = dx.iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(0x9C0, &bytes);
    let dx_va = if dx.is_empty() { 0 } else { 0x9C0 };
    let (name, text, options) = match line.case {
        "a" | "adx35" => {
            memory.write_bytes(0x900, b"Hello");
            ("ExtTextOutA", 0x900, 0)
        }
        "dx7" | "dx35" | "pdy" => ("ExtTextOutW", WIDE_TEXT, if line.case == "pdy" { crate::win32::ttfont::ETO_PDY } else { 0 }),
        _ => ("ExtTextOutW", WIDE_TEXT, 0),
    };
    // (A cell1360 line's case is its text, spaces as '_'.)
    let text_of = line.case.trim_matches('|').replace('_', " ");
    let n = if name == "ExtTextOutW" {
        utf16(memory, WIDE_TEXT, if line.case.starts_with("dx") || line.case == "pdy" { "Hello" } else { &text_of })
    } else {
        5
    };
    gdi(ctx, memory, name, &[dc, line.at as u32, 0, options, 0, text, n, dx_va]);
    gdi(ctx, memory, "GetCurrentPositionEx", &[dc, 0xB10]);
    let pos = ints(memory, 0xB10, 2);
    let extent = if name == "ExtTextOutW" { "GetTextExtentPoint32W" } else { "GetTextExtentPoint32A" };
    gdi(ctx, memory, extent, &[dc, text, n, 0xB20]);
    ((pos[0], pos[1]), ints(memory, 0xB20, 1)[0])
}

/// TA_UPDATECP leaves the position where Windows does in every kept line:
/// the start taken to the device exactly, moved there by the run's
/// device advance (lpDx's scaled), floored and taken back. "f" on a
/// mapping of -1 by 1 moves it to -3 (OTW had +3); a space in
/// GM_ADVANCED on a mirrored DC to -5; " f" under a world scale of 1.5
/// to 10 (16 device pixels; OTW had 11), "Wf" under -2 to 21 (43, OTW
/// 22) and TA_RIGHT's to -22; TA_CENTER from 1 at 1.5 to 0; ETO_PDY's
/// rises up by their sum (-5), on a flipping DC with the run (+5 with
/// TA_RIGHT, 0 with TA_CENTER); an empty string not at all; MM_LOMETRIC
/// at Windows' extents of 2709 by 1024 (`mapping`, #1454: from 7
/// TA_CENTER's position is 5, where 254 by 96 made it 6, #1462). Of the
/// 6480 kept lines 6372 are checked, all Windows'; 108 are left out where
/// OTW's text is not Windows' width (MS Sans Serif under world transforms
/// and on adv+rtl, #1392).
#[test]
fn ta_updatecp_leaves_the_position_where_windows_does() {
    let dejavu = ours("DejaVu Sans");
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CP_FRAME);
    let lines = cp_lines();
    assert_eq!(lines.len(), 4410 + 2070);
    // Windows' extent of "Hello" per mode and font, for ExtTextOutA's.
    let hello = |mode: &str, font: &str| lines.iter().find(|l| l.mode == mode && l.font == font && l.case == "|Hello|").and_then(|l| l.ext);
    let (mut checked, mut other_width, mut wrong) = (0, 0, Vec::new());
    for line in lines.iter().filter(|l| dejavu || l.font == "mssans") {
        let (ours, ext) = ours_cp(&ctx, &mut memory, &mut canvas, line);
        let windows_ext = if line.case == "a" { hello(line.mode, line.font) } else { line.ext };
        // (Where OTW's text is not Windows' width: MS Sans Serif under a
        // world transform, which Windows draws in a TrueType stand-in,
        // #1392.)
        if windows_ext.is_some_and(|w| w != ext) {
            other_width += 1;
            continue;
        }
        checked += 1;
        if ours != line.pos {
            wrong.push(format!("{} {} {} {} at {}: windows {:?}, ours {:?}", line.mode, line.font, line.case, line.align, line.at, line.pos, ours));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    if dejavu {
        // ((5637, 243) before #1454 gave MM_LOMETRIC Windows' extents and
        // its 600 lines were left out, #1462; (6225, 255) before a raster
        // font was Windows' strike stretched, #1269; (6258, 222) before
        // #1467, when the extent of an ExtTextOutW line in MS Sans Serif
        // was measured of its UTF-16 bytes as ANSI text: `WIDE_TEXT`.)
        assert_eq!((checked, other_width), (6372, 108));
    }
}

/// usp1289.c's rounds 1393b and 1393c through ExtTextOutW itself: the
/// end E (start plus lpDx N) floored to its device pixel and taken back
/// through the 32-bit scale, all 35 852 values of thirteen scales, seven
/// viewport origins and three window origins Windows' (at viewport origin
/// 400 3/2 keeps only even ends, 49 is 48; 4/3 loses a unit where E is
/// two past a multiple of three; 4/7 ends 4 at 4).
#[test]
fn ta_updatecp_on_an_anisotropic_dc_ends_where_windows_does() {
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CP_FRAME);
    let extents = |mode: &str| match mode {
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
    };
    let n = utf16(&mut memory, 0x900, "H");
    let mut checked = 0;
    for line in WINDOWS_1438.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        let ((window, viewport), vorg, worg) = match t[0] {
            "g" => (extents(t[1]), 400, 0),
            _ => (extents(t[1]), t[3].parse().unwrap(), t[5].parse().unwrap()),
        };
        // g MODE start S opts 0 cp C1..C200 (lpDx 1 to 200 from S);
        // o MODE vorg V worg W cp C-20..C80 (lpDx -20 to 80 from 0).
        let (start, dxs): (i32, Vec<i32>) = match t[0] {
            "g" => (t[3].parse().unwrap(), (1..=200).collect()),
            _ => (0, (-20..=80).collect()),
        };
        let dc = canvas.dc(&ctx, &mut memory);
        gdi(&ctx, &mut memory, "SetMapMode", &[dc, MM_ANISOTROPIC]);
        gdi(&ctx, &mut memory, "SetWindowExtEx", &[dc, window.0 as u32, window.1 as u32, 0]);
        gdi(&ctx, &mut memory, "SetViewportExtEx", &[dc, viewport.0 as u32, viewport.1 as u32, 0]);
        gdi(&ctx, &mut memory, "SetViewportOrgEx", &[dc, vorg as u32, 400, 0]);
        gdi(&ctx, &mut memory, "SetWindowOrgEx", &[dc, worg as u32, 0, 0]);
        let mut logfont = vec![0u8; 60];
        logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
        logfont[28..41].copy_from_slice(b"MS Sans Serif");
        memory.write_bytes(0x200, &logfont);
        let font = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, font]);
        gdi(&ctx, &mut memory, "SetTextAlign", &[dc, 1]);
        gdi(&ctx, &mut memory, "SetBkMode", &[dc, 1]);
        let want: Vec<i32> = t[7..].iter().map(|v| v.parse().unwrap()).collect();
        let got: Vec<i32> = dxs
            .iter()
            .map(|&dx| {
                memory.write_bytes(0x9C0, &dx.to_le_bytes());
                gdi(&ctx, &mut memory, "MoveToEx", &[dc, start as u32, 0, 0]);
                gdi(&ctx, &mut memory, "ExtTextOutW", &[dc, 0, 0, 0, 0, 0x900, n, 0x9C0]);
                gdi(&ctx, &mut memory, "GetCurrentPositionEx", &[dc, 0xB10]);
                ints(&mut memory, 0xB10, 1)[0]
            })
            .collect();
        assert_eq!(got, want, "{}", &line[..40.min(line.len())]);
        checked += want.len();
    }
    assert_eq!(checked, 13 * 4 * 200 + 12 * 7 * 3 * 101);
}

/// The rule alone (`cp::after_text`): a world scale of 1.5 from 0 with
/// 16 device pixels ends at 10 (416 / 1.5 is 277, the origin's 400 / 1.5
/// 267); a world move of 0.75 is a whole pixel first; a turned DC has
/// no answer.
#[test]
fn the_position_is_the_device_end_taken_back() {
    let world = |w: [f32; 6]| DcAttrs { advanced: true, world: w, viewport_org: (400, 400), text_align: 1, ..Default::default() };
    let w15 = world([1.5, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert_eq!(cp::after_text(&w15, cp::Along::Device(16), 0), Some((10, 0)));
    assert_eq!(cp::after_text(&DcAttrs { pos: (1, 0), text_align: 7, ..w15.clone() }, cp::Along::Device(16), 0), Some((0, 0)));
    // (-2: "f", 11 pixels to the left, 5.5 back, 5; TA_RIGHT -6.)
    let wneg2 = world([-2.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert_eq!(cp::after_text(&wneg2, cp::Along::Device(11), 0), Some((5, 0)));
    assert_eq!(cp::after_text(&DcAttrs { text_align: 3, ..wneg2 }, cp::Along::Device(11), 0), Some((-6, 0)));
    let moved = world([1.0, 0.0, 0.0, 1.0, 0.75, 0.75]);
    assert_eq!(cp::after_text(&moved, cp::Along::Logical(19), 5), Some((19, -5)));
    assert_eq!(cp::after_text(&world([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]), cp::Along::Device(16), 0), None);
    // An anisotropic 3/2 from 400: 49 units end at 48.
    let a15 = DcAttrs { map_mode: MM_ANISOTROPIC, window_ext: (2, 2), viewport_ext: (3, 3), viewport_org: (400, 400), ..Default::default() };
    assert_eq!(cp::updated_cp_x(&a15, 49), Some(48));
    // lpDx's sum scaled exactly, not in sixteenths (`dx_places`'): at 2/3
    // from 1 (device 400.67) lpDx 2 (1.33) ends at 402, so 3; 21/16 would
    // end at 401.98, so 1 (usp1289's 1393b).
    let d3 = DcAttrs { map_mode: MM_ANISOTROPIC, window_ext: (3, 3), viewport_ext: (2, 2), viewport_org: (400, 400), pos: (1, 0), text_align: 1, ..Default::default() };
    assert_eq!(cp::after_text(&d3, cp::Along::Logical(2), 0), Some((3, 0)));
}
