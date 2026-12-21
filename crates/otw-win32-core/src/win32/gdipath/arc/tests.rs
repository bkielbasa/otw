//! Arcs against Windows (#1193): the `arc1193` round
//! (testdata/caps1193-arc-windows.txt) replayed through the API, and the
//! rules the module's notes give, each on a case of it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::shape_tests::Dc;
use super::*;
use core::f64::consts::FRAC_PI_4;
use std::collections::BTreeMap;

const ROUND: &str = include_str!("../../testdata/caps1193-arc-windows.txt");

fn pt(s: &str) -> (i32, i32) {
    let mut f = s.split(',').map(|n| n.parse::<i32>().unwrap());
    (f.next().unwrap(), f.next().unwrap())
}

/// Each case: its head's words and Windows' path (sixteenths, types).
fn cases() -> Vec<(Vec<&'static str>, Vec<(i32, i32, u8)>)> {
    let mut out = Vec::new();
    let mut lines = ROUND.lines();
    while let (Some(head), Some(path)) = (lines.next(), lines.next()) {
        let points = path.split_whitespace().skip(2).filter(|s| *s != "|").map(|s| {
            let v: Vec<i32> = s.split(',').map(|n| n.parse().unwrap()).collect();
            (v[0], v[1], v[2] as u8)
        });
        out.push((head.split_whitespace().collect(), points.collect()));
    }
    out
}

/// The case's call in a path on a fresh DC, and the path's sixteenths.
fn replay(head: &[&str]) -> Vec<(i32, i32, u8)> {
    let mut dc = Dc::canvas();
    let hdc = dc.hdc;
    if head[1] == "advanced" {
        dc.call("SetGraphicsMode", &[hdc, 2]);
    }
    dc.call("BeginPath", &[hdc]);
    if head[0] == "arc1193" {
        if head[2] == "cw" {
            dc.call("SetArcDirection", &[hdc, 2]);
        }
        let p: Vec<u32> = head[3..7]
            .iter()
            .flat_map(|s| {
                let (x, y) = pt(s);
                [x as u32, y as u32]
            })
            .collect();
        dc.call("Arc", &[hdc, p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]]);
    } else {
        let (r, start, sweep): (u32, f32, f32) = (head[2].parse().unwrap(), head[3].parse().unwrap(), head[4].parse().unwrap());
        dc.call("MoveToEx", &[hdc, 0, 0, 0]);
        dc.call("AngleArc", &[hdc, 0, 0, r, start.to_bits(), sweep.to_bits()]);
    }
    dc.call("EndPath", &[hdc]);
    dc.points16()
}

/// Every arc of the round on OTW: the circles and ellipses 16 and 256
/// pixels in radius are Windows' to the sixteenth but for a few points a
/// hair from a half; the 4000-pixel ones (64000 sixteenths), whose
/// controls Windows works out a little differently still, are within six
/// sixteenths.
#[test]
fn arcs_and_angle_arcs_are_windows_sixteenths() {
    // call mode radius: cases, exact.
    let mut tally: BTreeMap<String, [u32; 2]> = BTreeMap::new();
    for (head, windows) in cases() {
        let mine = replay(&head);
        let radius = if head[0] == "arc1193" { head[4].split(',').next().unwrap() } else { head[2] };
        let t = tally.entry(format!("{} {} {radius}", head[0], head[1])).or_default();
        t[0] += 1;
        t[1] += u32::from(mine == windows);
        assert_eq!(mine.len(), windows.len(), "{head:?}: {mine:?}, Windows {windows:?}");
        for (a, b) in mine.iter().zip(&windows) {
            assert!(a.2 == b.2 && (a.0 - b.0).abs() <= 6 && (a.1 - b.1).abs() <= 6, "{head:?}: {mine:?}, Windows {windows:?}");
        }
    }
    let table: String = tally.iter().map(|(k, t)| format!("{k}: {} {}\n", t[0], t[1])).collect();
    assert_eq!(
        table,
        "anglearc1193 advanced 16: 330 330\nanglearc1193 advanced 256: 330 330\nanglearc1193 advanced 4000: 330 301\nanglearc1193 text 16: 330 330\nanglearc1193 text 256: 330 330\nanglearc1193 text 4000: 330 301\narc1193 advanced 16: 660 660\narc1193 advanced 256: 660 655\narc1193 advanced 4000: 660 605\narc1193 text 16: 660 660\narc1193 text 256: 660 656\narc1193 text 4000: 660 608\n",
        "call mode radius: cases, exact"
    );
}

