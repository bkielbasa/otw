//! TrueType text where GM_ADVANCED flips it (#1354):
//! `testdata/hfont1354-windows.txt` is hfont1254.c's round 1354 on Windows
//! Server 2025 (run 51026935224; Server 2022 the same, line for line): the
//! lines of round 1281 for DejaVu Sans and Liberation Sans in twelve more
//! modes that flip x or y or undo a flip (`MODES_1354`), then for DejaVu
//! Sans at no height and -16 in those and round 1281's flipping modes the
//! picture of "Hello" drawn at the logical origin, the box of its cell
//! drawn OPAQUE and the box of its ink with TA_BASELINE.
//!
//! Windows draws flipped text as it would be upright, mirrored about the
//! point it is drawn at, from a font never fitted to the grid
//! (`ttfont::device_flip`, `ttfont::device_stretched`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use std::collections::BTreeMap;

const WINDOWS_1354: &str = include_str!("testdata/hfont1354-windows.txt");

const MM_ISOTROPIC: u32 = 7;

/// Round 1354's measured modes, in its order (GM_ADVANCED in all).
const MODES_1354: [Mode; 12] = [
    mode("w1yneg1", MM_TEXT, (1, 1), (1, 1), Some((1.0, -1.0))),
    mode("wneg1y1", MM_TEXT, (1, 1), (1, 1), Some((-1.0, 1.0))),
    mode("wneg2y2", MM_TEXT, (1, 1), (1, 1), Some((-2.0, 2.0))),
    mode("adv+x1yneg1", MM_ANISOTROPIC, (1, 1), (1, -1), Some((1.0, 1.0))),
    mode("w2yneg2+x1yneg1", MM_ANISOTROPIC, (1, 1), (1, -1), Some((2.0, -2.0))),
    mode("lometric+w1yneg1", 2, (1, 1), (1, 1), Some((1.0, -1.0))),
    mode("lometric+wneg1y1", 2, (1, 1), (1, 1), Some((-1.0, 1.0))),
    mode("adv+loenglish", 4, (1, 1), (1, 1), Some((1.0, 1.0))),
    mode("adv+x96yneg96by254", MM_ANISOTROPIC, (254, 254), (96, -96), Some((1.0, 1.0))),
    mode("adv+iso2neg2", MM_ISOTROPIC, (1, 1), (2, -2), Some((1.0, 1.0))),
    mode("adv+xneg2y2", MM_ANISOTROPIC, (1, 1), (-2, 2), Some((1.0, 1.0))),
    mode("adv+win1neg1x2", MM_ANISOTROPIC, (1, -1), (2, 2), Some((1.0, 1.0))),
];

fn mode_named(name: &str) -> &'static Mode {
    MODES_1354.iter().chain(&MODES_1281).find(|m| m.name == name).unwrap()
}

/// A picture: each pixel drawn (in the probe's device coordinates) and its
/// darkness, 255 less its green.
type Picture = BTreeMap<(i32, i32), u8>;

/// Windows' pictures, cells and baseline boxes by mode and height.
fn windows_pictures() -> BTreeMap<(String, i32), (Picture, Vec<i32>, Vec<i32>)> {
    let mut out: BTreeMap<(String, i32), (Picture, Vec<i32>, Vec<i32>)> = BTreeMap::new();
    for line in WINDOWS_1354.lines() {
        let (head, rest) = line.split_once(" h ").unwrap_or(("", ""));
        let (what, mode) = head.split_once(' ').unwrap_or(("", ""));
        if !matches!(what, "pic" | "cell" | "base") {
            continue;
        }
        let (height, rest) = rest.split_once(' ').unwrap();
        let entry = out.entry((mode.to_string(), height.parse().unwrap())).or_default();
        match what {
            "pic" => {
                let rows = rest.split_once(':').unwrap().1;
                for row in rows.split_whitespace() {
                    let mut parts = row.split(':');
                    let (y, x, hexes): (i32, i32, &str) = (parts.next().unwrap().parse().unwrap(), parts.next().unwrap().parse().unwrap(), parts.next().unwrap());
                    for i in 0..hexes.len() / 2 {
                        let v = u8::from_str_radix(&hexes[i * 2..i * 2 + 2], 16).unwrap();
                        if v != 0 {
                            entry.0.insert((x + i as i32, y), v);
                        }
                    }
                }
            }
            "cell" => entry.1 = rest.split_whitespace().map(|v| v.parse().unwrap()).collect(),
            _ => entry.2 = rest.split_whitespace().map(|v| v.parse().unwrap()).collect(),
        }
    }
    out
}

