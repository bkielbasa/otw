//! Rectangle, Ellipse and RoundRect with PS_INSIDEFRAME pens under world
//! transforms that turn or shear, against Windows (#1234): the
//! scripts/windows-oracle/caps1032.c probe's `inside1234` round (notes
//! caps1234.md). testdata/caps1234-inside-windows.txt has the paths the
//! calls make in GM_ADVANCED, in sixteenths, with CreatePen's
//! PS_INSIDEFRAME pens 1 to 12 wide and, for reference, the solid pen 1
//! wide, in six boxes, both arc directions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const PATHS: &str = include_str!("../../testdata/caps1234-inside-windows.txt");

/// The probe's transforms.
fn xform(setup: &str) -> [f32; 6] {
    match setup {
        "rot30" => [0.866_025, 0.5, -0.5, 0.866_025, 16.0, 0.0],
        "rot45" => [0.707_106_8, 0.707_106_8, -0.707_106_8, 0.707_106_8, 40.25, 3.5],
        "rot120" => [-0.5, 0.866_025, -0.866_025, -0.5, 70.0, 20.0],
        "shear" => [1.0, 0.0, 0.5, 1.0, 0.0, 0.0],
        "rot30x1.5" => [1.299_038, 0.75, -0.75, 1.299_038, 20.0, 0.0],
        "rot20" => [0.939_692_6, 0.342_020_1, -0.342_020_1, 0.939_692_6, 12.5, 0.75],
        other => panic!("setup {other}"),
    }
}

struct Case {
    setup: &'static str,
    clockwise: bool,
    inside: bool,
    width: u32,
    shape: &'static str,
    args: Vec<i32>,
    path: Vec<(i32, i32)>,
}

fn cases() -> Vec<Case> {
    PATHS
        .lines()
        .map(|l| {
            let (head, rest) = l.split_once(':').unwrap();
            let f: Vec<&str> = head.split_whitespace().collect();
            assert_eq!(f[0], "inside1234");
            let args = f[6..].iter().flat_map(|p| p.split(',')).map(|v| v.parse().unwrap()).collect();
            let mut r = rest.split_whitespace();
            let count: usize = r.next().unwrap().parse().unwrap();
            let path: Vec<(i32, i32)> = r
                .map(|p| {
                    let (x, y) = p.split_once(',').unwrap();
                    (x.parse().unwrap(), y.parse().unwrap())
                })
                .collect();
            assert_eq!(path.len(), count, "{head}");
            Case { setup: f[1], clockwise: f[2] == "cw", inside: f[3] == "inside", width: f[4].parse().unwrap(), shape: f[5], args, path }
        })
        .collect()
}

/// The path the case's call makes on a new DC set up as the probe's.
fn path_of(c: &Case) -> Vec<(i32, i32)> {
    let mut dc = Dc::canvas();
    let hdc = dc.hdc;
    dc.call("SetGraphicsMode", &[hdc, 2]);
    for (i, v) in xform(c.setup).iter().enumerate() {
        dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
    }
    assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
    if c.clockwise {
        dc.call("SetArcDirection", &[hdc, 2]);
    }
    let pen = dc.call("CreatePen", &[if c.inside { 6 } else { 0 }, c.width, 0]);
    dc.call("SelectObject", &[hdc, pen]);
    let name = match c.shape {
        "rectangle" => "Rectangle",
        "ellipse" => "Ellipse",
        "roundrect" => "RoundRect",
        other => panic!("shape {other}"),
    };
    dc.call("BeginPath", &[hdc]);
    let mut call = vec![hdc];
    call.extend(c.args.iter().map(|&v| v as u32));
    assert_eq!(dc.call(name, &call), 1);
    dc.call("EndPath", &[hdc]);
    dc.points16().into_iter().map(|(x, y, _)| (x, y)).collect()
}

/// Every path is Windows' to the sixteenth: the call's box rounded as
/// with any pen (three corners and the parallelogram's fourth), each
/// corner moved in by its own rounded vector ([`super::super::inside_offsets`]),
/// the ovals built from the moved-in box as from any other.
#[test]
fn inside_frame_shapes_under_turning_transforms_are_windows_paths() {
    // "setup shape pen" to [paths, those that are Windows'].
    let mut tally: BTreeMap<String, [u32; 2]> = BTreeMap::new();
    let all = cases();
    assert_eq!(all.len(), 2808);
    for c in &all {
        let ours = path_of(c);
        let t = tally.entry(format!("{} {} {}", c.setup, c.shape, if c.inside { "inside" } else { "pen" })).or_default();
        t[0] += 1;
        t[1] += u32::from(ours == c.path);
        if ours != c.path && t[0] - t[1] <= 1 {
            eprintln!("{} cw {} w {} {} {:?}\n  windows {:?}\n  ours    {:?}", c.setup, c.clockwise, c.width, c.shape, c.args, c.path, ours);
        }
    }
    let differ: Vec<String> = tally.iter().filter(|(_, t)| t[0] != t[1]).map(|(k, t)| format!("{k}: {} of {}", t[1], t[0])).collect();
    assert_eq!(differ, Vec::<String>::new());
}

/// The rule above, one case each (#1234).
#[test]
fn an_inside_frame_moves_a_turned_box_in_by_rounded_vectors() {
    let case = |setup: &'static str, clockwise: bool, width: u32, args: [i32; 4]| {
        path_of(&Case { setup, clockwise, inside: true, width, shape: "rectangle", args: args.to_vec(), path: Vec::new() })
    };
    // Turned 30 degrees, Rectangle(10,12,41,33) is (728,494) (299,246)
    // (131,537) (560,785) with any pen. A pen of 6 moves the first corner
    // by -65.57,17.57 sixteenths, (-65,18), and the second by 17.57,65.57,
    // (18,66): a fraction above a quarter goes up.
    assert_eq!(case("rot30", false, 6, [10, 12, 41, 33]), [(663, 512), (317, 312), (196, 519), (542, 719)]);
    // A pen of 7 by 20.497,76.497: (21,77); one of 11 by 32.21,120.21:
    // (32,120).
    assert_eq!(case("rot30", false, 7, [10, 12, 41, 33])[1], (320, 323));
    assert_eq!(case("rot30", false, 11, [10, 12, 41, 33])[1], (331, 366));
    // Clockwise the figure starts at the logical bottom right and the
    // moves go up instead of down.
    assert_eq!(case("rot30", true, 6, [10, 12, 41, 33]), [(543, 720), (197, 520), (316, 311), (662, 511)]);
    // A pen one pixel wide on the device leaves the box; scaled by 1.5 it
    // does not.
    assert_eq!(case("rot30", false, 1, [10, 12, 41, 33]), [(728, 494), (299, 246), (131, 537), (560, 785)]);
    assert_ne!(case("rot30x1.5", false, 1, [10, 12, 41, 33])[0], path_of(&Case { setup: "rot30x1.5", clockwise: false, inside: false, width: 1, shape: "rectangle", args: vec![10, 12, 41, 33], path: Vec::new() })[0]);
    // A pen wider than the logical box leaves it too.
    assert_eq!(case("rot30", false, 12, [12, 5, 23, 37]), case("rot30", false, 1, [12, 5, 23, 37]));
}
