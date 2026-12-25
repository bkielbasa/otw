//! EqualRgn, CreatePolyPolygonRgn and LineDDA against Windows' answers to
//! `gui2261.c` (testdata/gui2261-windows-x64.txt; x86's the same), as a
//! 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, error_after, gui2261, Sparse, GUI2261};
use super::line_points;
use crate::win32::{ApiContext, GuestMemory};

const GDI: &str = "GDI32.dll";
const POINTS: u32 = 0x2000;
const COUNTS: u32 = 0x2400;
const RECT: u32 = 0x2800;
const DATA: u32 = 0x3000;
const ALTERNATE: u32 = 1;
const WINDING: u32 = 2;
const RGN_OR: u32 = 2;

fn rect(ctx: &ApiContext, m: &mut Sparse, r: [i32; 4]) -> u32 {
    api(ctx, m, GDI, "CreateRectRgn", &r.map(|v| v as u32))
}

/// A region as the probe shows one: its kind, box and rectangles.
fn shape(ctx: &ApiContext, m: &mut Sparse, region: u32) -> String {
    let kind = api(ctx, m, GDI, "GetRgnBox", &[region, RECT]);
    let word = |m: &mut Sparse, at: u32| m.read_u32(at).unwrap() as i32;
    let b: Vec<String> = (0..4).map(|i| word(m, RECT + 4 * i).to_string()).collect();
    let size = api(ctx, m, GDI, "GetRegionData", &[region, 2048, DATA]);
    assert_ne!(size, 0);
    let count = m.read_u32(DATA + 8).unwrap();
    let rects: Vec<String> = (0..count).map(|i| (0..4).map(|j| word(m, DATA + 32 + 16 * i + 4 * j).to_string()).collect::<Vec<_>>().join(",")).collect();
    format!("kind={kind} box={} rects={}", b.join(","), rects.join(";"))
}

#[test]
fn regions_are_equal_by_their_area_and_only_regions_are() {
    for (ctx, mut m) in both() {
        let a = rect(&ctx, &mut m, [0, 0, 10, 10]);
        let b = rect(&ctx, &mut m, [0, 0, 10, 10]);
        let taller = rect(&ctx, &mut m, [0, 0, 10, 11]);
        let left = rect(&ctx, &mut m, [0, 0, 5, 10]);
        let right = rect(&ctx, &mut m, [5, 0, 10, 10]);
        let halves = rect(&ctx, &mut m, [0, 0, 0, 0]);
        api(&ctx, &mut m, GDI, "CombineRgn", &[halves, left, right, RGN_OR]);
        let empty = rect(&ctx, &mut m, [0, 0, 0, 0]);
        let empty_elsewhere = rect(&ctx, &mut m, [5, 5, 5, 5]);
        let moved = rect(&ctx, &mut m, [1, 1, 11, 11]);
        let round = api(&ctx, &mut m, GDI, "CreateEllipticRgn", &[0, 0, 20, 20]);
        let round_again = api(&ctx, &mut m, GDI, "CreateEllipticRgn", &[0, 0, 20, 20]);
        let brush = api(&ctx, &mut m, GDI, "GetStockObject", &[0]);
        for (case, first, second) in [
            ("same", a, b),
            ("self", a, a),
            ("taller", a, taller),
            ("halves", a, halves),
            ("empties", empty, empty_elsewhere),
            ("empty-and-not", empty, a),
            ("moved", a, moved),
            ("ellipses", round, round_again),
            ("null-first", 0, a),
            ("null-second", a, 0),
            ("null-both", 0, 0),
            ("brush-first", brush, a),
            ("brush-second", a, brush),
            ("brush-both", brush, brush),
        ] {
            let (equal, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "EqualRgn", &[first, second]));
            assert_eq!(format!("{equal} error={error}"), gui2261(&format!("rgn EqualRgn {case}")), "{case}");
        }
    }
}

