//! Paths, WidenPath and wide pens' shapes against Windows (#1102): the
//! `caps1032b` join round's closed shapes (testdata/caps1032b-shapes) and
//! the `caps1102` rounds (testdata/caps1102-shape, -box and -mode), made
//! on OTW through the API, and Rectangle's own round `caps1196`
//! (testdata/caps1196-rect, #1196), compared in sixteenths of a pixel and
//! pixel by pixel. What is not yet Windows' is counted, so a change that
//! moves a count shows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;
use std::collections::{BTreeMap, BTreeSet};

const SHAPES: &str = include_str!("../testdata/caps1032b-shapes-windows.txt");
const ROUND: &str = include_str!("../testdata/caps1102-shape-windows.txt");
const BOXES: &str = include_str!("../testdata/caps1102-box-windows.txt");
const MODES: &str = include_str!("../testdata/caps1102-mode-windows.txt");
/// The `caps1195` rounds (#1195): square caps at the ends of arcs,
/// Béziers and lines, and a Bézier ending along an edge of its pen.
/// The `caps1196` round (#1196): Rectangle with wide pens.
const RECTS: &str = include_str!("../testdata/caps1196-rect-windows.txt");
const CAPS: [&str; 3] = [include_str!("../testdata/caps1195-cap-windows.txt"), include_str!("../testdata/caps1195-arc-windows.txt"), include_str!("../testdata/caps1195-tiny-windows.txt")];
/// The probe's canvas, and where the tests keep theirs.
const SIZE: i32 = 64;
const BMI: u32 = 0x00F0_0000;
const BITS: u32 = 0x00F0_0100;

type Pixels = BTreeSet<(i32, i32)>;

fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// One measured figure: its head's words and the lines under it.
pub(super) struct Case {
    pub head: String,
    /// `text`, `clockwise`, `advanced`, `world…`, `map…`.
    pub setup: String,
    pub pen: String,
    pub width: u32,
    pub figure: String,
    pub points: Vec<(i32, i32)>,
    /// GetPath of the call's path, with types.
    pub path16: Option<Vec<(i32, i32, u8)>>,
    pub flat16: Option<Vec<Vec<P16>>>,
    pub outline16: Vec<Vec<P16>>,
    /// The pen's pixels, where the file has them.
    pub grid: Option<BTreeSet<(i32, i32)>>,
    /// FillPath (ALTERNATE) of the widened path.
    pub alternate: Option<BTreeSet<(i32, i32)>>,
    /// The call with a grey brush: the pen's pixels and the brush's.
    pub brushed: Option<(BTreeSet<(i32, i32)>, BTreeSet<(i32, i32)>)>,
    pub strokefill_same: bool,
    /// StrokeAndFillPath's pixels where they are not the call's.
    pub strokefill: Option<(Pixels, Pixels)>,
    pub path_same: bool,
}

fn pt(s: &str) -> (i32, i32) {
    let mut f = s.split(',');
    (f.next().unwrap().parse().unwrap(), f.next().unwrap().parse().unwrap())
}

fn figures(s: &str) -> Vec<Vec<P16>> {
    s.split('|').map(|f| f.split_whitespace().filter(|t| t.contains(',')).map(pt).collect()).collect()
}

/// A grid's rows after a `box L T R B` line: the pixels of `mark`.
fn grid<'a>(lines: &mut core::iter::Peekable<impl Iterator<Item = &'a str>>, mark: char) -> BTreeSet<(i32, i32)> {
    let mut out = BTreeSet::new();
    let mut left = 0;
    while let Some(l) = lines.peek() {
        let t = l.trim_start();
        if let Some(b) = t.strip_prefix("box ") {
            left = b.split_whitespace().next().unwrap().parse().unwrap();
        } else if let Some((y, row)) = t.split_once(' ').filter(|(y, _)| y.parse::<i32>().is_ok()) {
            let y: i32 = y.parse().unwrap();
            out.extend(row.chars().enumerate().filter(|c| c.1 == mark).map(|(k, _)| (left + k as i32, y)));
        } else if t != "(nothing)" {
            break;
        }
        lines.next();
    }
    out
}

pub(super) fn cases(text: &'static str) -> Vec<Case> {
    let mut out: Vec<Case> = Vec::new();
    let mut lines = text.lines().peekable();
    let mut other = false;
    while let Some(l) = lines.next() {
        // A figure of another kind (`sq1195`: see `sixteenths`).
        if l.starts_with("sq") || (other && l.starts_with(' ')) {
            other = true;
            continue;
        }
        other = false;
        if !l.starts_with(' ') {
            let f: Vec<&str> = l.split_whitespace().collect();
            // `shape1102 SETUP PEN W FIGURE P…` or `FIGURE PEN W P…`.
            let (setup, pen, width, figure, rest) = if f[0] == "shape1102" { (f[1], f[2], f[3], f[4], &f[5..]) } else { ("text", f[1], f[2], f[0], &f[3..]) };
            let mut case = Case {
                head: l.to_string(),
                setup: setup.to_string(),
                pen: pen.to_string(),
                width: width.parse().unwrap(),
                figure: figure.to_string(),
                points: rest.iter().map(|s| pt(s)).collect(),
                path16: None,
                flat16: None,
                outline16: Vec::new(),
                grid: None,
                alternate: None,
                brushed: None,
                strokefill_same: false,
                strokefill: None,
                path_same: false,
            };
            if lines.peek().is_some_and(|n| n.trim_start().starts_with("box ")) {
                case.grid = Some(grid(&mut lines, '#'));
            }
            out.push(case);
            continue;
        }
        let case = out.last_mut().unwrap();
        let t = l.trim_start();
        if let Some(p) = t.strip_prefix("path16 ") {
            case.path16 = Some(
                p.split_whitespace()
                    .skip(1)
                    .filter(|s| *s != "|")
                    .map(|s| {
                        let v: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
                        (v[0], v[1], v[2] as u8)
                    })
                    .collect(),
            );
        } else if let Some(p) = t.strip_prefix("flat16 ") {
            case.flat16 = Some(figures(p));
        } else if let Some(p) = t.strip_prefix("outline16 ") {
            case.outline16 = figures(p);
        } else if t == "path same" {
            case.path_same = true;
        } else if t == "path differs" {
            // The path's own grid follows.
            grid(&mut lines, '#');
        } else if t == "alternate" {
            case.alternate = Some(grid(&mut lines, '#'));
        } else if t == "brushed" {
            let mut copy = lines.clone();
            case.brushed = Some((grid(&mut copy, '#'), grid(&mut lines, '+')));
        } else if t == "strokefill same" {
            case.strokefill_same = true;
        } else if t == "strokefill differs" {
            let mut copy = lines.clone();
            case.strokefill = Some((grid(&mut copy, '#'), grid(&mut lines, '+')));
        }
    }
    out
}