/// OTW's picture of "Hello" in DejaVu Sans at `height` drawn at the
/// logical origin in a mode: transparent at the top left, with an OPAQUE
/// red background, or at the baseline.
fn picture(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, mode: &Mode, height: i32, opaque: bool, baseline: bool) -> Picture {
    let frame = canvas.frame;
    let w = frame.width;
    let dc = canvas.dc(ctx, memory);
    set_mode(ctx, memory, dc, mode);
    gdi(ctx, memory, "SetViewportOrgEx", &[dc, frame.origin.0 as u32, frame.origin.1 as u32, 0]);
    select_font(ctx, memory, dc, "DejaVu Sans", 400, height, 0);
    gdi(ctx, memory, "SetBkMode", &[dc, if opaque { 2 } else { 1 }]);
    gdi(ctx, memory, "SetBkColor", &[dc, 0x0000_00FF]);
    if baseline {
        gdi(ctx, memory, "SetTextAlign", &[dc, 24]);
    }
    let n = utf16(memory, 0x900, "Hello");
    assert_eq!(gdi(ctx, memory, "TextOutW", &[dc, 0, 0, 0x900, n]), 1);
    let pixels = canvas.pixels(memory);
    let mut out = Picture::new();
    for (i, p) in pixels.iter().enumerate() {
        if p & 0xFF_FFFF != 0xFF_FFFF {
            let (x, y) = (i as i32 % w + 400 - frame.origin.0, i as i32 / w + 400 - frame.origin.1);
            out.insert((x, y), 255 - ((p >> 8) & 0xFF) as u8);
        }
    }
    out
}

fn bounds(picture: &Picture) -> Vec<i32> {
    if picture.is_empty() {
        return Vec::new();
    }
    let xs = picture.keys().map(|k| k.0);
    let ys = picture.keys().map(|k| k.1);
    vec![xs.clone().min().unwrap(), ys.clone().min().unwrap(), xs.max().unwrap() + 1, ys.max().unwrap() + 1]
}

/// A picture mirrored about device (400, 400): across, up, or both.
fn mirrored(picture: &Picture, x: bool, y: bool) -> Picture {
    picture.iter().map(|(&(px, py), &v)| ((if x { 799 - px } else { px }, if y { 799 - py } else { py }), v)).collect()
}

/// How many pixels of two pictures are not the same (drawn in one only,
/// or as dark in neither).
fn unlike(a: &Picture, b: &Picture) -> usize {
    a.iter().filter(|(k, v)| b.get(k) != Some(v)).count() + b.keys().filter(|k| !a.contains_key(k)).count()
}