#[test]
fn several_polygons_make_one_region_under_the_fill_mode() {
    let two = [(0, 0), (10, 0), (10, 10), (0, 10), (20, 20), (30, 20), (30, 30), (20, 30)];
    let nested = [(0, 0), (30, 0), (30, 30), (0, 30), (10, 10), (20, 10), (20, 20), (10, 20)];
    let nested_reversed = [(0, 0), (30, 0), (30, 30), (0, 30), (10, 10), (10, 20), (20, 20), (20, 10)];
    let overlap = [(0, 0), (20, 0), (20, 20), (0, 20), (10, 10), (30, 10), (30, 30), (10, 30)];
    for (ctx, mut m) in both() {
        let polygons = |m: &mut Sparse, points: &[(i32, i32)], counts: &[i32], polygons: i32, mode: u32, points_at: u32, counts_at: u32| {
            let _ = m.write_bytes(POINTS, &points.iter().flat_map(|p| [p.0, p.1]).flat_map(i32::to_le_bytes).collect::<Vec<u8>>());
            let _ = m.write_bytes(COUNTS, &counts.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>());
            let (region, error) = error_after(&ctx, || api(&ctx, m, GDI, "CreatePolyPolygonRgn", &[points_at, counts_at, polygons as u32, mode]));
            if region == 0 { format!("null error={error}") } else { shape(&ctx, m, region) }
        };
        for (case, points, mode) in [
            ("two alternate", &two, ALTERNATE),
            ("two winding", &two, WINDING),
            ("nested alternate", &nested, ALTERNATE),
            ("nested winding", &nested, WINDING),
            ("nested-reversed alternate", &nested_reversed, ALTERNATE),
            ("nested-reversed winding", &nested_reversed, WINDING),
            ("overlap alternate", &overlap, ALTERNATE),
            ("overlap winding", &overlap, WINDING),
        ] {
            assert_eq!(polygons(&mut m, points, &[4, 4], 2, mode, POINTS, COUNTS), gui2261(&format!("rgn {case}")), "{case}");
        }
        assert_eq!(polygons(&mut m, &two, &[2], 1, ALTERNATE, POINTS, COUNTS), gui2261("rgn two-points"));
        assert_eq!(polygons(&mut m, &two, &[1], 1, ALTERNATE, POINTS, COUNTS), gui2261("rgn one-point"));
        assert_eq!(polygons(&mut m, &two, &[0], 1, ALTERNATE, POINTS, COUNTS), gui2261("rgn no-points"));
        assert_eq!(polygons(&mut m, &two, &[4, 1], 2, ALTERNATE, POINTS, COUNTS), gui2261("rgn square-and-point"));
        assert_eq!(polygons(&mut m, &two, &[1, 4], 2, ALTERNATE, POINTS, COUNTS), gui2261("rgn point-and-square"));
        assert_eq!(polygons(&mut m, &two, &[4, 4], 0, ALTERNATE, POINTS, COUNTS), gui2261("rgn no-polygons"));
        assert_eq!(polygons(&mut m, &two, &[4, 4], -1, ALTERNATE, POINTS, COUNTS), gui2261("rgn negative-polygons"));
        assert_eq!(polygons(&mut m, &two, &[4, 4], 2, 0, POINTS, COUNTS), gui2261("rgn mode-0"));
        assert_eq!(polygons(&mut m, &two, &[4, 4], 2, 3, POINTS, COUNTS), gui2261("rgn mode-3"));
        assert_eq!(polygons(&mut m, &two, &[4, 4], 2, ALTERNATE, 0, COUNTS), gui2261("rgn null-points"));
        assert_eq!(polygons(&mut m, &two, &[4, 4], 2, ALTERNATE, POINTS, 0), gui2261("rgn null-counts"));
    }
}

/// "0,0--5,-2" as its two points.
fn ends(text: &str) -> [i32; 4] {
    let bytes = text.as_bytes();
    let dash = (1..bytes.len()).find(|&i| bytes[i] == b'-' && bytes[i - 1].is_ascii_digit()).unwrap();
    let point = |p: &str| {
        let (x, y) = p.split_once(',').unwrap();
        (x.parse::<i32>().unwrap(), y.parse::<i32>().unwrap())
    };
    let (from, to) = (point(&text[..dash]), point(&text[dash + 1..]));
    [from.0, from.1, to.0, to.1]
}

#[test]
fn line_dda_names_each_point_but_the_last_as_windows_does() {
    let mut lines = 0;
    for line in GUI2261.lines().filter_map(|l| l.strip_prefix("dda ")) {
        let Some((line_ends, rest)) = line.split_once(": ") else { continue };
        if !line_ends.as_bytes()[0].is_ascii_digit() && !line_ends.starts_with('-') {
            continue;
        }
        let [x1, y1, x2, y2] = ends(line_ends);
        let (points, tail) = rest.split_once(" | ").unwrap_or(("", rest.trim_start_matches("| ")));
        let named: Vec<String> = line_points(x1, y1, x2, y2).iter().map(|(x, y)| format!("{x},{y}")).collect();
        assert_eq!(named.join(" "), points.trim(), "{line_ends}");
        assert!(tail.contains(&format!("count={}", named.len())), "{line}");
        lines += 1;
    }
    assert_eq!(lines, 43);
    for (ctx, mut m) in both() {
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "LineDDA", &[3, 3, 3, 3, 0, 0]));
        assert_eq!(format!("ok={ok} error={error}"), gui2261("dda null-proc no-points"));
    }
}