pub(super) struct Dc {
    pub ctx: ApiContext,
    pub m: Sparse,
    pub hdc: u32,
    /// The canvas's width and height.
    pub size: i32,
}

impl Dc {
    pub fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        call(&self.ctx, &mut self.m, name, args)
    }

    /// A memory DC on a white canvas the probe's size, a null brush in it.
    pub fn canvas() -> Dc {
        Dc::sized(SIZE)
    }

    /// The same on a canvas `size` wide and high.
    pub fn sized(size: i32) -> Dc {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let hdc = call(&ctx, &mut m, "CreateCompatibleDC", &[0]);
        let mut bmi: Vec<u8> = [40u32, size as u32, (-size) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
        bmi.extend(1u16.to_le_bytes());
        bmi.extend(32u16.to_le_bytes());
        bmi.extend([0u8; 24]);
        m.write_bytes(BMI, &bmi);
        let bitmap = call(&ctx, &mut m, "CreateDIBSection", &[hdc, BMI, 0, BITS, 0, 0]);
        call(&ctx, &mut m, "SelectObject", &[hdc, bitmap]);
        let mut dc = Dc { ctx, m, hdc, size };
        dc.clear();
        dc.brush(None);
        dc
    }

    pub fn clear(&mut self) {
        let bits = self.m.read_u32(BITS).unwrap();
        self.m.write_bytes(bits, &vec![0xFF; (self.size * self.size * 4) as usize]);
    }

    /// The black pixels (the pen's) and the grey ones (the brush's).
    pub fn pixels(&mut self) -> (Pixels, Pixels) {
        let bits = self.m.read_u32(BITS).unwrap();
        let bytes = self.m.read_bytes(bits, (self.size * self.size * 4) as usize).unwrap();
        let (mut pen, mut brush) = (Pixels::new(), Pixels::new());
        for (i, pixel) in bytes.chunks_exact(4).enumerate() {
            let at = (i as i32 % self.size, i as i32 / self.size);
            match pixel[0] {
                0 => {
                    pen.insert(at);
                }
                0x80 => {
                    brush.insert(at);
                }
                _ => {}
            }
        }
        (pen, brush)
    }

    /// A grey brush, a black one, or none.
    pub fn brush(&mut self, color: Option<u32>) {
        let brush = match color {
            Some(0) => self.call("GetStockObject", &[4]),
            Some(c) => self.call("CreateSolidBrush", &[c]),
            None => self.call("GetStockObject", &[5]),
        };
        self.call("SelectObject", &[self.hdc, brush]);
    }

    /// A DC set up as the case's: its mapping or transform, its arc
    /// direction and its pen.
    pub fn new(c: &Case) -> Dc {
        let mut dc = Dc::canvas();
        let hdc = dc.hdc;
        // ExtCreatePen's LOGBRUSH: solid black.
        for i in 0..3 {
            dc.m.write_u32(0x2000 + i * 4, 0);
        }
        const GEOMETRIC: u32 = 0x10000;
        let pen = match c.pen.as_str() {
            "pen" => dc.call("CreatePen", &[0, c.width, 0]),
            "inside" => dc.call("CreatePen", &[6, c.width, 0]),
            "cdash" => dc.call("CreatePen", &[1, c.width, 0]),
            other => {
                let style = match other {
                    "miter" => 0x200 | 0x2000,
                    "bevel" => 0x200 | 0x1000,
                    "roundj" => 0x200,
                    "square" => 0x100 | 0x2000,
                    "roundr" => 0,
                    "insidem" => 6 | 0x200 | 0x2000,
                    "insideb" => 6 | 0x200 | 0x1000,
                    "insidej" => 6,
                    "dash-flat" => 1 | 0x200 | 0x2000,
                    "dot-round" => 2,
                    "dashdot-square" => 3 | 0x100 | 0x1000,
                    _ => panic!("pen {other}"),
                };
                dc.call("ExtCreatePen", &[GEOMETRIC | style, c.width, 0x2000, 0, 0])
            }
        };
        assert_ne!(pen, 0, "{}", c.head);
        dc.set_up(&c.setup, c.setup.starts_with("map") || c.pen.contains('-'));
        dc.call("SelectObject", &[hdc, pen]);
        dc
    }

    /// The probe's setup `setup` on the DC: its mapping or transform and
    /// its arc direction; `transformed` for a DC whose world transform
    /// had been set before.
    pub fn set_up(&mut self, setup: &str, transformed: bool) {
        let dc = self;
        let hdc = dc.hdc;
        let world = |x: [f32; 6]| Some(x);
        let (xform, map, clockwise) = match setup {
            "text" => (None, None, false),
            "clockwise" => (None, None, true),
            "advanced" => (world([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), None, false),
            "world1.5" => (world([1.5, 0.0, 0.0, 1.5, 0.0, 0.0]), None, false),
            "world1+0.25,0.5" => (world([1.0, 0.0, 0.0, 1.0, 0.25, 0.5]), None, false),
            "world2,1.25" => (world([2.0, 0.0, 0.0, 1.25, 0.0, 0.0]), None, false),
            "world1.25+0.375,0.625" => (world([1.25, 0.0, 0.0, 1.25, 0.375, 0.625]), None, false),
            "rot30" => (world([0.866025, 0.5, -0.5, 0.866025, 16.0, 0.0]), None, false),
            "map1.25,1.5" => (None, Some((4, 4, 5, 6)), false),
            "world0.5" => (world([0.5, 0.0, 0.0, 0.5, 0.0, 0.0]), None, false),
            "world1/16" => (world([1.0 / 16.0, 0.0, 0.0, 1.0 / 16.0, 0.0, 0.0]), None, false),
            "map2,2" => (None, Some((1, 1, 2, 2)), false),
            other => panic!("setup {other}"),
        };
        // The probe drew these on a DC whose world transform had been
        // set before (its earlier setups): such a DC keeps a shape's
        // right and bottom edges back in GM_COMPATIBLE.
        if transformed {
            dc.call("SetGraphicsMode", &[hdc, 2]);
            for (i, v) in [1.5f32, 0.0, 0.0, 1.5, 0.0, 0.0].iter().enumerate() {
                dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
            }
            assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
            assert_eq!(dc.call("ModifyWorldTransform", &[hdc, 0, 1]), 1);
            dc.call("SetGraphicsMode", &[hdc, 1]);
        }
        if let Some(x) = xform {
            dc.call("SetGraphicsMode", &[hdc, 2]);
            for (i, v) in x.iter().enumerate() {
                dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
            }
            assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
        }
        if let Some((wx, wy, vx, vy)) = map {
            dc.call("SetMapMode", &[hdc, 8]);
            dc.call("SetWindowExtEx", &[hdc, wx, wy, 0]);
            dc.call("SetViewportExtEx", &[hdc, vx, vy, 0]);
        }
        if clockwise {
            dc.call("SetArcDirection", &[hdc, 2]);
        }
    }

    /// The case's drawing call.
    pub fn figure(&mut self, c: &Case) {
        let hdc = self.hdc;
        for (i, &(x, y)) in c.points.iter().enumerate() {
            self.m.write_u32(0x1000 + i as u32 * 8, x as u32);
            self.m.write_u32(0x1004 + i as u32 * 8, y as u32);
        }
        let p: Vec<u32> = c.points.iter().flat_map(|&(x, y)| [x as u32, y as u32]).collect();
        let n = c.points.len() as u32;
        match c.figure.as_str() {
            "ellipse" => self.call("Ellipse", &[hdc, p[0], p[1], p[2], p[3]]),
            "rectangle" => self.call("Rectangle", &[hdc, p[0], p[1], p[2], p[3]]),
            "roundrect" => self.call("RoundRect", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5]]),
            "arc" => self.call("Arc", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]]),
            "chord" => self.call("Chord", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]]),
            "pie" => self.call("Pie", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]]),
            "arcto" => {
                self.call("MoveToEx", &[hdc, p[8], p[9], 0]);
                self.call("ArcTo", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]])
            }
            "bezier" => self.call("PolyBezier", &[hdc, 0x1000, n]),
            "polyline" => self.call("Polyline", &[hdc, 0x1000, n]),
            "polygon" | "diamond" => self.call("Polygon", &[hdc, 0x1000, n]),
            other => panic!("figure {other}"),
        };
    }

    pub fn path(&mut self, c: &Case) {
        self.call("BeginPath", &[self.hdc]);
        self.figure(c);
        self.call("EndPath", &[self.hdc]);
    }

    /// The DC's path in sixteenths, with types.
    pub fn points16(&self) -> Vec<(i32, i32, u8)> {
        let shared = self.ctx.shared.borrow();
        shared.gdipath.paths[&self.hdc].points.iter().map(|&(x, y, k)| (point16((x, y)).0, point16((x, y)).1, k)).collect()
    }

    pub fn figures16(&self) -> Vec<Vec<P16>> {
        let mut out: Vec<Vec<P16>> = Vec::new();
        for (x, y, k) in self.points16() {
            if k == PT_MOVETO {
                out.push(Vec::new());
            }
            out.last_mut().unwrap().push((x, y));
        }
        out
    }
}

