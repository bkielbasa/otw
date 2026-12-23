//! ETO_CLIPPED's text (#1439): `testdata/cell1439-windows.txt` is
//! scripts/windows-oracle/cell1360.c round 1439 on Windows Server 2025
//! x64 (run 51236938003; Server 2022 and x86 the same): the main round's
//! "clip" line, "Hello" at (0, 0) clipped to (10, 5, 20, 8), in DejaVu
//! Sans NONANTIALIASED, its oblique, ANTIALIASED and CLEARTYPE under 14
//! modes, the pixels about the rectangle drawn TRANSPARENT without it
//! (`T`) and OPAQUE with it (`OC`).
//!
//! What Windows does: it clips in device pixels after drawing. Every
//! pixel inside the rectangle's device box is the unclipped text's (with
//! OPAQUE, the background the cell fills there), every pixel outside it
//! the page's: no glyph coverage is cut at the edge. So where the
//! main round's clip lines differ (17 of the 92 whose text is Windows'),
//! the text inside the box differs, not the clip: ClearType drawn as
//! grayscale (#1202), the glyphs' pixels under a world scale or flip
//! (#1515).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS_1439: &str = include_str!("testdata/cell1439-windows.txt");

/// One case of round 1439: its mode, font, and the probe's rows of
/// pixels of each draw (`T`, `OC`) from (x, y).
struct ClipCase {
    mode: String,
    font: String,
    rows: Vec<(String, i32, i32, Vec<u32>)>,
}

fn clip_cases() -> Vec<ClipCase> {
    let mut out: Vec<ClipCase> = Vec::new();
    for line in WINDOWS_1439.lines() {
        let w: Vec<&str> = line.split(' ').collect();
        if w[3] == "box" {
            out.push(ClipCase { mode: w[1].into(), font: w[2].into(), rows: Vec::new() });
            continue;
        }
        let case = out.last_mut().unwrap();
        assert_eq!((case.mode.as_str(), case.font.as_str(), w[4], w[6]), (w[1], w[2], "y", "from"));
        let pixels = w[8..].iter().map(|v| u32::from_str_radix(v, 16).unwrap()).collect();
        case.rows.push((w[3].into(), w[7].trim_end_matches(':').parse().unwrap(), w[5].parse().unwrap(), pixels));
    }
    out
}

/// OTW's pixels (the probe's device coordinates) of "Hello" drawn in a
/// case's mode and font, OPAQUE or not, with ExtTextOut's `options` and
/// `rect`.
fn drawn(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, case: &ClipCase, opaque: bool, rect: Option<[i32; 4]>) -> impl Fn(i32, i32) -> u32 {
    let mode = CELL_MODES.iter().find(|m| m.name == case.mode).unwrap();
    let dc = cell_dc(ctx, memory, canvas, mode);
    cell_font(ctx, memory, dc, &case.font);
    gdi(ctx, memory, "SetBkMode", &[dc, if opaque { 2 } else { 1 }]);
    let n = utf16(memory, WIDE_TEXT, "Hello");
    if let Some(r) = rect {
        let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x980, &bytes);
    }
    let options = if rect.is_some() { 4 } else { 0 };
    gdi(ctx, memory, "ExtTextOutW", &[dc, 0, 0, options, if rect.is_some() { 0x980 } else { 0 }, WIDE_TEXT, n, 0]);
    let (width, height, origin) = (canvas.frame.width, canvas.frame.height, canvas.frame.origin);
    let pixels = canvas.pixels(memory);
    let (dx, dy) = (400 - origin.0, 400 - origin.1);
    move |x, y| {
        let (cx, cy) = (x - dx, y - dy);
        assert!((0..width).contains(&cx) && (0..height).contains(&cy), "({x}, {y})");
        pixels[(cy * width + cx) as usize] & 0xFF_FFFF
    }
}

/// The box of a draw's pixels not the page's, from the probe's rows.
fn kept_box(case: &ClipCase, draw: &str) -> Option<[i32; 4]> {
    let mut b = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for (_, x0, y, pixels) in case.rows.iter().filter(|r| r.0 == draw) {
        for (i, &p) in pixels.iter().enumerate() {
            if p != GREEN {
                let x = x0 + i as i32;
                b = [b[0].min(x), b[1].min(*y), b[2].max(x + 1), b[3].max(y + 1)];
            }
        }
    }
    (b[0] < b[2]).then_some(b)
}

const CLIP: [i32; 4] = [10, 5, 20, 8];