/// Round 1354's lines (of 42 a mode) where OTW is not Windows, by field
/// as `a_stretched_truetype_font_is_windows_but_in_these_lines`. Flipped,
/// a font is measured as upright and stretched (`ttfont::device_stretched`:
/// the design widths at the em asked for on the device), GetGlyphOutline
/// mirrored; the rest is as far from Windows as the upright modes are.
/// Left: the smallest ems (Liberation Sans at -7 in MM_LOMETRIC, 2.65
/// pixels: Windows' "Hello, World" is 15 pixels, the design's 14), no
/// height in MM_LOMETRIC, which Windows makes 12 points in whole logical
/// units (42, the em of 15.87, where OTW has 16 pixels), GetTextExtentEx-
/// Point's extents in MM_LOMETRIC (as upright), and MM_LOENGLISH and
/// MM_LOMETRIC upright in GM_ADVANCED, whose advances from about 14 pixels
/// up are the design's at the em unrounded (MM_LOENGLISH's -16, the em of
/// 15.36; MM_LOMETRIC's -37, 13.98), below it fitted at the em rounded,
/// where OTW fits them all (#1359). (Before #1282 took the internal
/// leading from the em's 16.16 scale, MM_LOMETRIC flipped and its scale
/// had a TEXTMETRIC off.)
#[test]
fn a_flipping_truetype_font_is_windows_but_in_these_lines() {
    if !ours("DejaVu Sans") {
        return;
    }
    let expected: [(&str, [usize; 9]); 12] = [
        // (#1775: the ink's differing pixels, the last count, fell in
        // every line drawn upright in the default quality, ClearType now
        // as on the runner.)
        ("w1yneg1", [0, 2, 2, 2, 2, 27, 19, 9, 39]),
        ("wneg1y1", [0, 2, 2, 2, 2, 27, 19, 9, 39]),
        ("wneg2y2", [0, 0, 0, 1, 0, 18, 20, 2, 41]),
        ("adv+x1yneg1", [0, 2, 2, 2, 2, 27, 19, 9, 39]),
        ("w2yneg2+x1yneg1", [0, 0, 0, 1, 0, 21, 18, 2, 6]),
        // (MM_LOMETRIC and MM_LOENGLISH at the screen's extents, 2709 by
        // 2032 tenths and 1067 by 800 hundredths to 1024 by 768, since
        // #1454; at 254 and 100 to 96: [0, 0, 16, 2, 0, 14, 8, 5, 28] and
        // adv+loenglish [0, 6, 6, 9, ...].)
        ("lometric+w1yneg1", [0, 0, 0, 0, 0, 14, 8, 5, 28]),
        ("lometric+wneg1y1", [0, 0, 0, 0, 0, 14, 8, 5, 28]),
        // (40 before #1396: taken with OTW drawing at a nonzero origin,
        // where the scale read as two device points' difference made the
        // font look stretched.)
        ("adv+loenglish", [0, 6, 6, 6, 6, 33, 26, 5, 10]),
        ("adv+x96yneg96by254", [0, 0, 0, 0, 0, 14, 9, 4, 28]),
        ("adv+iso2neg2", [0, 0, 0, 1, 0, 18, 20, 2, 41]),
        ("adv+xneg2y2", [0, 0, 0, 1, 0, 18, 20, 2, 41]),
        ("adv+win1neg1x2", [0, 0, 0, 1, 0, 18, 20, 2, 41]),
    ];
    assert_eq!(differences_in(WINDOWS_1354, &MODES_1354, &FRAME_1281), expected);
}

/// Which way Windows draws each mode, read from GetGlyphOutline's 'W' at
/// -16 (upright its box's top is above the baseline, mirrored it advances
/// to the left), is `ttfont::device_flip`'s: the world transform and an
/// isotropic or anisotropic mapping (its window or its viewport) each flip,
/// two flips none; MM_LOMETRIC and MM_LOENGLISH's y up does not.
#[test]
fn the_flips_are_windows() {
    let (ctx, mut memory) = setup();
    let mut lines = measured_in(WINDOWS_1281);
    lines.extend(measured_in(WINDOWS_1354));
    let mut seen = 0;
    for line in lines.iter().filter(|l| l.face == "DejaVu Sans" && l.height == -16 && l.width == 0) {
        let gm = line.field("gm");
        let windows = (gm[4] < 0, gm[3] == 0);
        let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        set_mode(&ctx, &mut memory, hdc, mode_named(&line.mode));
        let flip = ttfont::device_flip(&ctx.shared.borrow().gdi.dcs[&hdc].attrs);
        assert_eq!(flip, windows, "{}", line.mode);
        seen += usize::from(windows != (false, false));
    }
    assert_eq!(seen, 14);
}