fn all() -> Vec<Case> {
    let mut v = cases(SHAPES);
    v.extend(cases(ROUND));
    v
}

fn pixels_of(figures: &[Vec<P16>], winding: bool) -> Pixels {
    fixed::fill_rule(figures, winding).iter().flat_map(|&(y, a, b)| (a..b).map(move |x| (x, y))).filter(|p| (0..SIZE).contains(&p.0) && (0..SIZE).contains(&p.1)).collect()
}

/// A tally as lines of `key: counts`.
fn table<const N: usize>(tally: &BTreeMap<String, [u32; N]>) -> String {
    tally.iter().map(|(k, t)| format!("{k}: {}\n", t.iter().map(u32::to_string).collect::<Vec<_>>().join(" "))).collect()
}

/// The paths the calls make, in sixteenths with their types, and what
/// FlattenPath makes of them: every one is Windows' (arcs since #1193,
/// built as `arc` says).
#[test]
fn the_calls_paths_and_their_flattening_are_windows_sixteenths() {
    // figure: cases, paths that are Windows', flattened ones that are.
    let mut tally: BTreeMap<String, [u32; 3]> = BTreeMap::new();
    for c in cases(ROUND) {
        let (path16, flat16) = (c.path16.as_ref().unwrap(), c.flat16.as_ref().unwrap());
        let mut dc = Dc::new(&c);
        dc.path(&c);
        let t = tally.entry(c.figure.clone()).or_default();
        t[0] += 1;
        let same = dc.points16() == *path16;
        t[1] += u32::from(same);
        if !same {
            assert!(matches!(c.figure.as_str(), "arc" | "arcto" | "chord" | "pie"), "{}", c.head);
            let near = dc.points16().iter().zip(path16).all(|(a, b)| a.2 == b.2 && (a.0 - b.0).abs() <= 3 && (a.1 - b.1).abs() <= 3);
            assert!(near && dc.points16().len() == path16.len(), "{}: {:?}, Windows {path16:?}", c.head, dc.points16());
        }
        assert_eq!(dc.call("FlattenPath", &[dc.hdc]), 1);
        let flat: Vec<Vec<P16>> = dc.figures16();
        t[2] += u32::from(flat == *flat16);
        assert!(!same || flat == *flat16, "{}: flattened {flat:?}, Windows {flat16:?}", c.head);
    }
    assert_eq!(table(&tally), "arc: 48 48 48\narcto: 48 48 48\nbezier: 54 54 54\nchord: 48 48 48\nellipse: 78 78 78\npie: 48 48 48\npolyline: 8 8 8\nroundrect: 48 48 48\n", "figure: cases, paths, flattened");
}

/// GetPath gives the path's sixteenths through a mapping of 16 to 1, as
/// the probe read them, and whole points rounded halves up without one.
#[test]
fn get_path_reads_the_sixteenths_back_through_a_mapping() {
    let all = cases(ROUND);
    let c = all.iter().find(|c| c.head == "shape1102 world1.5 pen 3 ellipse 6,7 26,22").unwrap();
    let mut dc = Dc::new(c);
    dc.path(c);
    let hdc = dc.hdc;
    let read = |dc: &mut Dc| -> Vec<(i32, i32, u8)> {
        let n = dc.call("GetPath", &[hdc, 0, 0, 0]);
        dc.call("GetPath", &[hdc, 0x6000, 0x9000, n]);
        let kinds = dc.m.read_bytes(0x9000, n as usize).unwrap();
        (0..n).map(|i| (dc.m.read_u32(0x6000 + i * 8).unwrap() as i32, dc.m.read_u32(0x6004 + i * 8).unwrap() as i32, kinds[i as usize])).collect()
    };
    dc.call("ModifyWorldTransform", &[hdc, 0, 1]);
    let whole = read(&mut dc);
    dc.call("SetMapMode", &[hdc, 8]);
    dc.call("SetWindowExtEx", &[hdc, 16, 16, 0]);
    dc.call("SetViewportExtEx", &[hdc, 1, 1, 0]);
    let path16 = c.path16.clone().unwrap();
    assert_eq!(read(&mut dc), path16);
    let halves_up: Vec<(i32, i32, u8)> = path16.iter().map(|&(x, y, k)| ((x + 8).div_euclid(16), (y + 8).div_euclid(16), k)).collect();
    assert_eq!(whole, halves_up);
    assert!(path16.iter().any(|p| p.0.rem_euclid(16) == 8 || p.1.rem_euclid(16) == 8), "a half to round");
}

