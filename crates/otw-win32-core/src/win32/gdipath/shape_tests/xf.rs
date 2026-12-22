//! Ellipse, RoundRect, Chord, Pie, Rectangle, Arc and ArcTo under world
//! transforms that mirror, flip, turn, shear or scale unevenly, against
//! Windows (#1350): the scripts/windows-oracle/fill1349.c probe's `xf`
//! mode (notes fill1349.md). testdata/fill1349-xf-windows.txt has the
//! paths the calls make in GM_ADVANCED, in sixteenths, with the cosmetic
//! pen selected, and with NULL_PEN where that path is not the cosmetic
//! pen's; each setup also with AD_CLOCKWISE (`-cw`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const PATHS: &str = include_str!("../../testdata/fill1349-xf-windows.txt");

/// The probe's transforms.
fn xform(setup: &str) -> [f32; 6] {
    match setup {
        "adv-id" => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        "adv-mirror" => [-1.0, 0.0, 0.0, 1.0, 63.0, 0.0],
        "adv-flip" => [1.0, 0.0, 0.0, -1.0, 0.0, 63.0],
        "adv-rot180" => [-1.0, 0.0, 0.0, -1.0, 63.0, 63.0],
        "adv-mirror15" => [-1.5, 0.0, 0.0, 1.25, 90.0, 3.0],
        "adv-turn" => [0.866_025_4, 0.5, -0.5, 0.866_025_4, 40.0, 0.0],
        "adv-turn90" => [0.0, 1.0, -1.0, 0.0, 63.0, 0.0],
        "adv-turn45" => [0.707_106_8, 0.707_106_8, -0.707_106_8, 0.707_106_8, 40.0, 0.0],
        "adv-turn-30" => [0.866_025_4, -0.5, 0.5, 0.866_025_4, 3.0, 30.0],
        "adv-turn120" => [-0.5, 0.866_025_4, -0.866_025_4, -0.5, 70.0, 20.0],
        "adv-turn30s2" => [1.732_050_8, 1.0, -1.0, 1.732_050_8, 60.0, 0.0],
        "adv-mirrorturn" => [-0.866_025_4, 0.5, 0.5, 0.866_025_4, 63.0, 0.0],
        "adv-shear" => [1.0, 0.0, 0.5, 1.0, 0.0, 0.0],
        "adv-shear-y" => [1.0, 0.25, 0.0, 1.0, 0.0, 2.0],
        other => panic!("setup {other}"),
    }
}

type Points = Vec<(i32, i32, u8)>;

/// (setup, shape, arguments) to the cosmetic pen's path and the null
/// pen's where it is another.
fn calls() -> BTreeMap<(&'static str, &'static str, Vec<i32>), (Option<Points>, Option<Points>)> {
    let mut out: BTreeMap<_, (Option<Points>, Option<Points>)> = BTreeMap::new();
    for l in PATHS.lines() {
        let (head, rest) = l.split_once(':').unwrap();
        let f: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(f[0], "fill1349");
        let args: Vec<i32> = f[4..].iter().map(|v| v.parse().unwrap()).collect();
        let mut r = rest.split_whitespace();
        let count: usize = r.next().unwrap().parse().unwrap();
        let points: Points = r
            .map(|p| {
                let v: Vec<i32> = p.split(',').map(|n| n.parse().unwrap()).collect();
                (v[0], v[1], v[2] as u8)
            })
            .collect();
        assert_eq!(points.len(), count, "{head}");
        let e = out.entry((f[1], f[2], args)).or_default();
        match f[3] {
            "path16-cosmetic" => e.0 = Some(points),
            "path16-null" => e.1 = Some(points),
            other => panic!("{other}"),
        }
    }
    out
}

/// The path the call makes on a new DC set up as `setup` says, with the
/// null pen or a cosmetic one.
fn path_of(setup: &str, shape: &str, args: &[i32], null: bool) -> Points {
    let mut dc = Dc::canvas();
    let hdc = dc.hdc;
    let (base, clockwise) = match setup.strip_suffix("-cw") {
        Some(base) => (base, true),
        None => (setup, false),
    };
    dc.call("SetGraphicsMode", &[hdc, 2]);
    for (i, v) in xform(base).iter().enumerate() {
        dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
    }
    assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
    if clockwise {
        dc.call("SetArcDirection", &[hdc, 2]);
    }
    let pen = if null { dc.call("GetStockObject", &[8]) } else { dc.call("CreatePen", &[0, 0, 0]) };
    dc.call("SelectObject", &[hdc, pen]);
    let name = match shape {
        "ellipse" => "Ellipse",
        "roundrect" => "RoundRect",
        "chord" => "Chord",
        "pie" => "Pie",
        "rectangle" => "Rectangle",
        "arc" => "Arc",
        "arcto" => "ArcTo",
        other => panic!("shape {other}"),
    };
    dc.call("BeginPath", &[hdc]);
    let mut call = vec![hdc];
    call.extend(args.iter().map(|&v| v as u32));
    assert_eq!(dc.call(name, &call), 1, "{setup} {shape} {args:?}");
    dc.call("EndPath", &[hdc]);
    dc.points16()
}