/// The arctangent is the table's: 30 degrees comes out 29.9955.
#[test]
fn a_radials_angle_is_the_tables_arctangent() {
    let (q, a) = radial_angle(3f64.sqrt(), 1.0);
    assert_eq!(q, 0);
    assert!((a.to_degrees() - 29.99548).abs() < 1e-4, "{}", a.to_degrees());
    // The table's own steps and the diagonal are exact.
    assert_eq!(radial_angle(1.0, 1.0).1, FRAC_PI_4);
    assert_eq!(radial_angle(32.0, 8.0).1, 0.25f64.atan());
    // Past the diagonal it is reflected.
    let (q, b) = radial_angle(1.0, 3f64.sqrt());
    assert_eq!(q, 0);
    assert!((a + b - FRAC_PI_2).abs() < 1e-12);
}

/// Points are on the table's chords: 4 degrees is 3e-4 inside the circle.
#[test]
fn a_point_is_on_the_tables_chord() {
    let p = unit(4f64.to_radians(), true);
    assert!((1.0 - p.0.hypot(p.1) - 2.95e-4).abs() < 1e-5, "{p:?}");
    let p = unit(FRAC_PI_4, true);
    assert!((p.0.hypot(p.1) - 1.0).abs() < 1e-12);
    // Arcs under three degrees are exact.
    let p = unit(4f64.to_radians(), false);
    assert!((p.0.hypot(p.1) - 1.0).abs() < 1e-12);
}

/// A radial on an axis: straight up starts a counterclockwise arc with
/// a Bézier of no length (it is the end of the first quadrant); straight
/// right as the end of one adds one after the last quarter.
#[test]
fn radials_on_the_axes_are_placed_by_their_signs() {
    let up_to_left = between_radials((0.0, 1.0), (-1.0, 0.1));
    assert_eq!(up_to_left.pieces.len(), 2);
    assert!(up_to_left.pieces[0].iter().all(|p| p.0.abs() < 1e-12 && (p.1 - 1.0).abs() < 1e-12), "{up_to_left:?}");
    let right_to_right = between_radials((1.0, -0.5), (1.0, 0.0));
    assert_eq!(right_to_right.pieces.len(), 2);
    assert!(right_to_right.pieces[1].iter().all(|p| (p.0 - 1.0).abs() < 1e-12 && p.1.abs() < 1e-12));
    // Straight right as a start and straight up as an end: no such Bézier.
    assert_eq!(between_radials((1.0, 0.0), (0.0, 1.0)).pieces.len(), 1);
    // The same radial twice is the whole ellipse.
    assert_eq!(between_radials((0.5, 0.5), (0.5, 0.5)).inner, [false, true, true, true, false]);
}

/// Control points: on the lines to where `X . p0 = 1` and `X . p3 = 1`
/// cross, k of the way; a quarter's are an Ellipse's.
#[test]
fn control_points_go_towards_the_tangents_crossing() {
    let quarter = piece(0.0, FRAC_PI_2, true);
    let kappa = 4.0 / 3.0 * (2f64.sqrt() - 1.0);
    assert!((quarter[1].0 - 1.0).abs() < 1e-12 && (quarter[1].1 - kappa).abs() < 1e-9, "{quarter:?}");
    // From an axis to a point of the table inside the circle the
    // control by the axis is the longer: 1669 and 1310 sixteenths of
    // 64000 for 4 degrees (Windows'; exact, both 1489).
    let p = piece(0.0, 4f64.to_radians(), true);
    let near = (p[1].1 - p[0].1) * 64000.0;
    let far = ((p[2].0 - p[3].0).hypot(p[2].1 - p[3].1)) * 64000.0;
    assert!((near - 1669.0).abs() < 1.0 && (far - 1310.0).abs() < 1.0, "{near} {far}");
}

/// AngleArc: under a quarter turn one Bézier whatever the quadrants; a
/// quarter turn or more one a quadrant, an end on an axis a Bézier of no
/// length after it.
#[test]
fn angle_arc_is_one_bezier_under_a_quarter_turn() {
    assert_eq!(from_angles(30.0, 89.0).pieces.len(), 1);
    assert_eq!(from_angles(0.0, 90.0).pieces.len(), 2);
    assert_eq!(from_angles(10.0, 120.0).pieces.len(), 2);
    // Negative sweeps run in the frame with y down.
    assert_eq!(from_angles(150.0, -180.0).pieces.len(), 3);
}