/// WidenPath of Windows' own paths (OTW's for the older round, which
/// has none): the outline point for point, or at least the same pixels.
/// Windows' outline filled is what it drew with the pen, and filled
/// ALTERNATE what its FillPath made of it.
#[test]
fn widen_path_makes_windows_outlines_of_windows_paths() {
    // pen: cases, outlines that are Windows', others with its pixels, wrong.
    let mut tally: BTreeMap<String, [u32; 4]> = BTreeMap::new();
    for c in all() {
        let mut dc = Dc::new(&c);
        dc.path(&c);
        if let Some(p) = &c.path16 {
            dc.ctx.shared.borrow_mut().gdipath.paths.get_mut(&dc.hdc).unwrap().points = p.iter().map(|&(x, y, k)| (x as f32 / 16.0, y as f32 / 16.0, k)).collect();
        }
        assert_eq!(dc.call("WidenPath", &[dc.hdc]), 1, "{}", c.head);
        let mine = dc.figures16();
        let windows = pixels_of(&c.outline16, true);
        let t = tally.entry(c.pen.clone()).or_default();
        t[0] += 1;
        if mine == c.outline16 {
            t[1] += 1;
        } else if pixels_of(&mine, true) == windows {
            t[2] += 1;
        } else {
            t[3] += 1;
        }
        // Windows' own numbers agree with each other under OTW's fill.
        match &c.grid {
            Some(grid) if c.path_same => assert_eq!(windows, *grid, "{}", c.head),
            Some(_) => {}
            None => assert!(c.path_same, "{}", c.head),
        }
        if let Some(alternate) = &c.alternate {
            assert_eq!(pixels_of(&c.outline16, false), *alternate, "{}", c.head);
        }
    }
    assert_eq!(table(&tally), "bevel: 47 47 0 0\ndash-flat: 6 6 0 0\ndashdot-square: 6 6 0 0\ndot-round: 6 6 0 0\ninside: 57 57 0 0\nmiter: 132 132 0 0\npen: 132 132 0 0\nroundj: 47 47 0 0\nsquare: 47 47 0 0\n", "pen: cases, exact, same pixels, wrong");
}

/// The calls themselves, StrokePath and StrokeAndFillPath with a wide
/// pen, pixel by pixel against what Windows drew.
///
/// A closed shape with a brush, and StrokeAndFillPath, widen the path
/// flattened, which makes the pen a few pixels larger than without a
/// brush (#1194; `brush` has more of it). (Rectangle, not its widened
/// path with an old-style or PS_INSIDEFRAME pen: all 30 here are
/// Windows' pixels, #1196.)
#[test]
fn wide_pens_draw_shapes_and_paths_as_windows_does() {
    // pen: cases, drawn right, StrokePath right; with a brush: cases,
    // drawn right, StrokeAndFillPath right.
    let mut tally: BTreeMap<String, [u32; 6]> = BTreeMap::new();
    for c in all() {
        let measured = c.path16.is_some();
        let pen = match &c.grid {
            Some(grid) => grid.clone(),
            None => pixels_of(&c.outline16, true),
        };
        let mut dc = Dc::new(&c);
        let hdc = dc.hdc;
        let t = tally.entry(c.pen.clone()).or_default();
        t[0] += 1;
        dc.figure(&c);
        t[1] += u32::from(dc.pixels().0 == pen);
        if measured {
            dc.clear();
            dc.path(&c);
            assert_eq!(dc.call("StrokePath", &[hdc]), 1);
            t[2] += u32::from(dc.pixels().0 == pen);
        }
        let Some(brushed) = &c.brushed else { continue };
        t[3] += 1;
        dc.clear();
        dc.brush(Some(0x80_8080));
        dc.call("SetPolyFillMode", &[hdc, 1]);
        dc.figure(&c);
        t[4] += u32::from(dc.pixels() == *brushed);
        dc.clear();
        dc.path(&c);
        assert_eq!(dc.call("StrokeAndFillPath", &[hdc]), 1);
        let windows = if c.strokefill_same { brushed } else { c.strokefill.as_ref().unwrap() };
        t[5] += u32::from(dc.pixels() == *windows);
    }
    assert_eq!(table(&tally), "bevel: 47 47 32 0 0 0\ndash-flat: 6 6 6 0 0 0\ndashdot-square: 6 6 6 0 0 0\ndot-round: 6 6 6 0 0 0\ninside: 57 57 32 0 0 0\nmiter: 132 132 117 8 8 8\npen: 132 132 117 8 8 8\nroundj: 47 47 32 0 0 0\nsquare: 47 47 32 0 0 0\n", "pen: cases, drawn, StrokePath; brushed cases, drawn, StrokeAndFillPath");
}

/// Pixels written as row runs, `Y0-Y1:X0-X1,X2-X3 …` (rows Y0 to Y1,
/// each with the same spans, all half open), `-` for none: how the
/// `caps1196` file keeps its pictures.
fn runs(s: &str) -> Pixels {
    let mut out = Pixels::new();
    for run in s.split_whitespace().filter(|r| *r != "-") {
        let (rows, spans) = run.split_once(':').unwrap();
        let (y0, y1) = rows.split_once('-').map(|(a, b)| (a.parse::<i32>().unwrap(), b.parse::<i32>().unwrap())).unwrap();
        for span in spans.split(',') {
            let (x0, x1) = span.split_once('-').map(|(a, b)| (a.parse::<i32>().unwrap(), b.parse::<i32>().unwrap())).unwrap();
            out.extend((y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))));
        }
    }
    out
}

/// One `rect1196` Rectangle: the case (its head) and what Windows drew:
/// the pen's pixels, the call's path, with a brush the pen's and the
/// brush's pixels, and StrokeAndFillPath's (None: the call's).
struct Rect1196 {
    case: Case,
    pen: Pixels,
    path16: Vec<(i32, i32, u8)>,
    brushed: Option<(Pixels, Pixels)>,
    strokefill: Option<(Pixels, Pixels)>,
}

fn rects1196() -> Vec<Rect1196> {
    let mut out: Vec<Rect1196> = Vec::new();
    for l in RECTS.lines() {
        if !l.starts_with(' ') {
            let head = cases(l).pop().unwrap();
            out.push(Rect1196 { case: head, pen: Pixels::new(), path16: Vec::new(), brushed: None, strokefill: None });
            continue;
        }
        let r = out.last_mut().unwrap();
        let t = l.trim_start();
        let (key, rest) = t.split_once(' ').unwrap_or((t, ""));
        match key {
            "pen" => r.pen = runs(rest),
            "path16" => {
                r.path16 = rest
                    .split_whitespace()
                    .skip(1)
                    .filter(|s| *s != "|")
                    .map(|s| {
                        let v: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
                        (v[0], v[1], v[2] as u8)
                    })
                    .collect()
            }
            "brushed" | "strokefill" if rest != "same" => {
                let (which, rest) = rest.split_once(' ').unwrap();
                let slot = if key == "brushed" { &mut r.brushed } else { &mut r.strokefill };
                let pair = slot.get_or_insert_with(Default::default);
                if which == "pen" {
                    pair.0 = runs(rest);
                } else {
                    pair.1 = runs(rest);
                }
            }
            _ => {}
        }
    }
    out
}