/// Windows' clipped text is its unclipped text cut in device pixels:
/// inside the rectangle's device box (OPAQUE fills it whole) each pixel
/// is the unclipped draw's, outside it the page's, in all 56 cases (in
/// ClearType too, each subpixel's coverage kept); OTW clips the same way,
/// to the same box. Which pixels the text covers wholly there is
/// Windows' in 18: unscaled and unflipped, but in ClearType, which OTW
/// draws as grayscale (#1202); under the world scales and flips it is
/// the glyphs' pixels that differ (#1515, `left_out`'s clip lines).
#[test]
fn eto_clipped_cuts_the_drawn_text_in_device_pixels() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let cases = clip_cases();
    assert_eq!(cases.len(), 56);
    let (mut windows_cut, mut covered_same, mut differ) = (0, 0, Vec::new());
    for case in &cases {
        let what = format!("{} {}", case.mode, case.font);
        let b = kept_box(case, "OC").unwrap();
        // Windows: inside the box OPAQUE's pixels are the unclipped
        // TRANSPARENT text's on the background, outside it the page.
        let unclipped: Vec<_> = case.rows.iter().filter(|r| r.0 == "T").collect();
        let mut cut = true;
        for (_, x0, y, pixels) in case.rows.iter().filter(|r| r.0 == "OC") {
            let (_, _, _, t) = unclipped.iter().find(|r| r.2 == *y).unwrap();
            for (i, &p) in pixels.iter().enumerate() {
                let x = x0 + i as i32;
                let inside = (b[0]..b[2]).contains(&x) && (b[1]..b[3]).contains(y);
                // (Blue on green and on red: its blue the text's coverage
                // of the blue subpixel on both, the green left on the
                // page the coverage of red left on the background, but
                // in ClearType, where each subpixel has its own.)
                let same_blue = p & 0xFF == t[i] & 0xFF;
                let same_red = case.font == "dejavuC" || p >> 16 == (t[i] >> 8) & 0xFF;
                cut &= if inside { same_blue && same_red } else { p == GREEN };
            }
        }
        windows_cut += usize::from(cut);
        let t = drawn(&ctx, &mut memory, &mut canvas, case, false, None);
        let tc = drawn(&ctx, &mut memory, &mut canvas, case, false, Some(CLIP));
        let o = drawn(&ctx, &mut memory, &mut canvas, case, true, None);
        let oc = drawn(&ctx, &mut memory, &mut canvas, case, true, Some(CLIP));
        for (_, x0, y, pixels) in case.rows.iter().filter(|r| r.0 == "OC") {
            for x in *x0..x0 + pixels.len() as i32 {
                let inside = (b[0]..b[2]).contains(&x) && (b[1]..b[3]).contains(y);
                if inside {
                    assert_eq!((tc(x, *y), oc(x, *y)), (t(x, *y), o(x, *y)), "{what} ({x}, {y})");
                } else {
                    assert_eq!((tc(x, *y), oc(x, *y)), (GREEN, GREEN), "{what} ({x}, {y})");
                }
            }
        }
        // The pixels the text covers whole (no red left), Windows' and
        // OTW's: the main round's clip line's cell box is what they leave.
        let whole = case.rows.iter().filter(|r| r.0 == "OC").flat_map(|(_, x0, y, pixels)| pixels.iter().enumerate().map(move |(i, &p)| (x0 + i as i32, *y, p)));
        if whole.clone().all(|(x, y, p)| (p >> 16 == 0) == (oc(x, y) >> 16 == 0)) {
            covered_same += 1;
        } else {
            differ.push(what);
        }
    }
    assert_eq!(windows_cut, 56);
    let expected: Vec<String> = cases.iter().filter(|c| glyphs_differ_in_clip(&c.mode, &c.font).is_some()).map(|c| format!("{} {}", c.mode, c.font)).collect();
    assert_eq!(differ, expected);
    // (18 before ClearType's upright lines were drawn by subpixels, #1775.)
    assert_eq!(covered_same, 21);
}

/// ETO_CLIPPED to a rectangle holding the whole text draws what no
/// rectangle does, pixel for pixel, TRANSPARENT and OPAQUE.
#[test]
fn a_clip_holding_the_text_changes_no_pixel() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let mut checked = 0;
    for case in clip_cases() {
        for opaque in [false, true] {
            let whole = drawn(&ctx, &mut memory, &mut canvas, &case, opaque, None);
            let clipped = drawn(&ctx, &mut memory, &mut canvas, &case, opaque, Some([-40, -40, 80, 40]));
            for y in 400 - CELL_FRAME.origin.1..400 - CELL_FRAME.origin.1 + CELL_FRAME.height {
                for x in 0..CELL_FRAME.width {
                    assert_eq!(clipped(x, y), whole(x, y), "{} {} ({x}, {y})", case.mode, case.font);
                }
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 112);
}
