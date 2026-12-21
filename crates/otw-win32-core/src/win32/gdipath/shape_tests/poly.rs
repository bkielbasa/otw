//! Polygon and PolyPolygon with wide geometric pens against Windows
//! (#1232): the `poly1232` round of scripts/windows-oracle/caps1032.c
//! (testdata/caps1232-poly, notes caps1232.md). Windows draws each as
//! FillPath of WidenPath of its path, whose points keep the sixteenths
//! a world transform puts them at, and with a brush as
//! StrokeAndFillPath of it, in the DC's fill mode (all 320 cases).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const POLYS: &str = include_str!("../../testdata/caps1232-poly-windows.txt");

/// One `poly1232` case.
struct Poly {
    head: String,
    setup: String,
    style: u32,
    width: u32,
    /// Each polygon's count of points (one for Polygon).
    counts: Vec<u32>,
    points: Vec<(i32, i32)>,
    winding: bool,
    path16: Vec<(i32, i32, u8)>,
    outline16: Vec<Vec<P16>>,
    /// What the call drew with a grey brush: the pen's pixels and the
    /// brush's.
    brushed: (Pixels, Pixels),
}

fn polys() -> Vec<Poly> {
    let mut out: Vec<Poly> = Vec::new();
    let mut lines = POLYS.lines().peekable();
    while let Some(l) = lines.next() {
        if !l.starts_with(' ') {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n = f.len();
            let points: Vec<(i32, i32)> = f[5..n - 1].iter().map(|s| pt(s)).collect();
            let counts = match f[4].strip_prefix("polypolygon:") {
                Some(c) => c.split(',').map(|v| v.parse().unwrap()).collect(),
                None => vec![points.len() as u32],
            };
            out.push(Poly {
                head: l.to_string(),
                setup: f[1].to_string(),
                style: u32::from_str_radix(f[2].split_once(':').unwrap().0, 16).unwrap(),
                width: f[3].parse().unwrap(),
                counts,
                points,
                winding: f[n - 1] == "winding",
                path16: Vec::new(),
                outline16: Vec::new(),
                brushed: (Pixels::new(), Pixels::new()),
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
        } else if t == "strokefill same" {
            let mut copy = lines.clone();
            case.brushed = (grid(&mut copy, '#'), grid(&mut lines, '+'));
        } else {
            // Windows' call drew its widened path in every case.
            assert!(matches!(t, "path same" | "stroke same"), "{}: {t}", case.head);
        }
    }
    out
}

impl Poly {
    /// A DC set up as the case's, its pen selected and its fill mode set.
    fn dc(&self) -> Dc {
        let mut dc = Dc::canvas();
        for i in 0..3 {
            dc.m.write_u32(0x2000 + i * 4, 0);
        }
        let pen = dc.call("ExtCreatePen", &[self.style, self.width, 0x2000, 0, 0]);
        assert_ne!(pen, 0, "{}", self.head);
        dc.set_up(&self.setup, self.setup.starts_with("map"));
        let hdc = dc.hdc;
        dc.call("SelectObject", &[hdc, pen]);
        dc.call("SetPolyFillMode", &[hdc, if self.winding { 2 } else { 1 }]);
        dc
    }

    /// The case's call.
    fn figure(&self, dc: &mut Dc) {
        for (i, &(x, y)) in self.points.iter().enumerate() {
            dc.m.write_u32(0x1000 + i as u32 * 8, x as u32);
            dc.m.write_u32(0x1004 + i as u32 * 8, y as u32);
        }
        let hdc = dc.hdc;
        if self.counts.len() == 1 {
            assert_eq!(dc.call("Polygon", &[hdc, 0x1000, self.counts[0]]), 1);
        } else {
            for (i, &n) in self.counts.iter().enumerate() {
                dc.m.write_u32(0x1800 + 4 * i as u32, n);
            }
            assert_eq!(dc.call("PolyPolygon", &[hdc, 0x1000, 0x1800, self.counts.len() as u32]), 1);
        }
    }
}

/// The calls with and without a brush, StrokePath and StrokeAndFillPath
/// of their paths, pixel by pixel, and the paths to the sixteenth.
#[test]
fn polygons_with_wide_pens_draw_their_widened_paths() {
    // kind: cases, drawn right, StrokePath right, brushed right,
    // StrokeAndFillPath right.
    let mut tally: BTreeMap<String, [u32; 5]> = BTreeMap::new();
    for c in polys() {
        let outline = pixels_of(&c.outline16, true);
        let mut dc = c.dc();
        let hdc = dc.hdc;
        dc.call("BeginPath", &[hdc]);
        c.figure(&mut dc);
        dc.call("EndPath", &[hdc]);
        assert_eq!(dc.points16(), c.path16, "{}", c.head);
        dc.call("AbortPath", &[hdc]);
        let advanced = c.setup.starts_with("world") || c.setup == "advanced";
        let kind = if c.counts.len() == 1 { "polygon" } else { "polypolygon" };
        let solid = if c.style & 0xF != 0 { "" } else { " solid" };
        let t = tally.entry(format!("{kind}{}{solid}", if advanced { " advanced" } else { "" })).or_default();
        t[0] += 1;
        c.figure(&mut dc);
        t[1] += u32::from(dc.pixels().0 == outline);
        dc.clear();
        dc.call("BeginPath", &[hdc]);
        c.figure(&mut dc);
        dc.call("EndPath", &[hdc]);
        assert_eq!(dc.call("StrokePath", &[hdc]), 1);
        t[2] += u32::from(dc.pixels().0 == outline);
        dc.brush(Some(0x80_8080));
        dc.clear();
        c.figure(&mut dc);
        t[3] += u32::from(dc.pixels() == c.brushed);
        dc.clear();
        dc.call("BeginPath", &[hdc]);
        c.figure(&mut dc);
        dc.call("EndPath", &[hdc]);
        assert_eq!(dc.call("StrokeAndFillPath", &[hdc]), 1);
        t[4] += u32::from(dc.pixels() == c.brushed);
    }
    assert_eq!(table(&tally), "polygon: 16 16 16 16 16\npolygon advanced: 48 48 48 48 48\npolygon advanced solid: 144 144 144 144 144\npolygon solid: 48 48 48 48 48\npolypolygon: 4 4 4 4 4\npolypolygon advanced: 12 12 12 12 12\npolypolygon advanced solid: 36 36 36 36 36\npolypolygon solid: 12 12 12 12 12\n", "kind: cases, drawn, StrokePath, brushed, StrokeAndFillPath");
}