/// Rectangle with wide pens against Windows (#1196, testdata/caps1196
/// `rect1196`): 621 Rectangles of CreatePen's solid, dashed and
/// PS_INSIDEFRAME pens and ExtCreatePen's geometric ones (each join,
/// square and round caps, PS_INSIDEFRAME, dashed), 2 to 12 wide, in
/// boxes larger and smaller than the pen, given backwards, clockwise,
/// under world transforms (a turn among them) and in a mapping: the
/// pen's pixels, the call's path, with a brush the pen's and the
/// brush's pixels, and StrokeAndFillPath of the path.
///
/// Not Windows' yet: dashed geometric pens (#1192); under a turn, a
/// PS_INSIDEFRAME pen's corners a sixteenth off (#1234). A box a pixel
/// wide, a PS_INSIDEFRAME path that is a line or a point and CreatePen's
/// mitred corners under a turn are Windows' (#1235: a closed figure's
/// sides are the flat cap's for a mitred pen), and so is
/// StrokeAndFillPath under a turn, the path widened in sixteenths as
/// without one (#1233).
#[test]
fn rectangles_with_wide_pens_are_windows_pixels() {
    // setup pen: cases, drawn right, path right; brushed cases, drawn
    // right, StrokeAndFillPath right.
    let mut tally: BTreeMap<String, [u32; 6]> = BTreeMap::new();
    for r in rects1196() {
        let c = &r.case;
        let t = tally.entry(format!("{} {}", c.setup, c.pen)).or_default();
        let mut dc = Dc::new(c);
        let hdc = dc.hdc;
        t[0] += 1;
        dc.figure(c);
        t[1] += u32::from(dc.pixels().0 == r.pen);
        dc.path(c);
        t[2] += u32::from(dc.points16() == r.path16);
        dc.call("AbortPath", &[hdc]);
        let Some(brushed) = &r.brushed else { continue };
        t[3] += 1;
        dc.clear();
        dc.brush(Some(0x80_8080));
        dc.figure(c);
        t[4] += u32::from(dc.pixels() == *brushed);
        dc.clear();
        dc.path(c);
        assert_eq!(dc.call("StrokeAndFillPath", &[hdc]), 1);
        t[5] += u32::from(dc.pixels() == *r.strokefill.as_ref().unwrap_or(brushed));
    }
    let windows = concat!(
        "advanced inside: 4 4 4 2 2 2\nadvanced pen: 4 4 4 2 2 2\nadvanced roundj: 4 4 4 2 2 2\n",
        "clockwise inside: 4 4 4 2 2 2\nclockwise pen: 4 4 4 2 2 2\nclockwise roundj: 4 4 4 2 2 2\n",
        "map1.25,1.5 inside: 4 4 4 2 2 2\nmap1.25,1.5 pen: 4 4 4 2 2 2\nmap1.25,1.5 roundj: 4 4 4 2 2 2\n",
        "rot30 inside: 4 1 1 2 0 0\nrot30 pen: 4 4 4 2 2 2\nrot30 roundj: 4 4 4 2 2 2\n",
        "text bevel: 48 48 48 24 24 24\ntext cdash: 48 48 48 24 24 24\n",
        "text dash-flat: 3 0 3 3 0 3\ntext dashdot-square: 3 0 3 3 0 3\ntext dot-round: 3 0 3 3 0 3\n",
        "text inside: 48 48 48 24 24 24\ntext insideb: 48 48 48 24 24 24\ntext insidej: 48 48 48 24 24 24\ntext insidem: 48 48 48 24 24 24\n",
        "text miter: 48 48 48 24 24 24\ntext pen: 48 48 48 24 24 24\ntext roundj: 48 48 48 24 24 24\n",
        "text roundr: 48 48 48 24 24 24\ntext square: 48 48 48 24 24 24\n",
        "world1+0.25,0.5 inside: 4 4 4 2 2 2\nworld1+0.25,0.5 pen: 4 4 4 2 2 2\nworld1+0.25,0.5 roundj: 4 4 4 2 2 2\n",
        "world1.5 inside: 4 4 4 2 2 2\nworld1.5 pen: 4 4 4 2 2 2\nworld1.5 roundj: 4 4 4 2 2 2\n",
        "world2,1.25 inside: 4 4 4 2 2 2\nworld2,1.25 pen: 4 4 4 2 2 2\nworld2,1.25 roundj: 4 4 4 2 2 2\n",
    );
    assert_eq!(table(&tally), windows, "setup pen: cases, drawn, path; brushed cases, drawn, StrokeAndFillPath");
}

/// A head line's words and the lines under it, for the box round.
fn blocks(text: &'static str, round: &str) -> Vec<(Vec<&'static str>, Vec<&'static str>)> {
    let mut out: Vec<(Vec<&str>, Vec<&str>)> = Vec::new();
    let mut inside = false;
    for l in text.lines() {
        if !l.starts_with(' ') {
            inside = l.split_whitespace().next() == Some(round);
            if inside {
                out.push((l.split_whitespace().collect(), Vec::new()));
            }
        } else if inside {
            out.last_mut().unwrap().1.push(l);
        }
    }
    out
}

fn points_after(line: &str) -> Vec<Vec<P16>> {
    figures(line.trim_start().split_once(' ').unwrap().1.split_once(' ').map_or("", |r| r.1))
}

