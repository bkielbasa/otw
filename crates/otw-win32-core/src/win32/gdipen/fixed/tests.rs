//! The widener against what Windows measured (#1032): the outlines
//! GetPath shows of WidenPath, in sixteenths, and the pixels a wide pen
//! draws (scripts/windows-oracle/caps1032.c, rounds `caps1032` line and
//! `caps1032b` join and fan; Windows Server 2025 and 2022 alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::collections::BTreeSet;

const LINES: &str = include_str!("../../testdata/caps1032-line-windows.txt");
const JOINS: &str = include_str!("../../testdata/caps1032b-join-windows.txt");
const FAN: &str = include_str!("../../testdata/caps1032b-fan-windows.txt");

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
        "pen" | "round" => (Cap::Round, Join::Round),
        "flat" | "miter" => (Cap::Flat, Join::Miter),
        "square" => (Cap::Square, Join::Miter),
        "bevel" => (Cap::Flat, Join::Bevel),
        "roundj" => (Cap::Flat, Join::Round),
        other => panic!("pen {other}"),
    };
    Pen { size, cap, join, miter: 10.0 }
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
    let mut exact = 0;
    let mut same_pixels = Vec::new();
    let mut wrong = Vec::new();
    let mut lines = JOINS.lines();
    while let (Some(head), Some(o)) = (lines.next(), lines.next()) {
        let f: Vec<&str> = head.split_whitespace().collect();
        let w: i32 = f[2].parse().unwrap();
        let pts: Vec<P16> = f[3..].iter().map(|s| pt(s)).map(|(x, y)| (16 * x, 16 * y)).collect();
        let windows = figures(o.trim_start().strip_prefix("outline16 ").unwrap());
        let mine = outline(pen(f[1], (w, w)), &pts, f[0] != "join").unwrap();
        if mine == windows {
            exact += 1;
        } else if pixels(&fill(&mine)) == pixels(&fill(&windows)) {
            same_pixels.push(head.to_string());
        } else {
            wrong.push(head.to_string());
        }
    }
    // Flat caps with round joins (ExtCreatePen) go round the inner side
    // of a corner too; the pixels do not show it but in three corners.
    // The 8-pixel flat sides of the triangle's slanted edges come from
    // the nearest measured direction, a half pixel off.
    assert!(same_pixels.iter().all(|n| n.split_whitespace().nth(1) == Some("roundj") || n.starts_with("polygon pen") || n.starts_with("diamond pen")), "{same_pixels:#?}");
    assert_eq!(
        wrong,
        [
            "join roundj 4 12,32 32,32 32,12",
            "join roundj 6 12,32 32,32 32,12",
            "join roundj 8 12,32 32,32 25,52",
            "polygon miter 8 10,50 30,12 52,44",
            "polygon bevel 8 10,50 30,12 52,44",
            "diamond roundj 3 32,8 54,30 32,52 10,30",
            "polygon roundj 8 10,50 30,12 52,44",
            "diamond roundj 8 32,8 54,30 32,52 10,30",
            "polygon square 8 10,50 30,12 52,44",
        ]
    );
    // 377 of the 427 to the sixteenth.
    assert_eq!(exact, 377);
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

#[test]
fn nibs_are_symmetric_and_round_up_from_a_diamond() {
    assert_eq!(nib((1, 1)), [(0, -8), (8, 0), (0, 8), (-8, 0)]);
    for w in 1..=48 {
        let n = nib((w, w));
        assert!(n.iter().all(|&p| n.contains(&neg(p))), "{w}");
        assert!(n.iter().all(|&(x, y)| x.abs() <= 8 * w && y.abs() <= 8 * w), "{w}");
    }
}

#[test]
fn a_dot_or_a_closed_line_has_no_outline() {
    let p = pen("pen", (3, 3));
    assert!(outline(p, &[(16, 16), (16, 16)], false).is_none());
    assert!(outline(p, &[(16, 16), (32, 16), (16, 16)], true).is_none());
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