/// Flipped, the font is never fitted to the grid: DejaVu Sans with no
/// height under a world transform of 2 by -2 is the design widths at 16
/// pixels halved, 49 long where 2 by 2 has 47 (and 2 by -2 on a mapping of
/// 1 by -1, two flips, 47 again); -16 under 1 by -1 the design's 97, not
/// MM_TEXT's 94; -12 under MM_LOMETRIC with y flipped the design at the
/// em of 4.54 pixels, unrounded (69, where 5 pixels would give 74).
#[test]
fn a_flipped_font_is_not_fitted() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut lines = measured_in(WINDOWS_1281);
    lines.extend(measured_in(WINDOWS_1354));
    let extent = |memory: &mut Reads, mode: &str, height: i32| {
        let hdc = gdi(&ctx, memory, "CreateCompatibleDC", &[0]);
        set_mode(&ctx, memory, hdc, mode_named(mode));
        select_font(&ctx, memory, hdc, "DejaVu Sans", 400, height, 0);
        measure(&ctx, memory, hdc)[1][0]
    };
    for (mode, height, ext) in [("w2yneg2", 0, 49), ("adv+iso2neg2", 0, 49), ("wneg2y2", 0, 49), ("w2yneg2+x1yneg1", 0, 47), ("w1yneg1", -16, 97), ("lometric+w1yneg1", -12, 69)] {
        assert_eq!(windows_line(&lines, "DejaVu Sans", mode, height, 0).field("ext")[0], ext, "Windows: {mode} {height}");
        assert_eq!(extent(&mut memory, mode, height), ext, "{mode} {height}");
    }
}

/// GetGlyphOutline answers the upright glyph mirrored where the text is
/// flipped, its logical measures the upright font's: on Windows, and in
/// OTW, (2, -1)'s and (-2, 1)'s 'W' is (2, 1)'s mirrored at every size,
/// their TEXTMETRIC, extents and ABC widths (2, 1)'s.
#[test]
fn a_flipped_glyph_is_the_upright_one_mirrored() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let lines = measured_in(WINDOWS_1281);
    let mirror = |gm: &[i32], x: bool, y: bool| vec![gm[0], gm[1], if x { -(gm[2] + gm[0]) } else { gm[2] }, if y { gm[1] - gm[3] } else { gm[3] }, if x { -gm[4] } else { gm[4] }, gm[5]];
    for face in ["DejaVu Sans", "Liberation Sans"] {
        for upright in lines.iter().filter(|l| l.face == face && l.mode == "w2y1") {
            let ours_upright = {
                let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
                set_mode(&ctx, &mut memory, hdc, mode_named("w2y1"));
                select_font(&ctx, &mut memory, hdc, face, 400, upright.height, upright.width);
                measure(&ctx, &mut memory, hdc)
            };
            for (mode, x, y) in [("w2yneg1", false, true), ("wneg2y1", true, false)] {
                let windows = lines.iter().find(|l| l.face == face && l.mode == mode && l.height == upright.height && l.width == upright.width).unwrap();
                let what = format!("{face} {mode} h {} w {}", upright.height, upright.width);
                assert_eq!(windows.field("gm"), mirror(upright.field("gm"), x, y), "Windows: {what}");
                for field in ["tm", "ext", "abc"] {
                    assert_eq!(windows.field(field), upright.field(field), "Windows: {what} {field}");
                }
                let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
                set_mode(&ctx, &mut memory, hdc, mode_named(mode));
                select_font(&ctx, &mut memory, hdc, face, 400, upright.height, upright.width);
                let got = measure(&ctx, &mut memory, hdc);
                assert_eq!(got[6], mirror(&ours_upright[6], x, y), "{what}");
                assert_eq!((&got[0], &got[1], &got[5]), (&ours_upright[0], &ours_upright[1], &ours_upright[5]), "{what}");
            }
        }
    }
}