/// The boxes of Ellipse, Rectangle, RoundRect and Pie in a path, and a
/// Polyline's points, in eleven GM_COMPATIBLE mappings with a thin, a
/// wide and a PS_INSIDEFRAME pen: whole pixels less the right and bottom
/// edge, a PS_INSIDEFRAME pen's moved in.
#[test]
fn shapes_in_a_mapping_keep_windows_boxes() {
    let maps: BTreeMap<&str, [i32; 6]> = [
        ("x2y2", [1, 1, 2, 2, 0, 0]),
        ("x2y3", [1, 1, 2, 3, 0, 0]),
        ("x1.5", [2, 2, 3, 3, 0, 0]),
        ("x1.25", [4, 4, 5, 5, 0, 0]),
        ("x0.75", [4, 4, 3, 3, 0, 0]),
        ("x0.5", [2, 2, 1, 1, 0, 0]),
        ("x4/3y3/2", [3, 2, 4, 3, 0, 0]),
        ("x2y-2", [1, 1, 2, -2, 0, 40]),
        ("x1.25y1.5", [4, 4, 5, 6, 0, 0]),
        ("x1.5org1", [2, 2, 3, 3, 1, 1]),
        ("x1", [1, 1, 1, 1, 0, 0]),
    ]
    .into_iter()
    .collect();
    // call: cases, paths that are Windows'.
    let mut tally: BTreeMap<String, [u32; 2]> = BTreeMap::new();
    for (head, lines) in blocks(BOXES, "box1102") {
        let mut dc = Dc::canvas();
        let hdc = dc.hdc;
        let pen = match head[2] {
            "thin" => dc.call("GetStockObject", &[7]),
            "wide3" => dc.call("CreatePen", &[0, 3, 0]),
            _ => dc.call("CreatePen", &[6, 3, 0]),
        };
        dc.call("SelectObject", &[hdc, pen]);
        let map = maps[head[1]];
        dc.call("SetMapMode", &[hdc, 8]);
        dc.call("SetWindowExtEx", &[hdc, map[0] as u32, map[1] as u32, 0]);
        dc.call("SetViewportExtEx", &[hdc, map[2] as u32, map[3] as u32, 0]);
        dc.call("SetWindowOrgEx", &[hdc, map[4] as u32, map[5] as u32, 0]);
        let ((l, t), (r, b)) = (pt(head[3]), pt(head[4]));
        let (lu, tu, ru, bu) = (l as u32, t as u32, r as u32, b as u32);
        for line in lines {
            let name = line.split_whitespace().next().unwrap();
            dc.call("BeginPath", &[hdc]);
            match name {
                "ellipse16" => dc.call("Ellipse", &[hdc, lu, tu, ru, bu]),
                "rectangle16" => dc.call("Rectangle", &[hdc, lu, tu, ru, bu]),
                "roundrect16" => dc.call("RoundRect", &[hdc, lu, tu, ru, bu, 6, 4]),
                "pie16" => dc.call("Pie", &[hdc, lu, tu, ru, bu, ru, tu + 1, lu + 1, bu]),
                "polyline16" => {
                    for (i, v) in [l, t, r, b].iter().enumerate() {
                        dc.m.write_u32(0x1000 + 4 * i as u32, *v as u32);
                    }
                    dc.call("Polyline", &[hdc, 0x1000, 2])
                }
                other => panic!("{other}"),
            };
            dc.call("EndPath", &[hdc]);
            let entry = tally.entry(name.to_string()).or_default();
            entry[0] += 1;
            entry[1] += u32::from(dc.figures16() == points_after(line));
        }
    }
    assert_eq!(table(&tally), "ellipse16: 132 132\npie16: 132 132\npolyline16: 132 132\nrectangle16: 132 132\nroundrect16: 132 132\n", "call: cases, exact");
}

/// Arcs of one box between twelve pairs of radials, counterclockwise,
/// clockwise and in GM_ADVANCED: the points Windows' path has.
#[test]
fn arcs_between_radials_are_windows_points() {
    // setup: arcs, exact ones, points, exact points.
    let mut tally: BTreeMap<String, [u32; 4]> = BTreeMap::new();
    for (head, lines) in blocks(BOXES, "arc1102") {
        let mut dc = Dc::canvas();
        let hdc = dc.hdc;
        match head[1] {
            "clockwise" => {
                dc.call("SetArcDirection", &[hdc, 2]);
            }
            "advanced" => {
                dc.call("SetGraphicsMode", &[hdc, 2]);
            }
            _ => {}
        }
        let (from, to) = (pt(head[4]), pt(head[5]));
        dc.call("BeginPath", &[hdc]);
        dc.call("Arc", &[hdc, 2, 3, 35, 32, from.0 as u32, from.1 as u32, to.0 as u32, to.1 as u32]);
        dc.call("EndPath", &[hdc]);
        let windows: Vec<P16> = lines[0].split_whitespace().skip(2).map(pt).collect();
        let mine: Vec<P16> = dc.points16().iter().map(|p| (p.0, p.1)).collect();
        assert_eq!(mine.len(), windows.len(), "{head:?}");
        let t = tally.entry(head[1].to_string()).or_default();
        t[0] += 1;
        t[1] += u32::from(mine == windows);
        t[2] += mine.len() as u32;
        t[3] += mine.iter().zip(&windows).filter(|(a, b)| a == b).count() as u32;
        for (a, b) in mine.iter().zip(&windows) {
            assert!((a.0 - b.0).abs() <= 3 && (a.1 - b.1).abs() <= 3, "{head:?}: {a:?}, Windows {b:?}");
        }
    }
    assert_eq!(table(&tally), "advanced: 12 12 117 117\nclockwise: 12 12 123 123\ntext: 12 12 117 117\n", "setup: arcs, exact, points, exact");
}

/// FillPath of the paths as the calls record them, in both fill modes.
#[test]
fn fill_path_fills_the_calls_paths_as_windows_does() {
    // setup and figure: cases, pictures that are Windows'.
    let mut tally: BTreeMap<String, [u32; 2]> = BTreeMap::new();
    let mut lines = BOXES.lines().peekable();
    while let Some(l) = lines.next() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.first() != Some(&"fill1102") {
            continue;
        }
        let c = Case {
            head: l.to_string(),
            setup: f[1].to_string(),
            pen: "pen".into(),
            width: 1,
            figure: f[3].to_string(),
            points: f[4..].iter().map(|s| pt(s)).collect(),
            path16: None,
            flat16: None,
            outline16: Vec::new(),
            grid: None,
            alternate: None,
            brushed: None,
            strokefill_same: false,
            strokefill: None,
            path_same: false,
        };
        lines.next();
        let windows = grid(&mut lines, '#');
        let mut dc = Dc::new(&c);
        let hdc = dc.hdc;
        dc.brush(Some(0));
        dc.call("SetPolyFillMode", &[hdc, if f[2] == "winding" { 2 } else { 1 }]);
        dc.call("BeginPath", &[hdc]);
        dc.figure(&c);
        if c.figure == "polyline" {
            // A second figure crossing the first.
            for (i, v) in [8, 24, 16, 4, 24, 24, 4, 11, 28, 11].iter().enumerate() {
                dc.m.write_u32(0x1000 + 4 * i as u32, *v);
            }
            dc.call("Polygon", &[hdc, 0x1000, 5]);
        }
        dc.call("EndPath", &[hdc]);
        assert_eq!(dc.call("FillPath", &[hdc]), 1);
        let t = tally.entry(format!("{} {}", f[1], f[3])).or_default();
        t[0] += 1;
        t[1] += u32::from(dc.pixels().0 == windows);
    }
    assert_eq!(tally.len(), 24);
    for (key, t) in &tally {
        assert_eq!(t, &[2, 2], "{key}");
    }
}

