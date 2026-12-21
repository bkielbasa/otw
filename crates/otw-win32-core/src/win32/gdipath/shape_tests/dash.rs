//! Dashed geometric pens against Windows (#1192): the `dash1192`,
//! `tiny1192` and `tie1192` rounds of scripts/windows-oracle/caps1032.c
//! (testdata/caps1192-dash, -tiny and -tie, notes caps1192.md), each
//! case's path widened on OTW and compared with Windows' outline in
//! sixteenths of a pixel, and the calls themselves pixel by pixel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The rounds `dash1192`, `tiny1192` (curves of lines shorter than a
/// pixel) and `tie1192` (lines and curves that start exactly diagonally,
/// with solid pens too).
const DASHES: [&str; 3] = [include_str!("../../testdata/caps1192-dash-windows.txt"), include_str!("../../testdata/caps1192-tiny-windows.txt"), include_str!("../../testdata/caps1192-tie-windows.txt")];

/// One `dash1192` case.
struct Dashed {
    head: String,
    setup: String,
    /// ExtCreatePen's style, width and PS_USERSTYLE entries.
    style: u32,
    entries: Vec<u32>,
    width: u32,
    kind: String,
    points: Vec<(i32, i32)>,
    /// ExtCreatePen failed.
    no_pen: bool,
    path16: Vec<(i32, i32, u8)>,
    outline16: Vec<Vec<P16>>,
    /// What the calls drew where it is not the outline filled.
    drawn: Option<Pixels>,
    /// What StrokePath drew where it is not what the calls did.
    stroked: Option<Pixels>,
}

fn dashed() -> Vec<Dashed> {
    DASHES.iter().flat_map(|text| round(text)).collect()
}

fn round(text: &'static str) -> Vec<Dashed> {
    let mut out: Vec<Dashed> = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        if !l.starts_with(' ') {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (style, entries) = f[2].split_once(':').unwrap();
            out.push(Dashed {
                head: l.to_string(),
                setup: f[1].to_string(),
                style: u32::from_str_radix(style, 16).unwrap(),
                entries: if entries == "-" { Vec::new() } else { entries.split(',').map(|e| e.parse().unwrap()).collect() },
                width: f[3].parse().unwrap(),
                kind: f[4].to_string(),
                points: f[5..].iter().map(|s| pt(s)).collect(),
                no_pen: false,
                path16: Vec::new(),
                outline16: Vec::new(),
                drawn: None,
                stroked: None,
            });
            continue;
        }
        let case = out.last_mut().unwrap();
        let t = l.trim_start();
        if let Some(p) = t.strip_prefix("path16 ") {
            case.path16 = p
                .split_whitespace()
                .skip(1)
                .filter(|s| *s != "|")
                .map(|s| {
                    let v: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
                    (v[0], v[1], v[2] as u8)
                })
                .collect();
        } else if let Some(p) = t.strip_prefix("outline16 ") {
            case.outline16 = figures(p);
        } else if t.starts_with("pen failed") {
            case.no_pen = true;
        } else if t == "path differs" {
            case.drawn = Some(grid(&mut lines, '#'));
        } else if t == "stroke differs" {
            case.stroked = Some(grid(&mut lines, '#'));
        }
    }
    out
}

impl Dashed {
    /// ExtCreatePen of the case's pen (0 when it fails).
    fn pen(&self, dc: &mut Dc) -> u32 {
        for i in 0..3 {
            dc.m.write_u32(0x2000 + i * 4, 0);
        }
        for (i, e) in self.entries.iter().enumerate() {
            dc.m.write_u32(0x2100 + 4 * i as u32, *e);
        }
        let entries = if self.entries.is_empty() { 0 } else { 0x2100 };
        dc.call("ExtCreatePen", &[self.style, self.width, 0x2000, self.entries.len() as u32, entries])
    }

    /// A DC set up as the case's, its pen selected.
    fn dc(&self) -> Dc {
        let mut dc = Dc::canvas();
        let pen = self.pen(&mut dc);
        assert_ne!(pen, 0, "{}", self.head);
        dc.set_up(&self.setup, self.setup.starts_with("map"));
        dc.call("SelectObject", &[dc.hdc, pen]);
        dc
    }

    /// The case's calls.
    fn figure(&self, dc: &mut Dc) {
        let hdc = dc.hdc;
        for (i, &(x, y)) in self.points.iter().enumerate() {
            dc.m.write_u32(0x1000 + i as u32 * 8, x as u32);
            dc.m.write_u32(0x1004 + i as u32 * 8, y as u32);
        }
        let p: Vec<u32> = self.points.iter().flat_map(|&(x, y)| [x as u32, y as u32]).collect();
        let n = self.points.len();
        let lines = |dc: &mut Dc, range: core::ops::Range<usize>| {
            dc.call("MoveToEx", &[hdc, p[2 * range.start], p[2 * range.start + 1], 0]);
            for i in range.start + 1..range.end {
                dc.call("LineTo", &[hdc, p[2 * i], p[2 * i + 1]]);
            }
        };
        match self.kind.as_str() {
            "polyline" => drop(dc.call("Polyline", &[hdc, 0x1000, n as u32])),
            "polygon" => drop(dc.call("Polygon", &[hdc, 0x1000, n as u32])),
            "bezier" => drop(dc.call("PolyBezier", &[hdc, 0x1000, n as u32])),
            "closed" => {
                lines(dc, 0..n);
                dc.call("CloseFigure", &[hdc]);
            }
            "two" => {
                lines(dc, 0..n / 2);
                lines(dc, n / 2..n);
            }
            "lineto" => lines(dc, 0..n),
            "ellipse" => drop(dc.call("Ellipse", &[hdc, p[0], p[1], p[2], p[3]])),
            "roundrect" => drop(dc.call("RoundRect", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5]])),
            "arc" => drop(dc.call("Arc", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]])),
            "pie" => drop(dc.call("Pie", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]])),
            "chord" => drop(dc.call("Chord", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]])),
            other => panic!("figure {other}"),
        }
    }

}

