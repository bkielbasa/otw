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

/// Every path is Windows' to the sixteenth, but for the groups named:
/// the figure starts at the logical box's right and goes round the
/// logical way (a transform that mirrors or flips puts that elsewhere on
/// the device and turns the way round), its control points' rounding
/// follows the half axes where the transform puts them; a turned box's
/// ellipse is that of its corners.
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
    // Not Windows' yet (#1355), in three groups (paths, those that are
    // Windows'):
    // - turned by other than a right angle (30, -30, 45, 120 degrees,
    //   30 and scaled by 2, mirrored and turned), every shape but
    //   Rectangle, any pen: the ellipse is the one Windows makes, but
    //   some of its points are a sixteenth off where Windows rounds the
    //   half sixteenths of its sides' middles and its control points
    //   another way;
    // - Rectangle turned 45 degrees: a corner a sixteenth off (Windows'
    //   (730,362) for 730.51 sixteenths, #1234);
    // - the null pen's shapes turned 90 degrees, and sheared where the
    //   box's corners land on whole pixels: Windows makes them a quarter
    //   of a pixel larger along the device's x on U and its y on V,
    //   which no box of OTW's is.
    let mut groups: BTreeMap<&str, [u32; 2]> = BTreeMap::new();
    for (k, t) in tally.iter().filter(|(_, t)| t[0] != t[1]) {
        let f: Vec<&str> = k.split(' ').collect();
        let group = match (f[0].trim_end_matches("-cw"), f[1]) {
            ("adv-turn90" | "adv-shear", _) if f[2] == "null" => "null pen turned 90 or sheared",
            ("adv-turn45", "rectangle") => "rectangle turned 45",
            ("adv-turn" | "adv-turn-30" | "adv-turn45" | "adv-turn120" | "adv-turn30s2" | "adv-mirrorturn", s) if s != "rectangle" => "turned",
            _ => panic!("{k}: {} of {} Windows' paths", t[1], t[0]),
        };
        let g = groups.entry(group).or_default();
        g[0] += t[0];
        g[1] += t[1];
    }
    let expected: BTreeMap<&str, [u32; 2]> = [("null pen turned 90 or sheared", [540, 180]), ("rectangle turned 45", [36, 20]), ("turned", [3240, 868])].into_iter().collect();
    assert_eq!(groups, expected);
    // Everything else is Windows': mirrored, flipped, turned half round,
    // mirrored and scaled unevenly, and the cosmetic pen's shapes turned
    // 90 degrees and sheared, both arc directions.
    assert_eq!(tally.values().map(|t| t[0]).sum::<u32>(), 8064);
    assert_eq!(tally.values().map(|t| t[1]).sum::<u32>(), 8064 - (540 - 180) - (36 - 20) - (3240 - 868));
}