/// A DC whose world transform was ever set to something keeps a shape's
/// right and bottom edges in a path, back in GM_COMPATIBLE too; one
/// that was only in GM_ADVANCED, or was given the identity, does not.
#[test]
fn a_dc_whose_world_transform_was_set_keeps_a_paths_edges() {
    let mut seen = 0;
    for (head, lines) in blocks(MODES, "mode1102") {
        let mut dc = Dc::canvas();
        let hdc = dc.hdc;
        let xform = |dc: &mut Dc, scale: f32| {
            for (i, v) in [scale, 0.0, 0.0, scale, 0.0, 0.0].iter().enumerate() {
                dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
            }
        };
        let advanced = |dc: &mut Dc| {
            dc.call("SetGraphicsMode", &[hdc, 2]);
        };
        match head[1] {
            "fresh" => {}
            "advanced-back" | "advanced" => advanced(&mut dc),
            "advanced-identity-back" => {
                advanced(&mut dc);
                xform(&mut dc, 1.0);
                dc.call("SetWorldTransform", &[hdc, 0x2800]);
            }
            "advanced-scaled-back" | "scaled-back-maptext" | "scaled-back-savedc" => {
                advanced(&mut dc);
                xform(&mut dc, 1.5);
                dc.call("SetWorldTransform", &[hdc, 0x2800]);
                xform(&mut dc, 1.0);
                dc.call("SetWorldTransform", &[hdc, 0x2800]);
            }
            "modify-back" => {
                advanced(&mut dc);
                xform(&mut dc, 1.5);
                dc.call("ModifyWorldTransform", &[hdc, 0x2800, 2]);
                dc.call("ModifyWorldTransform", &[hdc, 0, 1]);
            }
            other => panic!("{other}"),
        }
        if head[1] != "advanced" {
            dc.call("SetGraphicsMode", &[hdc, 1]);
        }
        match head[1] {
            "scaled-back-maptext" => {
                dc.call("SetMapMode", &[hdc, 8]);
                dc.call("SetMapMode", &[hdc, 1]);
            }
            "scaled-back-savedc" => {
                dc.call("SaveDC", &[hdc]);
                dc.call("RestoreDC", &[hdc, -1i32 as u32]);
            }
            _ => {}
        }
        for (line, name) in lines.iter().zip(["Ellipse", "Rectangle"]) {
            dc.call("BeginPath", &[hdc]);
            dc.call(name, &[hdc, 6, 7, 26, 22]);
            dc.call("EndPath", &[hdc]);
            assert_eq!(dc.figures16(), points_after(line), "{} {name}", head[1]);
        }
        // The pixels: `NAME N: L T R B`, the count and the box (#1197).
        for line in &lines[2..] {
            let (name, rest) = line.trim().split_once(' ').unwrap();
            let (pen, brush, call) = match name {
                "rectangle-null-pen" => (8, 4, "Rectangle"),
                "rectangle-pen" => (7, 5, "Rectangle"),
                "ellipse-pen" => (7, 5, "Ellipse"),
                other => panic!("{other}"),
            };
            dc.clear();
            for object in [pen, brush] {
                let stock = dc.call("GetStockObject", &[object]);
                dc.call("SelectObject", &[hdc, stock]);
            }
            dc.call(call, &[hdc, 6, 7, 26, 22]);
            let (black, grey) = dc.pixels();
            let all: Pixels = black.union(&grey).copied().collect();
            let bounds = format!(
                "{}: {} {} {} {}",
                all.len(),
                all.iter().map(|p| p.0).min().unwrap(),
                all.iter().map(|p| p.1).min().unwrap(),
                all.iter().map(|p| p.0).max().unwrap() + 1,
                all.iter().map(|p| p.1).max().unwrap() + 1
            );
            assert_eq!(bounds, rest, "{} {name}", head[1]);
        }
        seen += 1;
    }
    assert_eq!(seen, 8);
}

/// The `sq1195` and `sqline1195` figures: a head, the path in sixteenths
/// and WidenPath's outline of it.
fn sixteenths(text: &'static str) -> Vec<(String, u32, Vec<(i32, i32, u8)>, Vec<Vec<P16>>)> {
    let mut out: Vec<(String, u32, Vec<(i32, i32, u8)>, Vec<Vec<P16>>)> = Vec::new();
    let mut mine = false;
    for l in text.lines() {
        if !l.starts_with(' ') {
            mine = l.starts_with("sq");
            if mine {
                out.push((l.to_string(), l.split_whitespace().nth(1).unwrap().parse().unwrap(), Vec::new(), Vec::new()));
            }
        } else if let (true, Some(p)) = (mine, l.trim_start().strip_prefix("path16 ")) {
            out.last_mut().unwrap().2 = p
                .split_whitespace()
                .skip(1)
                .map(|s| {
                    let v: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
                    (v[0], v[1], v[2] as u8)
                })
                .collect();
        } else if let (true, Some(p)) = (mine, l.trim_start().strip_prefix("outline16 ")) {
            out.last_mut().unwrap().3 = figures(p);
        }
    }
    out
}

/// WidenPath's outline of a path of sixteenths under a world transform
/// of 1/16, with a square-capped, mitred pen `width` pixels wide.
fn widened_sixteenths(width: u32, path: &[(i32, i32, u8)]) -> Vec<Vec<P16>> {
    let mut dc = Dc::canvas();
    let hdc = dc.hdc;
    for i in 0..3 {
        dc.m.write_u32(0x2000 + i * 4, 0);
    }
    dc.call("SetGraphicsMode", &[hdc, 2]);
    for (i, v) in [1.0f32 / 16.0, 0.0, 0.0, 1.0 / 16.0, 0.0, 0.0].iter().enumerate() {
        dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
    }
    assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
    let pen = dc.call("ExtCreatePen", &[0x10000 | 0x100 | 0x2000, 16 * width, 0x2000, 0, 0]);
    dc.call("SelectObject", &[hdc, pen]);
    dc.call("BeginPath", &[hdc]);
    dc.call("MoveToEx", &[hdc, 0, 0, 0]);
    dc.call("LineTo", &[hdc, 160, 160]);
    dc.call("EndPath", &[hdc]);
    dc.ctx.shared.borrow_mut().gdipath.paths.get_mut(&hdc).unwrap().points = path.iter().map(|&(x, y, k)| (x as f32 / 16.0, y as f32 / 16.0, k)).collect();
    assert_eq!(dc.call("WidenPath", &[hdc]), 1);
    dc.figures16()
}

/// WidenPath of Windows' path of the case.
fn widened_windows_path(c: &Case) -> Vec<Vec<P16>> {
    let mut dc = Dc::new(c);
    dc.path(c);
    if let Some(p) = &c.path16 {
        dc.ctx.shared.borrow_mut().gdipath.paths.get_mut(&dc.hdc).unwrap().points = p.iter().map(|&(x, y, k)| (x as f32 / 16.0, y as f32 / 16.0, k)).collect();
    }
    dc.call("WidenPath", &[dc.hdc]);
    dc.figures16()
}