/// Flipped text is the upright text mirrored about where it is drawn, to
/// the pixel, on Windows (but one pixel of 370 under (2, -1)) and in OTW:
/// (2, 1)'s "Hello" mirrored up is (2, -1)'s, across (-2, 1)'s; 2 by -2's
/// on the world transform, an anisotropic and an isotropic mapping and a
/// flipped window alike, across and up (-2, 2)'s and the mapping of -2 by
/// 2's; 1 by -1's across and up (-1, 1)'s. MM_LOMETRIC's y flipped by the
/// world transform draws 1 by -1's picture at no height.
#[test]
fn flipped_text_is_the_upright_text_mirrored() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &FRAME_1281);
    let windows = windows_pictures();
    let pairs = [
        ("w2y1", "w2yneg1", false, true),
        ("w2y1", "wneg2y1", true, false),
        ("w2yneg2", "adv+x2yneg2", false, false),
        ("w2yneg2", "adv+iso2neg2", false, false),
        ("w2yneg2", "adv+win1neg1x2", false, false),
        ("w2yneg2", "wneg2y2", true, true),
        ("w2yneg2", "adv+xneg2y2", true, true),
        ("w1yneg1", "wneg1y1", true, true),
        ("w1yneg1", "adv+x1yneg1", false, false),
    ];
    for height in [0, -16] {
        for (from, to, x, y) in pairs {
            let what = format!("{from} to {to} h {height}");
            let windows_unlike = unlike(&mirrored(&windows[&(from.to_string(), height)].0, x, y), &windows[&(to.to_string(), height)].0);
            assert_eq!(windows_unlike, usize::from(to == "w2yneg1"), "Windows: {what}");
            let a = picture(&ctx, &mut memory, &mut canvas, mode_named(from), height, false, false);
            let b = picture(&ctx, &mut memory, &mut canvas, mode_named(to), height, false, false);
            assert!(!a.is_empty(), "{what}");
            assert_eq!(unlike(&mirrored(&a, x, y), &b), 0, "{what}");
        }
    }
    assert_eq!(unlike(&windows[&("w1yneg1".to_string(), 0)].0, &windows[&("lometric+w1yneg1".to_string(), 0)].0), 0);
}

/// Where OTW draws flipped text against Windows' pictures: per pictured
/// mode at no height and -16, whether the boxes of the ink, the OPAQUE
/// cell and the ink at TA_BASELINE are Windows', and how many pixels of
/// the ink differ. The ink lies where Windows' does, above the origin
/// upside down, left of it mirrored (its edges, as upright, by a pixel and
/// the smoothing OTW does not do as Windows: #1281); Windows' OPAQUE cell
/// is a pixel wider at each end than the text because the runner smooths
/// its default quality with ClearType, where OTW's default is grayscale
/// (cell1360.c: ANTIALIASED_QUALITY's is the text's; flipped, both are one
/// wider at the right: `cell_tests`, #1360).
#[test]
fn flipped_text_lies_where_windows_draws_it() {
    if !ours("DejaVu Sans") {
        return;
    }
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &FRAME_1281);
    let windows = windows_pictures();
    let mut got = Vec::new();
    for ((mode, height), (pic, cell, base)) in &windows {
        let m = mode_named(mode);
        let ink = picture(&ctx, &mut memory, &mut canvas, m, *height, false, false);
        let opaque = picture(&ctx, &mut memory, &mut canvas, m, *height, true, false);
        let at_base = picture(&ctx, &mut memory, &mut canvas, m, *height, false, true);
        got.push((mode.as_str(), *height, bounds(&ink) == bounds(pic), bounds(&opaque) == *cell, bounds(&at_base) == *base, unlike(&ink, pic)));
    }
    let expected: [(&str, i32, bool, bool, bool, usize); 36] = [
        ("adv+iso2neg2", -16, false, false, false, 358),
        ("adv+iso2neg2", 0, false, false, false, 216),
        // MM_LOENGLISH and MM_LOMETRIC in GM_ADVANCED: before #1396 these
        // four were taken with OTW drawing at a nonzero origin, where the
        // scale read as two device points' difference made the font look
        // stretched (-16: 214 and (true, false, true, 63); 0: (false,
        // false, false, 263) and (false, false, false, 273)). The two -16
        // lines that got worse are #1359's behaviour (advances from about
        // 14 pixels up are the design's at the em, unrounded), which the
        // accidental stretched flag stood in for. Since the default
        // quality is ClearType (#1775) the upright GM_ADVANCED lines' ink
        // differs less (MM_LOENGLISH and MM_LOMETRIC at no height 149,
        // not 183) and MM_LOMETRIC's box at -16 is Windows'; w2yneg2+
        // x1yneg1's at -16 is a pixel off where its baseline's ink is
        // Windows' now (202 pixels differ, not 246).
        ("adv+loenglish", -16, false, false, false, 230),
        ("adv+loenglish", 0, true, false, true, 149),
        ("adv+lometric", -16, true, false, true, 41),
        ("adv+lometric", 0, true, false, true, 149),
        ("adv+win1neg1x2", -16, false, false, false, 358),
        ("adv+win1neg1x2", 0, false, false, false, 216),
        ("adv+x1yneg1", -16, false, false, false, 216),
        ("adv+x1yneg1", 0, false, false, false, 216),
        ("adv+x2yneg2", -16, false, false, false, 358),
        ("adv+x2yneg2", 0, false, false, false, 216),
        ("adv+x96yneg96by254", -16, true, false, true, 63),
        ("adv+x96yneg96by254", 0, false, false, false, 216),
        ("adv+xneg2y2", -16, false, false, false, 358),
        ("adv+xneg2y2", 0, false, false, false, 216),
        ("lometric+w1yneg1", -16, true, false, true, 63),
        ("lometric+w1yneg1", 0, false, false, false, 216),
        ("lometric+wneg1y1", -16, true, false, true, 63),
        ("lometric+wneg1y1", 0, false, false, false, 216),
        ("w1yneg1", -16, false, false, false, 216),
        ("w1yneg1", 0, false, false, false, 216),
        ("w2y1", -16, false, false, false, 214),
        ("w2y1", 0, false, false, false, 214),
        ("w2yneg1", -16, false, false, false, 214),
        ("w2yneg1", 0, false, false, false, 214),
        ("w2yneg2", -16, false, false, false, 358),
        ("w2yneg2", 0, false, false, false, 216),
        ("w2yneg2+x1yneg1", -16, false, false, true, 202),
        ("w2yneg2+x1yneg1", 0, true, false, true, 149),
        ("wneg1y1", -16, false, false, false, 216),
        ("wneg1y1", 0, false, false, false, 216),
        ("wneg2y1", -16, false, false, false, 214),
        ("wneg2y1", 0, false, false, false, 214),
        ("wneg2y2", -16, false, false, false, 358),
        ("wneg2y2", 0, false, false, false, 216),
    ];
    assert_eq!(got, expected);
}

