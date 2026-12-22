//! The null pen's Ellipse, RoundRect, Chord, Pie, Arc and ArcTo against
//! Windows (#1349): the scripts/windows-oracle/fill1349.c probe (notes
//! fill1349.md). testdata/fill1349-windows.txt has the brush's pixels of
//! 4312 calls with NULL_PEN (every ellipse 1..40 wide and high, larger
//! ones, round rectangles, chords and pies, in GM_COMPATIBLE and
//! GM_ADVANCED); testdata/fill1349-paths-windows.txt the paths the calls
//! make with NULL_PEN selected, in sixteenths, under six setups.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const PICTURES: &str = include_str!("../../testdata/fill1349-windows.txt");
const PATHS: &str = include_str!("../../testdata/fill1349-paths-windows.txt");

/// One line: `fill1349 SETUP SHAPE WAY ARGS: REST`.
struct Line<'a> {
    head: &'a str,
    setup: &'a str,
    shape: &'a str,
    args: Vec<i32>,
    rest: &'a str,
}

fn lines(text: &'static str) -> Vec<Line<'static>> {
    text.lines()
        .map(|l| {
            let (head, rest) = l.split_once(':').unwrap();
            let f: Vec<&str> = head.split_whitespace().collect();
            assert_eq!(f[0], "fill1349");
            Line { head, setup: f[1], shape: f[2], args: f[4..].iter().map(|v| v.parse().unwrap()).collect(), rest: rest.trim() }
        })
        .collect()
}

/// The probe's `set_up`, and NULL_PEN and a grey brush selected.
fn set_up(dc: &mut Dc, setup: &str) {
    let hdc = dc.hdc;
    let xform = |dc: &mut Dc, x: [f32; 6]| {
        for (i, v) in x.iter().enumerate() {
            dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
        }
        assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
    };
    match setup {
        "fresh" => {}
        "map15" => {
            // MM_ANISOTROPIC, 3 device units to 2.
            dc.call("SetMapMode", &[hdc, 8]);
            dc.call("SetWindowExtEx", &[hdc, 2, 2, 0]);
            dc.call("SetViewportExtEx", &[hdc, 3, 3, 0]);
        }
        _ => {
            dc.call("SetGraphicsMode", &[hdc, 2]);
            match setup {
                "adv" => {}
                "adv-scale2" => xform(dc, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
                "adv-mirror" => xform(dc, [-1.0, 0.0, 0.0, 1.0, 63.0, 0.0]),
                "adv-flip" => xform(dc, [1.0, 0.0, 0.0, -1.0, 0.0, 63.0]),
                "adv-turn" => xform(dc, [0.866_025_4, 0.5, -0.5, 0.866_025_4, 40.0, 0.0]),
                "back-moved" => {
                    xform(dc, [1.0, 0.0, 0.0, 1.0, 3.0, 2.0]);
                    xform(dc, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    dc.call("SetGraphicsMode", &[hdc, 1]);
                }
                other => panic!("setup {other}"),
            }
        }
    }
    let null_pen = dc.call("GetStockObject", &[8]);
    dc.call("SelectObject", &[hdc, null_pen]);
    dc.brush(Some(0x80_8080));
}

fn shape(dc: &mut Dc, l: &Line) {
    let name = match l.shape {
        "ellipse" => "Ellipse",
        "roundrect" => "RoundRect",
        "chord" => "Chord",
        "pie" => "Pie",
        "rectangle" => "Rectangle",
        "arc" => "Arc",
        "arcto" => "ArcTo",
        other => panic!("shape {other}"),
    };
    let mut call = vec![dc.hdc];
    call.extend(l.args.iter().map(|&v| v as u32));
    assert_eq!(dc.call(name, &call), 1, "{}", l.head);
}

/// The path each call makes with the null pen selected is Windows', to
/// the sixteenth: Ellipse, RoundRect, Arc, ArcTo, Chord and Pie in a box
/// a quarter of a pixel larger on every side than another pen's, and in
/// GM_COMPATIBLE (on a DC whose transform was never set) one more pixel
/// smaller right and bottom first, none at all when that leaves nothing;
/// the same box as another pen's under a turning transform; Rectangle's
/// path any pen's. Exact in `fresh`, `adv`, `adv-scale2`, `back-moved`
/// and `map15` (1596 paths), and for a flipped transform's arcs.
#[test]
fn the_null_pens_paths_are_windows_sixteenths() {
    // setup and shape: paths, those that are Windows'.
    let mut tally: BTreeMap<String, [u32; 2]> = BTreeMap::new();
    for l in lines(PATHS) {
        let mut dc = Dc::canvas();
        set_up(&mut dc, l.setup);
        dc.call("BeginPath", &[dc.hdc]);
        shape(&mut dc, &l);
        dc.call("EndPath", &[dc.hdc]);
        let mut f = l.rest.split_whitespace();
        let count: usize = f.next().unwrap().parse().unwrap();
        let windows: Vec<(i32, i32, u8)> = f
            .map(|p| {
                let v: Vec<i32> = p.split(',').map(|n| n.parse().unwrap()).collect();
                (v[0], v[1], v[2] as u8)
            })
            .collect();
        assert_eq!(windows.len(), count);
        let t = tally.entry(format!("{} {}", l.setup, l.shape)).or_default();
        t[0] += 1;
        let same = dc.points16() == windows;
        t[1] += u32::from(same);
        if !same && matches!(l.setup, "adv-mirror" | "adv-flip") && matches!(l.shape, "ellipse" | "roundrect" | "rectangle") {
            // The points are not Windows' there, with any pen; the box is.
            let bounds = |p: &[(i32, i32, u8)]| {
                let (xs, ys) = (p.iter().map(|q| q.0), p.iter().map(|q| q.1));
                (xs.clone().min(), ys.clone().min(), xs.max(), ys.max())
            };
            assert_eq!(bounds(&dc.points16()), bounds(&windows), "{}", l.head);
        }
    }
    // Not Windows' yet, with the null pen as with any other (#1350): a
    // turned transform's shapes (their box is turned as a whole there),
    // and a mirroring one's, whose points Windows starts on the other
    // side with control points a sixteenth off.
    let differ: Vec<String> = tally.iter().filter(|(_, t)| t[0] != t[1]).map(|(k, t)| format!("{k}: {} of {}", t[1], t[0])).collect();
    let known: Vec<String> = [
        ("adv-flip", &["ellipse", "rectangle", "roundrect"][..]),
        ("adv-mirror", &["arc", "arcto", "chord", "ellipse", "pie", "rectangle", "roundrect"][..]),
        ("adv-turn", &["arc", "arcto", "chord", "ellipse", "pie", "roundrect"][..]),
    ]
    .iter()
    .flat_map(|(setup, shapes)| shapes.iter().map(move |s| format!("{setup} {s}: 0 of 6")))
    .collect();
    assert_eq!(differ, known);
    assert_eq!(tally.values().map(|t| t[0]).sum::<u32>(), 1764);
}

/// The brush's pixels of every call with the null pen are Windows', and
/// so are FillPath's of the call's path made with the null pen, which on
/// Windows are the same pixels in all 4312 pictures (in GM_COMPATIBLE
/// the region CreateEllipticRgn makes of the ellipse's box).
#[test]
fn the_null_pens_fills_are_windows_pixels() {
    let mut differ: BTreeMap<String, u32> = BTreeMap::new();
    let mut canvases: BTreeMap<(&str, i32), Dc> = BTreeMap::new();
    let all = lines(PICTURES);
    assert_eq!(all.len(), 4312);
    for l in &all {
        let size = if l.args[..4].iter().all(|v| (0..SIZE - 2).contains(v)) { SIZE } else { 300 };
        let dc = canvases.entry((l.setup, size)).or_insert_with(|| {
            let mut dc = Dc::sized(size);
            set_up(&mut dc, l.setup);
            dc
        });
        let windows = runs(l.rest);
        dc.clear();
        shape(dc, l);
        let (pen, brush) = dc.pixels();
        assert!(pen.is_empty(), "{}", l.head);
        dc.clear();
        dc.call("BeginPath", &[dc.hdc]);
        shape(dc, l);
        dc.call("EndPath", &[dc.hdc]);
        dc.call("FillPath", &[dc.hdc]);
        let path = dc.pixels().1;
        if brush != windows || path != windows {
            eprintln!("differs: {} call {} path {} Windows {}", l.head, brush.len(), path.len(), windows.len());
            *differ.entry(format!("{} {}{}", l.setup, l.shape, if brush != windows { "" } else { " path" })).or_default() += 1;
        }
    }
    assert_eq!(differ, BTreeMap::new());
}