/// The `caps1195` rounds, every outline to the sixteenth (#1195).
///
/// A square cap is half the pen's width out along its line, the line's
/// length counted in whole logical units: an arc's end, whose line is not
/// between whole pixels, has its cap nearer or further than half the
/// width (-54,-44 sixteenths count as 4 by 3 pixels: 0.87 of it), a line
/// shorter than a pixel each way has a flat cap, and the same points
/// under a world transform of 1/16 have every cap half the width out. A
/// Bézier that ends along an edge of its pen's polygon has its side at
/// the edge's end with the larger y, mirrored and backwards too.
#[test]
fn square_caps_and_a_curve_along_the_pens_edge_are_windows() {
    // setup and pen: cases.
    let mut tally: BTreeMap<String, [u32; 1]> = BTreeMap::new();
    for text in CAPS {
        for c in cases(text) {
            assert_eq!(widened_windows_path(&c), c.outline16, "{}", c.head);
            tally.entry(format!("{} {}", c.setup, c.pen)).or_default()[0] += 1;
        }
        for (head, width, path, outline) in sixteenths(text) {
            assert_eq!(widened_sixteenths(width, &path), outline, "{head}");
            tally.entry(head.split(' ').next().unwrap().to_string()).or_default()[0] += 1;
        }
    }
    assert_eq!(table(&tally), "advanced square: 34\nmap1.25,1.5 miter: 8\nmap1.25,1.5 pen: 8\nmap1.25,1.5 square: 8\nsq1195: 97\nsqline1195: 192\ntext square: 122\nworld1+0.25,0.5 square: 8\nworld1.5 square: 8\nworld2,1.25 square: 8\n", "setup and pen: cases");
}

mod brush;
mod dash;
mod null;
mod poly;
mod thin;
mod xf;

const MITERS: &str = include_str!("../testdata/caps1233-miter-windows.txt");

/// Polyline and Polygon with mitre-joined geometric pens through GDI
/// against Windows (#1233, testdata/caps1233 `miter1233`), in MM_TEXT and
/// in GM_ADVANCED under the probe's turns of 30 and 45 degrees about the
/// canvas's middle: the pixels the call drew and WidenPath's outline of
/// its path to the sixteenth. Under a turn a square cap's length counts
/// the line's logical units along the turned axes, and a Polygon and a
/// path are widened in sixteenths as without one.
///
/// Not Windows' yet: under a turn, pens 7 pixels wide and more (#1256), whose nib
/// (the flattened ellipse) turns with the transform; open polylines of a
/// round-capped mitred pen (#1257), whose round caps and joins take other side
/// points.
#[test]
fn mitred_polylines_turned_or_not_are_windows_pixels_and_outlines() {
    const FIGURES: [(&str, &[(u32, u32)]); 8] = [
        ("vee", &[(12, 44), (30, 14), (50, 40)]),
        ("zig", &[(8, 20), (26, 30), (36, 10), (54, 26)]),
        ("obtuse", &[(8, 40), (30, 30), (56, 28)]),
        ("sharp", &[(14, 50), (32, 12), (40, 50)]),
        ("steep", &[(20, 8), (28, 54), (44, 20)]),
        ("tri", &[(10, 12), (52, 22), (22, 52)]),
        ("quad", &[(30, 8), (54, 26), (36, 54), (10, 36)]),
        ("kite", &[(32, 6), (46, 32), (32, 58), (18, 32)]),
    ];
    // setup pen: cases, drawn right, the path right, WidenPath's outline
    // right.
    let mut tally: BTreeMap<String, [u32; 4]> = BTreeMap::new();
    let mut lines = MITERS.lines();
    while let Some(head) = lines.next() {
        let path16 = lines.next().unwrap().trim_start().strip_prefix("path16 ").unwrap();
        let outline16 = lines.next().unwrap().trim_start().strip_prefix("outline16 ").unwrap();
        let drawn = runs(lines.next().unwrap().trim_start().strip_prefix("pen ").unwrap());
        let f: Vec<&str> = head.split_whitespace().collect();
        let style: u32 = match f[2] {
            "miter" => 0x200 | 0x2000,
            "square" => 0x100 | 0x2000,
            _ => 0x2000,
        };
        let (name, points) = FIGURES.iter().find(|(n, _)| *n == f[4]).unwrap();
        let polygon = matches!(*name, "tri" | "quad" | "kite");
        let mut dc = Dc::canvas();
        let hdc = dc.hdc;
        for i in 0..3 {
            dc.m.write_u32(0x2000 + i * 4, 0);
        }
        let pen = dc.call("ExtCreatePen", &[0x10000 | style, f[3].parse().unwrap(), 0x2000, 0, 0]);
        dc.call("SelectObject", &[hdc, pen]);
        let deg: f64 = match f[1] {
            "rot30" => 30.0,
            "rot45" => 45.0,
            _ => 0.0,
        };
        if deg != 0.0 {
            // The probe's XFORM: a turn about 32,32 in floats.
            let (c, s) = (deg.to_radians().cos() as f32, deg.to_radians().sin() as f32);
            let (cd, sd) = (c as f64, s as f64);
            let x = [c, s, -s, c, (32.0 - 32.0 * cd + 32.0 * sd) as f32, (32.0 - 32.0 * sd - 32.0 * cd) as f32];
            for (i, v) in x.iter().enumerate() {
                dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
            }
            dc.call("SetGraphicsMode", &[hdc, 2]);
            assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
        }
        for (i, &(x, y)) in points.iter().enumerate() {
            dc.m.write_u32(0x1000 + i as u32 * 8, x);
            dc.m.write_u32(0x1004 + i as u32 * 8, y);
        }
        let draw = |dc: &mut Dc| dc.call(if polygon { "Polygon" } else { "Polyline" }, &[hdc, 0x1000, points.len() as u32]);
        let t = tally.entry(format!("{} {}", f[1], f[2])).or_default();
        t[0] += 1;
        draw(&mut dc);
        t[1] += u32::from(dc.pixels().0 == drawn);
        dc.call("BeginPath", &[hdc]);
        draw(&mut dc);
        dc.call("EndPath", &[hdc]);
        let mine: Vec<String> = dc.points16().iter().map(|p| format!("{},{},{}", p.0, p.1, p.2)).collect();
        t[2] += u32::from(mine.join(" ") == path16.split_once(' ').unwrap().1);
        assert_eq!(dc.call("WidenPath", &[hdc]), 1, "{head}");
        let windows: Vec<Vec<P16>> = outline16
            .split('|')
            .map(|s| {
                s.split_whitespace()
                    .filter(|t| t.contains(','))
                    .map(|t| {
                        let (x, y) = t.split_once(',').unwrap();
                        (x.parse().unwrap(), y.parse().unwrap())
                    })
                    .collect()
            })
            .collect();
        t[3] += u32::from(dc.figures16() == windows);
    }
    let windows = concat!(
        "rot30 miter: 64 48 64 48\nrot30 roundm: 64 24 64 17\nrot30 square: 64 48 64 48\n",
        "rot45 miter: 64 51 64 51\nrot45 roundm: 64 32 64 18\nrot45 square: 64 51 64 51\n",
        "text miter: 64 64 64 64\ntext roundm: 64 25 64 24\ntext square: 64 64 64 64\n",
    );
    assert_eq!(table(&tally), windows, "setup pen: cases, drawn, path, outline");
}