/// WidenPath of Windows' own path of each case: every dash a figure of
/// its own, to the sixteenth (all 1472, the pens 1 to 13 wide, in
/// MM_TEXT, GM_ADVANCED, under world transforms and in mappings; 112 of
/// them the solid pens of the `tie1192` round).
#[test]
fn dashed_pens_widen_windows_paths_into_windows_dashes() {
    // setup: cases.
    let mut tally: BTreeMap<String, u32> = BTreeMap::new();
    for c in dashed().iter().filter(|c| !c.no_pen) {
        let mut dc = c.dc();
        let hdc = dc.hdc;
        dc.call("BeginPath", &[hdc]);
        dc.call("MoveToEx", &[hdc, 0, 0, 0]);
        dc.call("LineTo", &[hdc, 10, 10]);
        dc.call("EndPath", &[hdc]);
        dc.ctx.shared.borrow_mut().gdipath.paths.get_mut(&hdc).unwrap().points = c.path16.iter().map(|&(x, y, k)| (x as f32 / 16.0, y as f32 / 16.0, k)).collect();
        assert_eq!(dc.call("WidenPath", &[hdc]), 1, "{}", c.head);
        assert_eq!(dc.figures16(), c.outline16, "{}", c.head);
        *tally.entry(c.setup.clone()).or_default() += 1;
    }
    let tally: String = tally.iter().map(|(k, n)| format!("{k}: {n}\n")).collect();
    assert_eq!(tally, "advanced: 50\nmap1.25,1.5: 50\nmap2,2: 50\ntext: 1062\nworld0.5: 50\nworld1+0.25,0.5: 50\nworld1.5: 50\nworld1/16: 60\nworld2,1.25: 50\n", "setup: cases");
}

/// The calls themselves and StrokePath of their path, pixel by pixel:
/// Windows draws a geometric pen's figure as FillPath of WidenPath of it
/// (all 1398 cases of one call, the dashed pens and the solid ones of
/// the `tie1192` round, one pixel wide too), and the pattern starts
/// again with each LineTo.
///
/// Not Windows' yet: Arc, Chord and Pie where OTW's arc is sixteenths
/// off Windows' (#1193: the dashes then start and end elsewhere), and
/// Polygon in GM_ADVANCED between points that are not whole pixels,
/// which OTW draws between whole ones (#1232).
#[test]
fn dashed_pens_draw_as_windows_does() {
    // kind: cases, drawn right, StrokePath right.
    let mut tally: BTreeMap<String, [u32; 3]> = BTreeMap::new();
    for c in dashed().iter().filter(|c| !c.no_pen) {
        let outline = pixels_of(&c.outline16, true);
        let drawn = c.drawn.as_ref().unwrap_or(&outline);
        let stroked = c.stroked.as_ref().unwrap_or(drawn);
        // One call's drawing is its outline's; StrokePath's always is.
        assert_eq!(c.drawn.is_some(), matches!(c.kind.as_str(), "closed" | "lineto"), "{}", c.head);
        assert_eq!(*stroked, outline, "{}", c.head);
        let mut dc = c.dc();
        let hdc = dc.hdc;
        let advanced = c.setup.starts_with("world") || c.setup == "advanced";
        let solid = if c.style & 0xF != 0 { "" } else { " solid" };
        let t = tally.entry(format!("{}{}{solid}", c.kind, if advanced { " advanced" } else { "" })).or_default();
        t[0] += 1;
        c.figure(&mut dc);
        t[1] += u32::from(dc.pixels().0 == *drawn);
        dc.clear();
        dc.call("BeginPath", &[hdc]);
        c.figure(&mut dc);
        dc.call("EndPath", &[hdc]);
        assert_eq!(dc.call("StrokePath", &[hdc]), 1);
        t[2] += u32::from(dc.pixels().0 == *stroked);
    }
    assert_eq!(
        table(&tally),
        "arc: 14 12 12\nbezier: 256 256 256\nbezier advanced: 60 60 60\nbezier solid: 112 112 112\nchord: 14 3 3\nclosed: 60 60 60\nellipse: 172 172 172\nellipse advanced: 50 50 50\nellipse solid: 28 28 28\nlineto: 14 14 14\npie: 14 12 12\npolygon: 48 48 48\npolygon advanced: 60 10 60\npolyline: 294 294 294\npolyline advanced: 140 140 140\npolyline solid: 84 84 84\nroundrect: 38 38 38\ntwo: 14 14 14\n",
        "kind: cases, drawn, StrokePath"
    );
}

/// ExtCreatePen makes no geometric PS_ALTERNATE pen (ERROR_INVALID_PARAMETER).
#[test]
fn a_geometric_pen_does_not_alternate() {
    let none: Vec<Dashed> = dashed().into_iter().filter(|c| c.no_pen).collect();
    assert_eq!(none.len(), 10);
    for c in none {
        assert_eq!(c.style & 0xF000F, 0x10008, "{}", c.head);
        let mut dc = Dc::canvas();
        assert_eq!(c.pen(&mut dc), 0, "{}", c.head);
        assert_eq!(dc.ctx.shared.borrow().last_error, 87, "{}", c.head);
    }
}