/// Every path is Windows' to the sixteenth: the figure starts at the
/// logical box's right and goes round the logical way (a transform that
/// mirrors or flips puts that elsewhere on the device and turns the way
/// round), its control points' rounding follows the half axes where the
/// transform puts them; under a transform that turns or shears the box
/// is three corners rounded and the parallelogram's fourth, and each
/// whole quarter is built from its own corner (#1355).
#[test]
fn shapes_under_mirroring_and_turning_transforms_are_windows_paths() {
    // "setup shape pen" to [paths, those that are Windows'].
    let mut tally: BTreeMap<String, [u32; 2]> = BTreeMap::new();
    let all = calls();
    assert_eq!(all.len(), 4032);
    for ((setup, shape, args), (cosmetic, null)) in &all {
        let cosmetic = cosmetic.as_ref().unwrap();
        for (pen, windows) in [("cosmetic", cosmetic), ("null", null.as_ref().unwrap_or(cosmetic))] {
            let ours = path_of(setup, shape, args, pen == "null");
            let t = tally.entry(format!("{setup} {shape} {pen}")).or_default();
            t[0] += 1;
            t[1] += u32::from(ours == *windows);
            if ours != *windows && t[0] - t[1] <= 1 {
                eprintln!("{setup} {shape} {pen} {args:?}\n  windows {windows:?}\n  ours    {ours:?}");
            }
        }
    }
    let differ: Vec<String> = tally.iter().filter(|(_, t)| t[0] != t[1]).map(|(k, t)| format!("{k}: {} of {}", t[1], t[0])).collect();
    assert_eq!(differ, Vec::<String>::new());
    assert_eq!(tally.values().map(|t| t[0]).sum::<u32>(), 8064);
}

/// The rules the turned paths above need, one case each (#1355).
#[test]
fn a_turned_box_is_a_parallelogram_and_its_quarters_are_built_from_its_corners() {
    use crate::win32::gdipath::Corners;
    // Turned 45 degrees, Rectangle(7,9,20,12): the bottom right corner is
    // the parallelogram's (730,362), not 730.51 rounded to 731; drawn
    // clockwise the figure starts at the bottom right and the top right
    // is derived instead ((765,328) for 764.45).
    assert_eq!(path_of("adv-turn45", "rectangle", &[7, 9, 20, 12], false), [(764, 328, 6), (617, 181, 2), (583, 215, 2), (730, 362, 3)]);
    assert_eq!(path_of("adv-turn45-cw", "rectangle", &[7, 9, 20, 12], false), [(731, 362, 6), (583, 215, 2), (617, 181, 2), (765, 328, 3)]);
    // Turned 30 degrees, (6,7,26,22): U (138.5,80) is (139,80) whole, V
    // (60,-104); an arc's partial quarters and a Pie's centre are round
    // K2 + U + V.
    let q = Corners::of([(944, 305), (667, 145), (547, 353), (824, 513)]);
    assert_eq!((q.u, q.v, q.centre()), ((139, 80), (60, -104), (746, 329)));
    assert_eq!(q.nearest((1.0, 0.0)), (885, 409));
    // Turned 45 degrees, (5,5,18,18): U (73.5,73.5) whole (74,74), V
    // (73.5,-73.5) whole (74,-73); a RoundRect's corners 8 by 6 or 4 are
    // those scaled by 8/13 and 6/13 or 4/13, halves away from 0.
    let q = Corners::of([(787, 260), (640, 113), (493, 260), (640, 407)]);
    assert_eq!((q.u, q.v), ((74, 74), (74, -73)));
    let r = q.round_rect(8, 13, 6, 13);
    assert_eq!((r.u, r.v), ((46, 46), (34, -34)));
    assert_eq!(q.round_rect(8, 13, 4, 13).v, (23, -22));
    let halves = Corners { k: q.k, u: (7, -7), v: (3, -3) }.round_rect(1, 2, 1, 2);
    assert_eq!((halves.u, halves.v), ((4, -4), (2, -2)));
    // The null pen's box turned 90 degrees, its corners whole pixels: a
    // quarter of a pixel larger along the device's x on U and y on V:
    // (780,416) and (896,260) where the cosmetic pen's are (776,416) and
    // (896,256).
    let ellipse = path_of("adv-turn90", "ellipse", &[6, 7, 26, 22], true);
    assert_eq!((ellipse[0], ellipse[3]), ((780, 416, 6), (896, 260, 4)));
}