/// GlyphMetrics mirrored: the box stays, its corner and the advance turn
/// about the glyph's origin, the outline and the pixels with them.
#[test]
fn glyph_metrics_mirror_about_the_origin() {
    let levels = crate::win32::ttscan::Levels { left: 1, top: 3, width: 3, height: 2, full: 16, levels: vec![1, 2, 3, 4, 5, 6] };
    let metrics = ttfont::GlyphMetrics { black: (3, 2), origin: (1, 3), increment: (5, 0), empty: false, contours: vec![vec![(1.0, 3.0, true), (4.0, 1.0, false)]], levels: Some(levels.clone()) };
    let x = metrics.clone().mirrored(true, false);
    assert_eq!((x.black, x.origin, x.increment), ((3, 2), (-4, 3), (-5, 0)));
    assert_eq!(x.contours, vec![vec![(-1.0, 3.0, true), (-4.0, 1.0, false)]]);
    let l = x.levels.unwrap();
    assert_eq!((l.left, l.top, l.levels), (-4, 3, vec![3, 2, 1, 6, 5, 4]));
    let y = metrics.mirrored(false, true);
    assert_eq!((y.origin, y.increment), ((1, -1), (5, 0)));
    let l = y.levels.unwrap();
    assert_eq!((l.left, l.top, l.levels.clone()), (1, -1, vec![4, 5, 6, 1, 2, 3]));
    // Each pixel the one mirrored about the baseline's edge.
    let up: Vec<(i32, i32, u8)> = levels.pixels().map(|(px, py, v)| (px, -py - 1, v)).collect();
    let mut down: Vec<(i32, i32, u8)> = l.pixels().collect();
    down.sort_by_key(|p| p.2);
    assert_eq!(up, down);
}
