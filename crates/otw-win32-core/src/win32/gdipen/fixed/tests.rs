//! The widener against what Windows measured (#1032): the outlines
//! GetPath shows of WidenPath, in sixteenths, and the pixels a wide pen
//! draws (scripts/windows-oracle/caps1032.c, rounds `caps1032` line,
//! `caps1032b` join and fan, `caps1081` nib, `caps1103` side and turn
//! and `caps1104` line and pen; Windows Server 2025 and 2022 alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::collections::{BTreeMap, BTreeSet};

const LINES: &str = include_str!("../../testdata/caps1032-line-windows.txt");
const JOINS: &str = include_str!("../../testdata/caps1032b-join-windows.txt");
const FAN: &str = include_str!("../../testdata/caps1032b-fan-windows.txt");
const NIB: &str = include_str!("../../testdata/caps1081-nib-windows.txt");
const WORLD: &str = include_str!("../../testdata/caps1081-world-windows.txt");
const LINE1104: &str = include_str!("../../testdata/caps1104-line-windows.txt");
const PEN1104: &str = include_str!("../../testdata/caps1104-pen-windows.txt");

fn pt(s: &str) -> P16 {
    let (x, y) = s.split_once(',').unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

/// `count p p p | p p` after a label: the figures.
fn figures(s: &str) -> Vec<Vec<P16>> {
    s.split('|').map(|f| f.split_whitespace().filter(|t| t.contains(',')).map(pt).collect()).collect()
}

fn pixels(spans: &[(i32, i32, i32)]) -> BTreeSet<(i32, i32)> {
    spans.iter().flat_map(|&(y, a, b)| (a..b).map(move |x| (x, y))).collect()
}

/// The pen a probe names: `pen` (CreatePen) and `round` caps and joins
/// round, `flat` and `square` with the default mitre (they are single
/// lines), and the join probe's ExtCreatePen pens.
fn pen(kind: &str, size: (i32, i32)) -> Pen {
    let (cap, join) = match kind {
        "pen" | "round" | "roundr" => (Cap::Round, Join::Round),
        "roundm" => (Cap::Round, Join::Miter),
        "roundb" => (Cap::Round, Join::Bevel),
        "squarej" => (Cap::Square, Join::Round),
        "flat" | "miter" => (Cap::Flat, Join::Miter),
        "square" => (Cap::Square, Join::Miter),
        "bevel" => (Cap::Flat, Join::Bevel),
        "roundj" => (Cap::Flat, Join::Round),
        other => panic!("pen {other}"),
    };
    Pen { size, radius: (8 * size.0, 8 * size.1), unit: (1.0, 1.0), turn: (1.0, 0.0), skew: None, cap, join, miter: 10.0 }
}

struct Line {
    name: String,
    pen: Pen,
    points: Vec<P16>,
    pixels: BTreeSet<(i32, i32)>,
    outline: Option<Vec<P16>>,
}

/// `line MAPPING PEN WIDTH NAME X0,Y0 X1,Y1`, its grid and its outline.
fn lines() -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut left = 0;
    for l in LINES.lines() {
        if let Some(rest) = l.strip_prefix("line ") {
            let f: Vec<&str> = rest.split_whitespace().collect();
            let (sx, sy) = match f[0] {
                "text" => (1, 1),
                "x2y2" => (2, 2),
                "x2y3" => (2, 3),
                "x3y2" => (3, 2),
                other => panic!("mapping {other}"),
            };
            let w: i32 = f[2].parse().unwrap();
            let points = f[4..6].iter().map(|s| pt(s)).map(|(x, y)| (16 * sx * x, 16 * sy * y)).collect();
            out.push(Line { name: rest.to_string(), pen: pen(f[1], (w * sx, w * sy)), points, pixels: BTreeSet::new(), outline: None });
        } else if let Some(b) = l.strip_prefix("  box ") {
            left = b.split_whitespace().next().unwrap().parse().unwrap();
        } else if let Some(o) = l.strip_prefix("  outline16 ") {
            out.last_mut().unwrap().outline = Some(figures(o).remove(0));
        } else if let Some((y, row)) = l.trim_start().split_once(' ') {
            if l.starts_with("   ") && row.chars().all(|c| c == '#' || c == '.') {
                let y: i32 = y.parse().unwrap();
                let line = out.last_mut().unwrap();
                for (i, c) in row.chars().enumerate() {
                    if c == '#' {
                        line.pixels.insert((left + i as i32, y));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn all_measured_wide_lines_are_windows_outline_and_pixels() {
    let lines = lines();
    assert_eq!(lines.len(), 241);
    let mut wrong = Vec::new();
    for line in &lines {
        let figs = outline(line.pen, &line.points, false).unwrap();
        // The canvas starts at 0 (one line runs off its left edge).
        let drawn: BTreeSet<(i32, i32)> = pixels(&fill(&figs)).into_iter().filter(|p| p.0 >= 0 && p.1 >= 0).collect();
        let outline_ok = line.outline.as_ref().is_none_or(|o| *o == figs[0]);
        if !outline_ok || drawn != line.pixels {
            wrong.push(line.name.clone());
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ: {wrong:#?}", wrong.len(), lines.len());
}

#[test]
fn windows_own_outlines_fill_to_its_pixels() {
    // The fill rule alone, on the outlines Windows gave.
    for line in lines() {
        if let Some(o) = &line.outline {
            assert_eq!(pixels(&fill(&[o.clone()])), line.pixels, "{}", line.name);
        }
    }
}

#[test]
fn polyline_corners_are_windows_outline() {
    // Every corner of the join round, each pen and figure: the outline
    // to the sixteenth.
    let mut n = 0;
    let mut lines = JOINS.lines();
    while let (Some(head), Some(o)) = (lines.next(), lines.next()) {
        let f: Vec<&str> = head.split_whitespace().collect();
        let w: i32 = f[2].parse().unwrap();
        let pts: Vec<P16> = f[3..].iter().map(|s| pt(s)).map(|(x, y)| (16 * x, 16 * y)).collect();
        let windows = figures(o.trim_start().strip_prefix("outline16 ").unwrap());
        assert_eq!(outline(pen(f[1], (w, w)), &pts, f[0] != "join").unwrap(), windows, "{head}");
        n += 1;
    }
    assert_eq!(n, 470);
}

#[test]
fn caps_in_every_direction_are_windows() {
    let mut n = 0;
    for l in FAN.lines() {
        let (head, o) = l.split_once(" :").unwrap();
        let f: Vec<&str> = head.split_whitespace().collect();
        let w: i32 = f[3].parse().unwrap();
        let (dx, dy) = pt(f[4]);
        let pts = [(1600, 1600), (1600 + 16 * dx, 1600 + 16 * dy)];
        let mine = outline(pen(f[2], (w, w)), &pts, false).unwrap();
        assert_eq!(mine, figures(o), "{head}");
        n += 1;
    }
    assert!(n > 1500, "{n}");
}

/// The nibs measured in the `caps1032b` rounds for 7 to 40 pixels (the
/// half from +x round through -y), which the flattened ellipse makes.
const MEASURED_NIBS: [&[(i16, i16)]; 34] = [
    &[(56, 0), (40, -39), (0, -56), (-40, -39)],
    &[(64, 0), (46, -45), (0, -64), (-45, -45)],
    &[(72, 0), (51, -51), (0, -72), (-51, -51)],
    &[(80, 0), (57, -56), (0, -80), (-57, -56)],
    &[(88, 0), (62, -62), (0, -88), (-62, -62)],
    &[(96, 0), (68, -68), (38, -88), (0, -96), (-38, -88), (-68, -68)],
    &[(104, 0), (96, -40), (74, -73), (41, -96), (0, -104), (-41, -96), (-74, -73), (-96, -40)],
    &[(112, 0), (103, -43), (79, -79), (44, -103), (0, -112), (-44, -103), (-79, -79), (-103, -43)],
    &[(120, 0), (111, -47), (85, -85), (47, -111), (0, -120), (-47, -111), (-85, -85), (-111, -47)],
    &[(128, 0), (118, -50), (91, -90), (50, -118), (0, -128), (-50, -118), (-91, -90), (-118, -50)],
    &[(136, 0), (125, -53), (97, -96), (53, -125), (0, -136), (-53, -125), (-96, -96), (-125, -53)],
    &[(144, 0), (133, -56), (102, -102), (56, -133), (0, -144), (-56, -133), (-102, -102), (-133, -56)],
    &[(152, 0), (140, -59), (108, -107), (59, -140), (0, -152), (-59, -140), (-107, -107), (-140, -59)],
    &[(160, 0), (148, -62), (113, -113), (63, -147), (0, -160), (-63, -147), (-113, -113), (-148, -62)],
    &[(168, 0), (155, -65), (119, -118), (65, -155), (0, -168), (-65, -155), (-119, -118), (-155, -65)],
    &[(176, 0), (162, -68), (125, -124), (69, -162), (0, -176), (-69, -162), (-125, -124), (-162, -68)],
    &[(184, 0), (170, -71), (130, -130), (72, -169), (0, -184), (-72, -169), (-130, -130), (-170, -71)],
    &[(192, 0), (177, -75), (136, -136), (75, -177), (0, -192), (-75, -177), (-136, -136), (-177, -75)],
    &[(200, 0), (184, -78), (142, -141), (78, -184), (0, -200), (-78, -184), (-142, -141), (-184, -78)],
    &[(208, 0), (192, -81), (147, -147), (81, -192), (0, -208), (-81, -192), (-147, -147), (-192, -81)],
    &[(216, 0), (199, -84), (153, -153), (84, -199), (0, -216), (-84, -199), (-153, -153), (-199, -84)],
    &[(224, 0), (206, -87), (159, -158), (87, -206), (0, -224), (-87, -206), (-158, -158), (-206, -87)],
    &[(232, 0), (214, -90), (164, -164), (91, -214), (0, -232), (-91, -214), (-164, -164), (-214, -90)],
    &[(240, 0), (221, -93), (170, -169), (94, -221), (0, -240), (-94, -221), (-170, -169), (-221, -93)],
    &[(248, 0), (229, -96), (175, -175), (97, -228), (0, -248), (-97, -228), (-175, -175), (-229, -96)],
    &[(256, 0), (236, -99), (181, -181), (100, -236), (0, -256), (-100, -236), (-181, -181), (-236, -99)],
    &[(264, 0), (243, -102), (187, -186), (103, -243), (0, -264), (-103, -243), (-187, -186), (-243, -102)],
    &[(272, 0), (251, -106), (193, -192), (106, -251), (0, -272), (-106, -251), (-193, -192), (-251, -106)],
    &[(280, 0), (258, -109), (198, -198), (109, -258), (0, -280), (-109, -258), (-198, -198), (-258, -109)],
    &[(288, 0), (266, -112), (204, -204), (113, -265), (0, -288), (-112, -265), (-204, -204), (-265, -112)],
    &[(296, 0), (273, -115), (210, -209), (115, -273), (0, -296), (-115, -273), (-209, -209), (-273, -115)],
    &[(304, 0), (280, -118), (215, -215), (118, -280), (0, -304), (-118, -280), (-215, -215), (-280, -118)],
    &[(312, 0), (288, -121), (221, -220), (122, -287), (0, -312), (-122, -287), (-221, -220), (-288, -121)],
    &[(320, 0), (295, -124), (226, -226), (125, -295), (0, -320), (-125, -295), (-226, -226), (-295, -124)],
];

#[test]
fn nibs_from_seven_pixels_are_the_flattened_ellipse() {
    for (k, half) in MEASURED_NIBS.iter().enumerate() {
        let w = k as i32 + 7;
        let mut want: Vec<P16> = half.iter().map(|&(x, y)| (x as i32, y as i32)).collect();
        want.extend(half.iter().map(|&(x, y)| (-(x as i32), -(y as i32))));
        want.sort();
        let mut got = nib((w, w), (8 * w, 8 * w));
        got.sort();
        assert_eq!(got, want, "{w}");
    }
}

#[test]
fn nibs_are_symmetric_and_round_up_from_a_diamond() {
    assert_eq!(nib((1, 1), (8, 8)), [(0, -8), (8, 0), (0, 8), (-8, 0)]);
    for w in 1..=48 {
        let n = nib((w, w), (8 * w, 8 * w));
        assert!(n.iter().all(|&p| n.contains(&neg(p))), "{w}");
        assert!(n.iter().all(|&(x, y)| x.abs() <= 8 * w && y.abs() <= 8 * w), "{w}");
    }
}

/// The caps1081-nib cases: `nib1081 KIND ARGS DIR` and its outline.
fn nib_cases() -> Vec<(Vec<&'static str>, Vec<Vec<P16>>)> {
    let mut out = Vec::new();
    let mut lines = NIB.lines().peekable();
    while let Some(head) = lines.next() {
        let f: Vec<&str> = head.split_whitespace().collect();
        if f[1] == "flat" {
            lines.next();
            lines.next();
            continue;
        }
        let o = lines.next().unwrap();
        out.push((f, figures(o.trim_start().strip_prefix("outline16 ").unwrap())));
    }
    out
}

/// The pen and line of a caps1081-nib case: `w W` a CreatePen of W
/// pixels from (100, 100) 40 pixels on; `r R` and `e RX RY` a pen of 16
/// under a world scale of R/128 (radii of R sixteenths) from there to
/// the logical point nearest 40 pixels on, its end rounded to a
/// sixteenth; `flatcap R` the same with flat caps.
fn nib_case(f: &[&str]) -> (Pen, [P16; 2]) {
    let down = f[f.len() - 1] == "down";
    let (radius, end, cap) = match f[1] {
        "w" => {
            let w: i32 = f[2].parse().unwrap();
            ((8 * w, 8 * w), 640, Cap::Round)
        }
        kind => {
            let (rx, ry): (i32, i32) = if kind == "e" { (f[2].parse().unwrap(), f[3].parse().unwrap()) } else { (f[2].parse().unwrap(), f[2].parse().unwrap()) };
            let r = if down { ry } else { rx };
            let logical = (40.0 / (r as f64 / 128.0)) as i32;
            let end = ((logical * r) as f64 / 8.0 + 0.5).floor() as i32;
            ((rx, ry), end, if kind == "flatcap" { Cap::Flat } else { Cap::Round })
        }
    };
    let size = ((radius.0 + 4) / 8, (radius.1 + 4) / 8);
    let pen = Pen { size, radius, unit: (1.0, 1.0), turn: (1.0, 0.0), skew: None, cap, join: Join::Round, miter: 10.0 };
    (pen, [(1600, 1600), if down { (1600, 1600 + end) } else { (1600 + end, 1600) }])
}

#[test]
fn round_caps_of_any_radius_are_windows() {
    // Widths 41 to 300, radii of 40 to 330 sixteenths (5 to 41.25
    // pixels wide) and ten ellipses, each a line right and one down: the
    // nib up to six pixels the table's, from seven the flattened
    // ellipse; a cap's vertices pulled only round a pixel corner.
    let mut n = 0;
    for (f, windows) in nib_cases() {
        if f[1] == "flatcap" {
            continue;
        }
        let (pen, pts) = nib_case(&f);
        assert_eq!(outline(pen, &pts, false).unwrap(), windows, "{}", f.join(" "));
        n += 1;
    }
    assert_eq!(n, 658);
}

#[test]
fn flat_caps_of_fractional_widths() {
    // A flat cap's sides for widths that are not whole, a line right and
    // one down: half a pixel's tie goes away from the line going right
    // (4.25 pixels to 4.5) and towards it going down (to 4).
    let mut n = 0;
    for (f, windows) in nib_cases() {
        if f[1] != "flatcap" {
            continue;
        }
        let (pen, pts) = nib_case(&f);
        assert_eq!(outline(pen, &pts, false).unwrap(), windows, "{}", f[2..].join(" "));
        n += 1;
    }
    assert_eq!(n, 84);
}

#[test]
fn flatten_path_of_an_ellipse_is_windows() {
    // Ellipse of a box W pixels round (100, 100) in sixteenths (a world
    // transform of 1/16): its Béziers and FlattenPath's points.
    let mut lines = NIB.lines();
    let mut n = 0;
    while let Some(head) = lines.next() {
        let Some(w) = head.strip_prefix("nib1081 flat ") else { continue };
        let w: i32 = w.parse().unwrap();
        let parse = |l: &str| l.split_whitespace().skip(2).map(pt).collect::<Vec<P16>>();
        let (beziers, flat) = (parse(lines.next().unwrap()), parse(lines.next().unwrap()));
        let r = 8 * w;
        let quarters = [(0.0, -FRAC_PI_2), (-FRAC_PI_2, -PI), (-PI, -1.5 * PI), (-1.5 * PI, -2.0 * PI)];
        let mut mine_b = vec![(1600 + r, 1600)];
        let mut mine_f = vec![(1600 + r, 1600)];
        for (from, to) in quarters {
            let q = ellipse_quarter(r, r, from, to);
            mine_b.extend(q[1..].iter().map(|&(x, y)| (1600 + x as i32, 1600 + y as i32)));
            let mut part = Vec::new();
            flatten_bezier(q, &mut part);
            mine_f.extend(part.into_iter().map(|(x, y)| (1600 + x, 1600 + y)));
        }
        assert_eq!(mine_b, beziers, "{w}");
        assert_eq!(mine_f, flat, "{w}");
        n += 1;
    }
    assert_eq!(n, 80);
}

#[test]
fn one_pixel_lines_between_fractional_points() {
    // `line1081 SCALE FX/16,FY/16 X0,Y0 X1,Y1` (LineTo) or `... polyline
    // P P P` under a world transform of SCALE moved FX/16, FY/16, and
    // the pixels Windows drew. A point goes to device space by the
    // transform's floats in double precision, to the nearest sixteenth; LineTo under a transform that only
    // moves drops the move's fraction.
    let mut lines = WORLD.lines().peekable();
    let (mut n, mut wrong) = (0, Vec::new());
    while let Some(head) = lines.next() {
        let Some(rest) = head.strip_prefix("line1081 ") else { continue };
        let f: Vec<&str> = rest.split_whitespace().collect();
        let scale: f32 = f[0].parse().unwrap();
        let (fx, fy) = f[1].split_once(',').unwrap();
        let frac = |s: &str| s.split_once('/').unwrap().0.parse::<f64>().unwrap() / 16.0;
        let (fx, fy) = (frac(fx), frac(fy));
        let logical: Vec<P16> = f[2..].iter().filter(|s| s.contains(',')).map(|s| pt(s)).collect();
        let line_to = f[2] != "polyline";
        let points: Vec<P16> = logical
            .iter()
            .map(|&(x, y)| {
                let dev = |v: i32, off: f64| ((v as f64 * scale as f64 + off) * 16.0 + 0.5).floor() as i32;
                let p = (dev(x, fx), dev(y, fy));
                if line_to && scale == 1.0 { (p.0.div_euclid(16) * 16, p.1.div_euclid(16) * 16) } else { p }
            })
            .collect();
        let mut windows = BTreeSet::new();
        let mut left = 0;
        while let Some(l) = lines.peek() {
            let t = l.trim_start();
            if let Some(b) = t.strip_prefix("box ") {
                left = b.split_whitespace().next().unwrap().parse().unwrap();
            } else if let Some((y, row)) = t.split_once(' ').filter(|(y, _)| y.parse::<i32>().is_ok()) {
                let y: i32 = y.parse().unwrap();
                windows.extend(row.trim().chars().enumerate().filter(|c| c.1 == '#').map(|(k, _)| (left + k as i32, y)));
            } else if t != "(nothing)" {
                break;
            }
            lines.next();
        }
        let mine: BTreeSet<(i32, i32)> = thin_pixels(&points).into_iter().collect();
        if mine != windows {
            wrong.push(rest.to_string());
        }
        n += 1;
    }
    assert_eq!(n, 960);
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The pixels after ` :` of a caps1104-line row.
fn listed(row: &str) -> BTreeSet<(i32, i32)> {
    row.split_once(" :").unwrap().1.split_whitespace().filter(|t| t.contains(',')).map(pt).collect()
}

#[test]
fn one_pixel_lines_from_every_place_in_a_pixel() {
    // `six1104 X0,Y0 X1,Y1 : x,y ...`: a line between two points in
    // sixteenths (a Polyline under a world transform of 1/16) and the
    // pixels Windows lit: from each of the 256 places in pixel (20,20)
    // along 16 directions 2.5 pixels long and 4 short ones (#1104).
    let (mut n, mut wrong) = (0, Vec::new());
    for row in LINE1104.lines().filter(|l| l.starts_with("six1104 ")) {
        let f: Vec<&str> = row.split_whitespace().collect();
        let mine: BTreeSet<(i32, i32)> = thin_pixels(&[pt(f[1]), pt(f[2])]).into_iter().collect();
        if mine != listed(row) {
            wrong.push(row);
        }
        n += 1;
    }
    assert_eq!(n, 5120);
    assert!(wrong.is_empty(), "{} differ: {:?}", wrong.len(), &wrong[..wrong.len().min(5)]);
}

#[test]
fn a_one_pixel_line_ends_on_a_corner_without_lighting_it() {
    let lit = |a: P16, b: P16| thin_pixels(&[a, b]);
    // From the middle of pixel (20,20) to the right corner of (22,20)'s
    // diamond and to its bottom corner: (22,20) stays dark; a
    // sixteenth further it is lit.
    assert_eq!(lit((320, 320), (360, 320)), [(20, 20), (21, 20)]);
    assert_eq!(lit((320, 320), (361, 320)), [(20, 20), (21, 20), (22, 20)]);
    assert_eq!(lit((320, 320), (320, 360)), [(20, 20), (20, 21)]);
    // Starting on those corners lights the pixel.
    assert_eq!(lit((328, 320), (345, 320)), [(20, 20), (21, 20)]);
    assert_eq!(lit((320, 328), (320, 345)), [(20, 20), (20, 21)]);
    // The left and top corners are out: a line from them going away
    // lights nothing there.
    assert_eq!(lit((312, 320), (290, 320)), [(19, 20)]);
    assert_eq!(lit((320, 312), (320, 290)), [(20, 19)]);
    // Diagonals run along the diamonds' edges. Along bottom left edges
    // (3,4.5 to 21,22.5 in #1079): each pixel but the one the line ends
    // on the bottom corner of; up and left from a left corner that pixel
    // is lit too.
    assert_eq!(lit((48, 72), (80, 104)), [(3, 4), (4, 5)]);
    assert_eq!(lit((328, 320), (296, 288)), [(21, 20), (20, 19)]);
    // Along a bottom right edge from corner to corner: nothing.
    assert!(lit((320, 328), (328, 320)).is_empty());
    // Along a top left edge: not that pixel, only the one the line
    // starts on the right corner of.
    assert_eq!(lit((312, 320), (320, 312)), [(19, 20)]);
}

#[test]
fn whole_pixel_lines_step_as_windows() {
    // `whole1104 20,20 X,Y : x,y ...`: LineTo in MM_TEXT from (20,20) to
    // every pixel up to 9 away. gfx::line_points is the rule in whole
    // numbers, and the diamonds give the same pixels in the same order.
    let mut n = 0;
    for row in LINE1104.lines().filter(|l| l.starts_with("whole1104 ")) {
        let f: Vec<&str> = row.split_whitespace().collect();
        let (a, b) = (pt(f[1]), pt(f[2]));
        let whole = crate::win32::gfx::line_points(a.0, a.1, b.0, b.1, false);
        assert_eq!(whole.iter().copied().collect::<BTreeSet<_>>(), listed(row), "{row}");
        assert_eq!(thin_pixels(&[(16 * a.0, 16 * a.1), (16 * b.0, 16 * b.1)]), whole, "{row}");
        n += 1;
    }
    assert_eq!(n, 361);
    // A long one stays quick: a pixel a step.
    assert_eq!(thin_pixels(&[(8, 8), (1_600_000, 320_000)]).len(), 99_999);
}

#[test]
fn pens_of_radii_that_are_not_whole_sixteenths() {
    // `pen1104 RX,RY FX,FY : N x,y ...`: WidenPath of a Polyline 0,0
    // 256,0 256,256 with CreatePen 1 under a world transform scaling by
    // RX/256 and RY/256 and moving by 100 pixels and FX,FY sixty-fourths
    // (#1104). The pen's width in whole sixteenths picks its polygon
    // (23.5 is 24 and two pixels: 376/256) and half of it, a half up,
    // is its radius (397/256 by 267/256: 25 by 17, radii 13 and 9).
    use crate::win32::gdi::DcAttrs;
    let (mut n, mut wrong) = (0, Vec::new());
    for row in PEN1104.lines() {
        let f: Vec<&str> = row.split_whitespace().collect();
        let ((rx, ry), (fx, fy)) = (pt(f[1]), pt(f[2]));
        let attrs = DcAttrs {
            advanced: true,
            world: [rx as f32 / 256.0, 0.0, 0.0, ry as f32 / 256.0, 100.0 + fx as f32 / 64.0, 100.0 + fy as f32 / 64.0],
            ..DcAttrs::default()
        };
        let pen = Pen { size: attrs.pen_size(1), radius: attrs.pen_radius(1), unit: (1.0, 1.0), turn: (1.0, 0.0), skew: None, cap: Cap::Round, join: Join::Round, miter: 10.0 };
        let points: Vec<P16> = [(0, 0), (256, 0), (256, 256)]
            .iter()
            .map(|&(x, y)| {
                let (dx, dy) = attrs.lp_to_dp_exact(x, y);
                ((dx * 16.0 + 0.5).floor() as i32, (dy * 16.0 + 0.5).floor() as i32)
            })
            .collect();
        let mine = outline(pen, &points, false).unwrap();
        if mine != figures(row.split_once(" : ").unwrap().1) {
            wrong.push(format!("{} {} {:?} {:?}", f[1], f[2], pen.size, pen.radius));
        }
        n += 1;
    }
    assert_eq!(n, 262);
    assert!(wrong.is_empty(), "{} differ: {:?}", wrong.len(), wrong);
}

#[test]
fn world_round_outlines_are_windows() {
    // WidenPath of the world round's polyline and line (pens 1 to 3
    // under 11 world transforms, the device ones over one pixel): the
    // nib of the pen's real radii, points to the nearest sixteenth.
    let xforms: [(&str, f32, f32, f32, f32); 11] = [
        ("2", 2.0, 2.0, 0.0, 0.0),
        ("0.5+8,6", 0.5, 0.5, 8.0, 6.0),
        ("1.5", 1.5, 1.5, 0.0, 0.0),
        ("0.75", 0.75, 0.75, 0.0, 0.0),
        ("2.5", 2.5, 2.5, 0.0, 0.0),
        ("48/31,24/23", 48.0 / 31.0, 24.0 / 23.0, 0.0, 0.0),
        ("2+0.25", 2.0, 2.0, 0.25, 0.25),
        ("1+0.5", 1.0, 1.0, 0.5, 0.5),
        ("1+0.25", 1.0, 1.0, 0.25, 0.75),
        ("1.25", 1.25, 1.25, 0.0, 0.0),
        ("1", 1.0, 1.0, 0.0, 0.0),
    ];
    let mut lines = WORLD.lines();
    let (mut n, mut wrong) = (0, Vec::new());
    while let Some(head) = lines.next() {
        let Some(rest) = head.strip_prefix("world1081 ") else { continue };
        let o = lines.next().unwrap();
        let f: Vec<&str> = rest.split_whitespace().collect();
        let &(_, sx, sy, dx, dy) = xforms.iter().find(|x| x.0 == f[0]).unwrap();
        let pw: i32 = f[2].parse().unwrap();
        let attrs = crate::win32::gdi::DcAttrs { advanced: true, world: [sx, 0.0, 0.0, sy, dx, dy], ..Default::default() };
        let (size, radius) = (attrs.pen_size(pw), attrs.pen_radius(pw));
        if size.0 <= 1 && size.1 <= 1 {
            continue;
        }
        let pen = Pen { size, radius, unit: (1.0, 1.0), turn: (1.0, 0.0), skew: None, cap: Cap::Round, join: Join::Round, miter: 10.0 };
        let dev = |&(x, y): &(i32, i32)| (((x as f64 * sx as f64 + dx as f64) * 16.0 + 0.5).floor() as i32, ((y as f64 * sy as f64 + dy as f64) * 16.0 + 0.5).floor() as i32);
        let poly: Vec<P16> = [(2, 4), (16, 4), (16, 12)].iter().map(dev).collect();
        let line: Vec<P16> = [(1, 16), (13, 19)].iter().map(dev).collect();
        let mut mine = outline(pen, &poly, false).unwrap();
        mine.extend(outline(pen, &line, false).unwrap());
        if mine != figures(o.trim_start().strip_prefix("outline16 ").unwrap()) {
            wrong.push(rest.to_string());
        }
        n += 1;
    }
    assert_eq!(n, 26);
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn an_open_dot_has_no_outline() {
    assert!(outline(pen("pen", (3, 3)), &[(16, 16), (16, 16)], false).is_none());
}

const FOLDS: &str = include_str!("../../testdata/caps1235-fold-windows.txt");

/// Row runs `Y0-Y1:X0-X1,…` (half open; `-` none) as pixels.
fn run_pixels(s: &str) -> BTreeSet<(i32, i32)> {
    let mut out = BTreeSet::new();
    for run in s.split_whitespace().filter(|r| *r != "-") {
        let (rows, spans) = run.split_once(':').unwrap();
        let (y0, y1) = rows.split_once('-').unwrap();
        for span in spans.split(',') {
            let (x0, x1) = span.split_once('-').unwrap();
            for y in y0.parse::<i32>().unwrap()..y1.parse().unwrap() {
                out.extend((x0.parse::<i32>().unwrap()..x1.parse().unwrap()).map(|x| (x, y)));
            }
        }
    }
    out
}

/// Closed figures that fold back or have no length against Windows
/// (#1235, testdata/caps1235 `fold1235`): a closed figure of two points
/// each way, a Rectangle's path a pixel wide, coincident points (a
/// Polygon and a Rectangle a pixel square), a figure folding back along
/// its line and a triangle with a side of no length, for CreatePen's
/// solid pen and ExtCreatePen's of each join and cap, 1 to 12 wide:
/// WidenPath's outline to the sixteenth and the pixels the call drew
/// (CreatePen's one-pixel pen draws thin lines, its outline only).
#[test]
fn folded_and_empty_closed_figures_are_windows_outline_and_pixels() {
    let mut cases = Vec::new();
    let mut lines = FOLDS.lines().peekable();
    while let Some(head) = lines.next() {
        let path = lines.next().unwrap().trim_start().strip_prefix("path16 ").unwrap();
        let outline16 = lines.next().unwrap().trim_start().strip_prefix("outline16 ").unwrap();
        let drawn = lines.next().unwrap().trim_start().strip_prefix("pen ").unwrap();
        cases.push((head, path, outline16, drawn));
    }
    assert_eq!(cases.len(), 1008);
    let mut wrong = Vec::new();
    for (head, path, outline16, drawn) in cases {
        let f: Vec<&str> = head.split_whitespace().collect();
        let w: i32 = f[2].parse().unwrap();
        let pts: Vec<P16> = path.split_whitespace().skip(1).map(|t| pt(t.rsplit_once(',').unwrap().0)).collect();
        let windows = if outline16 == "0" { Vec::new() } else { figures(outline16) };
        let p = pen(f[1], (w, w));
        let mine = outline(p, &pts, true).unwrap_or_default();
        // CreatePen's pen draws Rectangle with mitred corners (#1196).
        let drawn_by = if f[1] == "pen" && f[3].starts_with("rect") { outline(Pen { join: Join::Miter, ..p }, &pts, true).unwrap_or_default() } else { mine.clone() };
        let thin = f[1] == "pen" && w == 1;
        if mine != windows || (!thin && pixels(&fill(&drawn_by)) != run_pixels(drawn)) {
            wrong.push(head);
        }
    }
    assert!(wrong.is_empty(), "{} wrong: {:?}", wrong.len(), &wrong[..wrong.len().min(40)]);
}

const MITERS: &str = include_str!("../../testdata/caps1233-miter-windows.txt");

/// Mitred joins of lines off the axes against Windows (#1233,
/// testdata/caps1233 `miter1233`): open polylines and closed figures
/// turning by sharp, square and obtuse angles, for ExtCreatePen's
/// mitre-joined pens with flat, square and round caps, 2 to 12 wide, in
/// MM_TEXT and under world transforms turning 30 and 45 degrees (whose
/// paths are the turned points to the sixteenth, widened as any): the
/// outline WidenPath gives to the sixteenth and the pixels the call drew.
/// The pixels on the probe's canvas, 64 by 64.
fn on_canvas(p: BTreeSet<(i32, i32)>) -> BTreeSet<(i32, i32)> {
    p.into_iter().filter(|&(x, y)| (0..64).contains(&x) && (0..64).contains(&y)).collect()
}

#[test]
fn mitred_joins_off_the_axes_are_windows_outline_and_pixels() {
    // setup pen: cases, outlines Windows', pictures Windows'.
    let mut tally: BTreeMap<String, [u32; 3]> = BTreeMap::new();
    let mut lines = MITERS.lines();
    while let Some(head) = lines.next() {
        let path = lines.next().unwrap().trim_start().strip_prefix("path16 ").unwrap();
        let outline16 = lines.next().unwrap().trim_start().strip_prefix("outline16 ").unwrap();
        let drawn = lines.next().unwrap().trim_start().strip_prefix("pen ").unwrap();
        let f: Vec<&str> = head.split_whitespace().collect();
        let w: i32 = f[3].parse().unwrap();
        let closed = matches!(f[4], "tri" | "quad" | "kite");
        let pts: Vec<P16> = path.split_whitespace().skip(1).map(|t| pt(t.rsplit_once(',').unwrap().0)).collect();
        // The probe's turn, its XFORM's floats.
        let deg: f64 = match f[1] {
            "rot30" => 30.0,
            "rot45" => 45.0,
            _ => 0.0,
        };
        let (c, s) = (deg.to_radians().cos() as f32 as f64, deg.to_radians().sin() as f32 as f64);
        let turn = (c / c.hypot(s), s / c.hypot(s));
        let mine = outline(Pen { turn, ..pen(f[2], (w, w)) }, &pts, closed).unwrap_or_default();
        let t = tally.entry(format!("{} {}", f[1], f[2])).or_default();
        t[0] += 1;
        t[1] += u32::from(mine == figures(outline16));
        t[2] += u32::from(on_canvas(pixels(&fill(&mine))) == run_pixels(drawn));
    }
    let table: String = tally.iter().map(|(k, v)| format!("{k}: {} {} {}\n", v[0], v[1], v[2])).collect();
    let windows = concat!(
        "rot30 miter: 64 64 64\nrot30 roundm: 64 64 64\nrot30 square: 64 64 64\n",
        "rot45 miter: 64 64 64\nrot45 roundm: 64 64 64\nrot45 square: 64 64 64\n",
        "text miter: 64 64 64\ntext roundm: 64 64 64\ntext square: 64 64 64\n",
    );
    assert_eq!(table, windows, "setup pen: cases, outline, pixels");
}

#[test]
fn fill_takes_a_pixel_by_its_top_left_corner() {
    // A square from (0.5, 0.5) to (2.5, 2.5): corners (1,1) to (2,2).
    let sq = vec![(8, 8), (40, 8), (40, 40), (8, 40)];
    assert_eq!(fill(&[sq]), [(1, 1, 3), (2, 1, 3)]);
    // Exactly on pixel edges: the top and left edges are in, the bottom
    // and right out.
    let sq = vec![(16, 16), (48, 16), (48, 48), (16, 48)];
    assert_eq!(fill(&[sq]), [(1, 1, 3), (2, 1, 3)]);
    // Nonzero: a figure inside another going the same way stays filled.
    let outer = vec![(0, 0), (64, 0), (64, 64), (0, 64)];
    let inner = vec![(16, 16), (48, 16), (48, 48), (16, 48)];
    assert_eq!(fill(&[outer.clone(), inner.clone()]).len(), 4);
    let back: Vec<P16> = inner.into_iter().rev().collect();
    assert_eq!(pixels(&fill(&[outer, back])).len(), 16 - 4);
}

const SIDES: &str = include_str!("../../testdata/caps1103-side-windows.txt");
const TURNS: &str = include_str!("../../testdata/caps1103-turn-windows.txt");

/// A caps1103 case: its label's fields and its outline's points.
fn cases1103(text: &'static str, kind: &str) -> Vec<(Vec<&'static str>, Vec<P16>)> {
    let mut out = Vec::new();
    for l in text.lines() {
        let (head, o) = l.split_once(" :").unwrap();
        let f: Vec<&str> = head.split_whitespace().collect();
        if f[0] == kind {
            out.push((f, figures(o).remove(0)));
        }
    }
    out
}

/// The ends of a flat-capped line from its outline (start left, start
/// right, end right, end left): each the middle of its cap, the sides
/// being opposite.
fn ends_of(o: &[P16]) -> [P16; 2] {
    assert_eq!(o.len(), 4);
    let mid = |a: P16, b: P16| {
        assert!((a.0 + b.0) % 2 == 0 && (a.1 + b.1) % 2 == 0, "{o:?}");
        ((a.0 + b.0) / 2, (a.1 + b.1) / 2)
    };
    [mid(o[0], o[1]), mid(o[2], o[3])]
}

#[test]
fn flat_caps_in_every_direction_are_windows() {
    // `side1103 W DX,DY`: a flat-capped pen W wide from (100, 100), in
    // the three quadrants the fan left out.
    let flat = |size: i32, radius: i32| Pen { size: (size, size), radius: (radius, radius), unit: (1.0, 1.0), turn: (1.0, 0.0), skew: None, cap: Cap::Flat, join: Join::Round, miter: 10.0 };
    let mut n = 0;
    for (f, windows) in cases1103(SIDES, "side1103") {
        let w: i32 = f[1].parse().unwrap();
        let (dx, dy) = pt(f[2]);
        let pts = [(1600, 1600), (1600 + 16 * dx, 1600 + 16 * dy)];
        assert_eq!(ends_of(&windows), pts, "{f:?}");
        assert_eq!(outline(flat(w, 8 * w), &pts, false).unwrap(), [windows], "{f:?}");
        n += 1;
    }
    assert_eq!(n, 3645);
    // `frac1103 R DX,DY`: a half width of R sixteenths (a pen of 16
    // under a world scale of R/128), the line about DX,DY pixels long:
    // its ends are the middles of Windows' caps.
    for (f, windows) in cases1103(SIDES, "frac1103") {
        let r: i32 = f[1].parse().unwrap();
        let pts = ends_of(&windows);
        assert_eq!(pts[0], (1600, 1600), "{f:?}");
        assert_eq!(outline(flat((r + 4) / 8, r), &pts, false).unwrap(), [windows], "{f:?}");
        n += 1;
    }
    assert_eq!(n, 3645 + 288);
    // `at1103 W FX,FY DX,DY`: from a point FX,FY sixteenths off the
    // pixel grid: the sides are as far from it as from a whole pixel.
    for (f, windows) in cases1103(SIDES, "at1103") {
        let w: i32 = f[1].parse().unwrap();
        let ((fx, fy), (dx, dy)) = (pt(f[2]), pt(f[3]));
        let pts = [(1600 + fx, 1600 + fy), (1600 + fx + 16 * dx, 1600 + fy + 16 * dy)];
        assert_eq!(outline(flat(w, 8 * w), &pts, false).unwrap(), [windows], "{f:?}");
        n += 1;
    }
    assert_eq!(n, 3645 + 288 + 360);
}

#[test]
fn round_joins_of_flat_caps_are_windows() {
    // `turn1103 W A B C`: two lines meeting at (100, 100), from six
    // directions into sixteen, flat caps and round joins; `turnpen1103`
    // the same with CreatePen's round pen.
    let mut n = 0;
    for kind in ["turn1103", "turnpen1103"] {
        for (f, windows) in cases1103(TURNS, kind) {
            let w: i32 = f[1].parse().unwrap();
            let pts: Vec<P16> = f[2..5].iter().map(|s| pt(s)).map(|(x, y)| (16 * x, 16 * y)).collect();
            let pen = pen(if kind == "turn1103" { "roundj" } else { "pen" }, (w, w));
            assert_eq!(outline(pen, &pts, false).unwrap(), [windows], "{}", f.join(" "));
            n += 1;
        }
    }
    assert_eq!(n, 672 + 192);
}

/// A square cap is half the pen's width out along its line, the line's
/// length counted in whole logical units (#1195, caps1195): an arc's
/// ends in MM_TEXT, a line shorter than a pixel, halves away from zero,
/// and the same line where a logical unit is a sixteenth of a pixel or
/// 1.25 by 1.5 pixels.
#[test]
fn a_square_cap_is_out_by_the_lines_whole_logical_length() {
    let pen = |radius: (i32, i32), unit: (f64, f64)| Pen { size: (3, 3), radius, unit, turn: (1.0, 0.0), skew: None, cap: Cap::Square, join: Join::Miter, miter: 10.0 };
    let text = pen((24, 24), (1.0, 1.0));
    assert_eq!(square_shift(&text, (160, 0)), (24, 0));
    assert_eq!(square_shift(&text, (-54, -44)), (-16, -13));
    assert_eq!(square_shift(&text, (75, 36)), (25, 12));
    assert_eq!(square_shift(&text, (-172, 0)), (-23, 0));
    assert_eq!(square_shift(&text, (0, 172)), (0, 26));
    assert_eq!(square_shift(&text, (7, 6)), (0, 0));
    assert_eq!(square_shift(&text, (-7, 6)), (-11, 9));
    assert_eq!(square_shift(&pen((24, 24), (1.0 / 16.0, 1.0 / 16.0)), (-54, -44)), (-19, -15));
    // 64,48 sixteenths are 3.2 by 2 units: a 3 by 2 line's cap.
    assert_eq!(square_shift(&pen((80, 96), (1.25, 1.5)), (64, 48)), (71, 53));
}

/// A line along an edge of the polygon has its side at the end of the
/// edge a search of the half Windows flattens finds (#1362, caps1032
/// `tie1362`; #1195, caps1195-cap; caps1192 "tie1192"): of two ends in
/// that half the earlier, of two in its mirror the later, of one in each
/// the mirror's. So the same line takes the larger x of one pen's edge
/// and the larger y of another's.
#[test]
fn a_line_along_an_edge_takes_the_end_the_search_of_the_flattened_half_finds() {
    // caps1195-cap: a 7.5 by 9 pixel pen's polygon, a Bézier ending along
    // its edge 17,51, its mirror images and each backwards.
    let nib = [(-43, -51), (0, -72), (43, -51), (60, 0), (43, 51), (0, 72), (-43, 51), (-60, 0)];
    let left = |nib: &[P16], d: P16| support(nib, (d.1, -d.0));
    assert_eq!(left(&nib, (17, -51)), (-60, 0));
    assert_eq!(left(&nib, (-17, 51)), (43, 51));
    assert_eq!(left(&nib, (-17, -51)), (-43, 51));
    assert_eq!(left(&nib, (17, 51)), (60, 0));
    // tie1362: along 1,-2 the pen 4 wide takes -24,-24 (both ends in the
    // flattened half, the earlier), the pen 2 wide -16,0 (in the mirror).
    let four = super::nib((4, 4), (32, 32));
    assert_eq!(left(&four, (1, -2)), (-24, -24));
    assert_eq!(left(&four, (-1, 2)), (32, 8));
    assert_eq!(left(&four, (1, 2)), (32, -8));
    assert_eq!(left(&four, (-1, -2)), (-24, 24));
    let two = super::nib((2, 2), (16, 16));
    assert_eq!(left(&two, (1, -2)), (-16, 0));
    assert_eq!(left(&two, (-1, 2)), (8, 16));
    // Across and down: the larger x, the larger y.
    assert_eq!(left(&four, (1, 0)), (8, -32));
    assert_eq!(left(&four, (0, 1)), (32, 8));
    // tie1192: the one-pixel diamond up and right starts at -8,0, down
    // and left at 0,8.
    let diamond = super::nib((1, 1), (8, 8));
    assert_eq!(left(&diamond, (1, -1)), (-8, 0));
    assert_eq!(left(&diamond, (-1, 1)), (0, 8));
}

/// A square-capped round-joined pen's join after a line along the nib's
/// edge (#1362, caps1257 "text squarej 4 zig": its second line 160,-320
/// runs along the edge -32,-8 to -24,-24): the sides are -24,-24 and
/// 24,24, the round pen's of that line.
#[test]
fn a_round_join_after_a_line_along_an_edge_is_windows() {
    let zig = [(128, 320), (416, 480), (576, 160), (864, 416)];
    let windows = "116,280 84,328 392,504 409,511 423,511 440,504 600,184 576,160 552,184 864,461 912,413 600,136 583,129 569,129 552,136 392,456 416,480 440,456";
    assert_eq!(outline(pen("squarej", (4, 4)), &zig, false).unwrap(), figures(windows));
    // The round pen 2 wide along 1,-2 starts and joins at -16,0 and 16,0
    // (tie1362 "round 2 1,-2 on 30 fwd").
    let windows = "1136,1536 1145,1551 1159,1551 1168,1536 1296,1280 1280,1280 1288,1296 1496,1152 1503,1136 1495,1121 1480,1120 1272,1264 1265,1280 1264,1280";
    assert_eq!(outline(pen("round", (2, 2)), &[(1152, 1536), (1280, 1280), (1488, 1136)], false).unwrap(), figures(windows));
}

/// A flat cap's side on a line exactly along the edge from the polygon's
/// last vertex is the edge's middle rounded down, reversed rounded up
/// (#1362, tie1362: the pen 7 wide, edge -56,0 to -40,-39); a flat-capped
/// round join counts its vertices from the round pen's end of that edge
/// ("flat 7 16,-39 on 30 fwd": the inner side goes back over 40,39).
#[test]
fn a_flat_side_and_join_along_the_edge_from_the_last_vertex() {
    let seven = super::nib((7, 7), (56, 56));
    assert_eq!(flat_side(&seven, (16, -39)), (-48, -24));
    assert_eq!(flat_side(&seven, (-16, 39)), (48, 16));
    let windows = "976,1880 1072,1928 1328,1304 1280,1280 1312,1320 1319,1318 1328,1304 1280,1280 1312,1320 1520,1160 1456,1080 1248,1240 1241,1242 1225,1280 1232,1256";
    assert_eq!(outline(pen("roundj", (7, 7)), &[(1024, 1904), (1280, 1280), (1488, 1120)], false).unwrap(), figures(windows));
}

fn polyline(points: &[P16], closed: bool) -> Trace {
    Trace { points: points.to_vec(), closed, ..Trace::default() }
}

/// A dashed pen's dashes along lines (#1192; measured, caps1192 "dash1192"
/// and caps1102, each outline here Windows' own).
#[test]
fn dashes_are_cut_by_the_lines_whole_lengths() {
    let flat = pen("miter", (3, 3));
    // Dashes of 9 pixels and gaps of 3 go on round a corner: the fifth
    // starts a pixel past it, the last ends with the line.
    let corner = polyline(&[(128, 192), (880, 192), (880, 800)], false);
    let ends: Vec<Vec<P16>> = dashes(flat, &corner, &[9, 3]).into_iter().map(|d| d.points).collect();
    assert_eq!(ends.len(), 8);
    assert_eq!(ends[3], [(704, 192), (848, 192)]);
    assert_eq!(ends[4], [(880, 208), (880, 352)]);
    assert_eq!(ends[7], [(880, 784), (880, 800)]);
    assert_eq!(outline_dashed(flat, &corner, &[9, 3])[4], figures("904,208 856,208 856,352 904,352")[0]);
    // A line's length is counted in whole pixels each way: 672 by 64
    // sixteenths is 42 by 4, and 9 of its 42.19 ends at 271,494.
    let slope = polyline(&[(128, 480), (800, 544)], false);
    assert_eq!(dashes(flat, &slope, &[9, 3])[0].points, [(128, 480), (271, 494)]);
    assert_eq!(outline_dashed(flat, &slope, &[9, 3])[0], figures("128,456 128,504 271,518 271,470")[0]);
    // Going up and left the whole pixels are larger (32,-89 is 2 by -6),
    // so a round pen's dots are nearer each other there.
    let up = polyline(&[(160, 640), (192, 551)], false);
    let dots: Vec<P16> = dashes(pen("round", (3, 3)), &up, &[0, 6]).into_iter().map(|d| d.points[0]).collect();
    assert_eq!(dots, [(160, 640), (190, 556)]);
    // A gap without length parts two dashes.
    let two: Vec<Vec<P16>> = dashes(flat, &corner, &[4, 0, 2, 3]).into_iter().take(2).map(|d| d.points).collect();
    assert_eq!(two, [[(128, 192), (192, 192)], [(192, 192), (224, 192)]]);
    // An odd count of entries goes round twice, dashes and gaps swapped.
    let odd: Vec<Vec<P16>> = dashes(flat, &corner, &[4, 2, 3]).into_iter().take(4).map(|d| d.points).collect();
    assert_eq!(odd, [[(128, 192), (192, 192)], [(224, 192), (272, 192)], [(336, 192), (368, 192)], [(416, 192), (480, 192)]]);
}

/// Where a dash meets a corner or the figure's end (#1192, measured).
#[test]
fn dashes_at_corners_and_round_closed_figures_are_windows() {
    let round = pen("round", (3, 3));
    // A dot that falls on a corner is on the line that leaves it, and one
    // that would fall on the end of the figure is not there.
    let corner = polyline(&[(128, 192), (704, 192), (704, 800)], false);
    let dots = outline_dashed(round, &corner, &[0, 6]);
    assert_eq!(dots.len(), 13);
    assert_eq!(dots[6], figures("728,200 727,185 711,169 697,169 680,184 680,184 681,199 697,215 711,215 728,200")[0]);
    assert_eq!(outline_dashed(round, &polyline(&[(128, 192), (704, 192)], false), &[0, 6]).len(), 6);
    // A dash that ends on a corner has its cap there and no join.
    let short = polyline(&[(128, 192), (272, 192), (272, 800)], false);
    assert_eq!(outline_dashed(pen("miter", (3, 3)), &short, &[9, 3])[..2], figures("128,168 128,216 272,216 272,168 | 296,240 248,240 248,384 296,384"));
    // A closed figure's last dash goes on into its first, one figure
    // that starts on the left of the figure's first point.
    let frame = polyline(&[(160, 160), (800, 160), (800, 736), (160, 736)], true);
    let wide = pen("miter", (6, 6));
    let all = outline_dashed(wide, &frame, &[18, 6]);
    assert_eq!(all.len(), 6);
    assert_eq!(all[0], figures("160,112 112,112 112,160 112,288 208,288 208,160 160,160 160,208 448,208 448,112")[0]);
    assert_eq!(all[5], figures("112,672 208,672 208,384 112,384")[0]);
    // One that ends where the figure does stays apart, and is the last.
    let square = polyline(&[(160, 160), (544, 160), (544, 544), (160, 544)], true);
    let capped = Pen { cap: Cap::Square, join: Join::Bevel, ..pen("bevel", (3, 3)) };
    let all = outline_dashed(capped, &square, &[6, 6, 0, 6]);
    assert_eq!(all.len(), 11);
    assert_eq!(all[0], figures("136,136 136,184 280,184 280,136")[0]);
}

/// A dash that starts within a sixteenth of a corner keeps the line it
/// started on: its cap is that line's, and the corner is joined (#1192;
/// measured, caps1192 `advanced 11103:- 3 polyline 3,3 20,9 10,25 29,29`).
#[test]
fn a_dash_starting_at_a_lines_end_keeps_that_line() {
    let capped = Pen { cap: Cap::Square, join: Join::Bevel, ..pen("bevel", (3, 3)) };
    let line = polyline(&[(48, 48), (320, 144), (160, 400), (464, 464)], false);
    let dash = &dashes(capped, &line, &[6, 6, 0, 6])[2];
    assert_eq!(dash.points[..2], [(320, 144), (320, 144)]);
    assert_eq!(outline_trace(capped, dash).unwrap()[0], figures("305,112 289,160 312,168 320,144 296,136 232,237 280,253 344,152 328,120")[0]);
}

const CAPS1257: &str = include_str!("../../testdata/caps1257-cap-windows.txt");

/// Open polylines of pens whose caps and joins differ against Windows
/// (#1257, #1250, testdata/caps1257 `cap1257`): round caps with mitred
/// and bevelled joins (the flat cap's sides everywhere, the round cap
/// over the vertices between them) and square caps with round joins (the
/// round pen's joins, the flat cap's sides under the square caps), 2 to
/// 12 wide, single lines and acute, right and obtuse corners each way,
/// in MM_TEXT and turned 30 degrees: WidenPath's outline to the
/// sixteenth and the pixels the call drew, tallied by narrow pens (2 to
/// 6) and wide ones.
///
/// Pens 7 wide and more under the turn have the nib built turned (#1256,
/// [`turned_nib`]). The joins of `zig`, whose second line runs along an
/// edge of the nib, are at the end of it [`support`] finds (#1362).
#[test]
fn caps_and_joins_that_differ_are_windows_outline_and_pixels() {
    // setup pen narrow|wide: cases, outlines Windows', pictures Windows'.
    let mut tally: BTreeMap<String, [u32; 3]> = BTreeMap::new();
    let mut lines = CAPS1257.lines();
    while let Some(head) = lines.next() {
        let path = lines.next().unwrap().trim_start().strip_prefix("path16 ").unwrap();
        let outline16 = lines.next().unwrap().trim_start().strip_prefix("outline16 ").unwrap();
        let drawn = lines.next().unwrap().trim_start().strip_prefix("pen ").unwrap();
        let f: Vec<&str> = head.split_whitespace().collect();
        let w: i32 = f[3].parse().unwrap();
        let pts: Vec<P16> = path.split_whitespace().skip(1).map(|t| pt(t.rsplit_once(',').unwrap().0)).collect();
        // The probe's turn, its XFORM's floats.
        let deg: f64 = if f[1] == "rot30" { 30.0 } else { 0.0 };
        let (c, s) = (deg.to_radians().cos() as f32 as f64, deg.to_radians().sin() as f32 as f64);
        let turn = (c / c.hypot(s), s / c.hypot(s));
        let mine = outline(Pen { turn, ..pen(f[2], (w, w)) }, &pts, false).unwrap_or_default();
        let t = tally.entry(format!("{} {} {}", f[1], f[2], if w < 7 { "narrow" } else { "wide" })).or_default();
        t[0] += 1;
        t[1] += u32::from(mine == figures(outline16));
        t[2] += u32::from(on_canvas(pixels(&fill(&mine))) == run_pixels(drawn));
    }
    let table: String = tally.iter().map(|(k, v)| format!("{k}: {} {} {}\n", v[0], v[1], v[2])).collect();
    let windows = concat!(
        "rot30 roundb narrow: 95 95 95\nrot30 roundb wide: 114 114 114\n",
        "rot30 roundm narrow: 95 95 95\nrot30 roundm wide: 114 114 114\n",
        "rot30 squarej narrow: 95 95 95\nrot30 squarej wide: 114 114 114\n",
        "text roundb narrow: 95 95 95\ntext roundb wide: 114 114 114\n",
        "text roundm narrow: 95 95 95\ntext roundm wide: 114 114 114\n",
        "text squarej narrow: 95 95 95\ntext squarej wide: 114 114 114\n",
    );
    assert_eq!(table, windows, "setup pen: cases, outline, pixels");
}

/// A round cap of a round-capped mitred pen (#1257, caps1257 `cap1257`
/// "text roundm 3 obt1"): from the flat cap's side point over the
/// pulled vertices behind it to the other side point; the join's mitre
/// as a flat-capped pen's.
#[test]
fn round_caps_of_a_mitred_pen_start_at_the_flat_sides() {
    let mine = outline(pen("roundm", (3, 3)), &[(128, 640), (480, 480), (896, 448)], false).unwrap();
    let windows = "120,616 121,617 105,633 105,647 121,663 136,664 488,504 480,480 480,504 896,472 903,471 919,455 919,441 903,425 896,424 480,456 470,457 472,456";
    assert_eq!(mine, figures(windows));
    // Bevelled: the same without the mitre point.
    let mine = outline(pen("roundb", (3, 3)), &[(128, 640), (480, 480), (896, 448)], false).unwrap();
    assert_eq!(mine, figures(&windows.replace(" 470,457", "")));
}

/// A square-capped round-joined pen's join is the round pen's, its caps
/// the flat cap's sides moved out (#1250, caps1257 "text squarej 3
/// right1").
#[test]
fn square_caps_of_a_round_joined_pen_keep_the_round_joins() {
    let mine = outline(pen("squarej", (3, 3)), &[(160, 640), (480, 320), (800, 640)], false).unwrap();
    assert_eq!(mine, figures("127,641 159,673 488,344 480,320 456,328 801,673 833,641 504,312 487,297 472,296"));
}


/// The turn of the probes' XFORMs (caps1233, caps1257): cos and sin as
/// floats, as `pen_turn` takes them.
fn probe_turn(deg: f64) -> (f64, f64) {
    let (c, s) = (deg.to_radians().cos() as f32 as f64, deg.to_radians().sin() as f32 as f64);
    (c / c.hypot(s), s / c.hypot(s))
}

/// The nib of a wide pen under a turn (#1256), as the round caps of the
/// mitred pens of caps1233 and caps1257 show its vertices: the ellipse
/// built in the turned frame, its half axes twice to the nearest
/// sixteenth and halved upwards (7 wide turned 30: U = (49, 28) for
/// (48.497, 28)), the control points ceil(k W) from the ends (8 wide:
/// the first quarter's middle is (62, -16), the second's (-17, -62), not
/// a quarter turn of each other), -U last; none up to six pixels.
#[test]
fn a_turned_nib_is_the_ellipse_built_turned() {
    let t30 = probe_turn(30.0);
    let cases: [(i32, f64, &[P16]); 4] = [
        (7, 30.0, &[(-15, -55), (28, -49), (55, -15), (49, 28), (15, 55), (-28, 49), (-55, 15), (-49, -28)]),
        (8, 30.0, &[(-17, -62), (32, -56), (62, -16), (56, 32), (17, 62), (-32, 56), (-62, 16), (-56, -32)]),
        (11, 30.0, &[(-22, -85), (44, -76), (85, -22), (76, 44), (22, 85), (-44, 76), (-85, 22), (-76, -44)]),
        (8, 45.0, &[(0, -65), (46, -46), (66, 0), (46, 46), (0, 65), (-46, 46), (-66, 0), (-46, -46)]),
    ];
    for (w, deg, windows) in cases {
        assert_eq!(turned_nib((w, w), (8 * w, 8 * w), probe_turn(deg)).unwrap(), windows, "{w} turned {deg}");
    }
    let twelve = turned_nib((12, 12), (96, 96), t30).unwrap();
    assert_eq!(twelve.len(), 12);
    for p in [(-95, -12), (-83, -48), (-25, -92), (12, -95), (48, -83), (93, -24), (95, 12), (83, 48), (25, 92), (-12, 95), (-48, 83), (-93, 24)] {
        assert!(twelve.contains(&p), "{p:?}");
    }
    assert_eq!(turned_nib((6, 6), (48, 48), t30), None);
    assert_eq!(turned_nib((7, 7), (56, 56), (1.0, 0.0)), None);
}

/// A pen under a shear or a turned uneven scale is its logical circle
/// through the transform (#1385): the ellipse of U and V, the
/// transform's columns times the radius, built as a turned nib is (the
/// turned nib is the case of a turned even scale), centrally symmetric,
/// U and V on it.
#[test]
fn a_skewed_nib_is_the_pens_circle_through_the_transform() {
    let (c, s) = probe_turn(30.0);
    assert_eq!(ellipse_nib((56.0 * c, 56.0 * s), (56.0 * s, -56.0 * c)), turned_nib((7, 7), (56, 56), (c, s)).unwrap());
    // A pen of 2 sheared by half of y: U (16, 0), V (-8, -16).
    let pen = Pen { size: (1, 2), radius: (16, 16), unit: (1.0, 1.0), turn: (1.0, 0.0), skew: Some(((16.0, 0.0), (-8.0, -16.0))), cap: Cap::Flat, join: Join::Miter, miter: 10.0 };
    let nib = pen_nib(&pen);
    for p in [(16, 0), (-8, -16), (-16, 0), (8, 16)] {
        assert!(nib.contains(&p), "{p:?} in {nib:?}");
    }
    assert!(nib.iter().all(|&(x, y)| nib.contains(&(-x, -y))));
    assert_eq!(nib.last(), Some(&(-16, 0)));
}

/// A flat side on the edge into the vertex where the turned nib's halves
/// meet rounds its middle down (#1256, caps1257 "rot30 roundb 11 down":
/// the line 688,208 to 336,817 starts at 768,248, the exact point 76.09
/// sixteenths across; caps1233 "rot45 miter 12 vee": its second line's
/// right side is 597,278 from 693,286).
#[test]
fn a_flat_side_by_the_turned_nibs_seam_rounds_down() {
    let nib11 = turned_nib((11, 11), (88, 88), probe_turn(30.0)).unwrap();
    assert_eq!(flat_side(&nib11, (-352, 609)), (80, 40));
    let nib12 = turned_nib((12, 12), (96, 96), probe_turn(45.0)).unwrap();
    assert_eq!(flat_side(&nib12, (-68, 520)), (96, 8));
}

const TIE1362: &str = include_str!("../../testdata/caps1362-tie-windows.txt");

/// Joins after a line exactly along an edge of the pen's polygon against
/// Windows (#1362, testdata/caps1362 `tie1362`): round-joined pens with
/// round, square and flat caps, 2 to 12 wide, in MM_TEXT, a line along
/// each edge in each sense into 80,80 then a turn of 30 or 150 degrees
/// either way, drawn forwards and backwards: WidenPath's outline to the
/// sixteenth and the pixels the call drew on the probe's 160 by 160
/// canvas, all of them.
#[test]
fn joins_after_a_line_along_an_edge_are_windows_outline_and_pixels() {
    // cap: cases, outlines Windows', pictures Windows'.
    let mut tally: BTreeMap<&str, [u32; 3]> = BTreeMap::new();
    let mut lines = TIE1362.lines();
    while let Some(head) = lines.next() {
        let path = lines.next().unwrap().trim_start().strip_prefix("path16 ").unwrap();
        let outline16 = lines.next().unwrap().trim_start().strip_prefix("outline16 ").unwrap();
        let drawn = lines.next().unwrap().trim_start().strip_prefix("pen ").unwrap();
        let f: Vec<&str> = head.split_whitespace().collect();
        let w: i32 = f[2].parse().unwrap();
        let kind = match f[1] {
            "round" => "round",
            "square" => "squarej",
            _ => "roundj",
        };
        let pts: Vec<P16> = path.split_whitespace().skip(1).map(|t| pt(t.rsplit_once(',').unwrap().0)).collect();
        let mine = outline(pen(kind, (w, w)), &pts, false).unwrap_or_default();
        let drawn_by: BTreeSet<(i32, i32)> = pixels(&fill(&mine)).into_iter().filter(|&(x, y)| (0..160).contains(&x) && (0..160).contains(&y)).collect();
        let t = tally.entry(f[1]).or_default();
        t[0] += 1;
        t[1] += u32::from(mine == figures(outline16));
        t[2] += u32::from(drawn_by == run_pixels(drawn));
    }
    let table: String = tally.iter().map(|(k, v)| format!("{k}: {} {} {}\n", v[0], v[1], v[2])).collect();
    assert_eq!(table, "flat: 880 880 880\nround: 880 880 880\nsquare: 880 880 880\n", "cap: cases, outline, pixels");
}
