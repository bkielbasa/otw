//! SetParent of a window to itself or to a window under it, and regions
//! of polygons with very large coordinates, against Windows' answers to
//! `gui2261.c`'s edge section (testdata/gui2261-edge-windows.txt), as a
//! 32-bit and a 64-bit program call them. On OTW the first made a walk
//! up the parents endless and the second filled memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::testing::{api, both, error_after, Sparse};
use crate::win32::gdi::more::{region_points, MOST_POLYGON_ROWS};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/gui2261-edge-windows.txt");
const U32: &str = "USER32.dll";
const GDI: &str = "GDI32.dll";
const TOP: u32 = 0x30;
const CHILD: u32 = 0x34;
const GRAND: u32 = 0x38;
const POINTS: u32 = 0x2000;
const COUNTS: u32 = 0x2100;
const RECT: u32 = 0x2200;
const WS_CHILD: u32 = 0x4000_0000;

fn windows(case: &str) -> &'static str {
    let prefix = format!("edge {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
}

#[test]
fn a_window_is_not_made_its_own_child_or_a_child_of_one_under_it() {
    for (ctx, mut m) in both() {
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.classes.push(crate::win32::GuestClass { name: "gui2261edge".into(), atom: 0xC161, ..Default::default() });
            for (hwnd, parent, style) in [(TOP, 0, 0), (CHILD, TOP, WS_CHILD), (GRAND, CHILD, WS_CHILD)] {
                shared.gui.windows.push(crate::win32::GuestWindow { hwnd, parent, style, class: "gui2261edge".into(), ..Default::default() });
            }
        }
        let which = |window: u32| match window {
            0 => "null",
            TOP => "top",
            CHILD => "child",
            GRAND => "grandchild",
            _ => "other",
        };
        for (case, window, parent) in [
            ("child-to-itself", CHILD, CHILD),
            ("top-to-itself", TOP, TOP),
            ("child-to-its-child", CHILD, GRAND),
            ("top-to-its-child", TOP, CHILD),
            ("top-to-its-grandchild", TOP, GRAND),
            ("grandchild-to-top", GRAND, TOP),
            ("grandchild-back", GRAND, CHILD),
        ] {
            let (was, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "SetParent", &[window, parent]));
            let now = api(&ctx, &mut m, U32, "GetParent", &[window]);
            let line = format!("{} error={error} parent-now={} ", which(was), which(now));
            assert!(windows(&format!("SetParent {case}")).starts_with(&line), "{case}: {line}");
        }
        // The walk up from each still ends.
        assert_eq!(api(&ctx, &mut m, U32, "GetAncestor", &[GRAND, 2]), TOP);
        assert_eq!(api(&ctx, &mut m, U32, "IsChild", &[TOP, GRAND]), 1);
    }
}

/// The probe's polygon of `height`: a rectangle or a triangle 10 wide,
/// and, for two polygons, a second rectangle (20,0)-(30,5).
fn polygon(height: i32, triangle: bool) -> Vec<(i32, i32)> {
    let last = if triangle { (0, 0) } else { (0, height) };
    vec![(0, 0), (10, 0), (10, height), last, (20, 0), (30, 0), (30, 5), (20, 5)]
}

fn made(ctx: &ApiContext, m: &mut Sparse, height: i32, triangle: bool, polygons: u32) -> String {
    let points = polygon(height, triangle);
    let _ = m.write_bytes(POINTS, &points.iter().flat_map(|p| [p.0, p.1]).flat_map(i32::to_le_bytes).collect::<Vec<u8>>());
    let _ = m.write_bytes(COUNTS, &[4, 0, 0, 0, 4, 0, 0, 0]);
    let (region, error) = error_after(ctx, || if polygons == 0 { api(ctx, m, GDI, "CreatePolygonRgn", &[POINTS, 4, 1]) } else { api(ctx, m, GDI, "CreatePolyPolygonRgn", &[POINTS, COUNTS, polygons, 1]) });
    if region == 0 {
        return format!("null error={error}");
    }
    let kind = api(ctx, m, GDI, "GetRgnBox", &[region, RECT]);
    let b: Vec<String> = (0..4).map(|i| (m.read_u32(RECT + 4 * i).unwrap() as i32).to_string()).collect();
    api(ctx, m, GDI, "DeleteObject", &[region]);
    format!("kind={kind} box={} ", b.join(","))
}

#[test]
fn a_polygon_with_coordinates_past_gdis_range_makes_no_region_or_a_wrapped_one() {
    let mut cases = 0;
    for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("edge polygon ")) {
        let (case, answer) = line.split_once(": ").unwrap();
        let height: i32 = case.rsplit_once("height=").unwrap().1.parse().unwrap();
        let (triangle, two) = (case.starts_with("triangle"), case.starts_with("two"));
        let points = polygon(height, triangle);
        let points = if two { &points[..] } else { &points[..4] };
        assert_eq!(region_points(points).is_none(), answer.starts_with("null"), "{case}");
        cases += 1;
    }
    assert_eq!(cases, 30);
    // 28 bits of a coordinate are kept.
    assert_eq!(region_points(&[(1 << 28, 0x7FFF_FFFF), (-5, 7)]), Some(vec![(0, -1), (-5, 7)]));
    // OTW's own limit, above what Windows was seen to make.
    assert!(region_points(&[(0, 0), (0, MOST_POLYGON_ROWS as i32)]).is_some());
    assert!(region_points(&[(0, -1), (0, MOST_POLYGON_ROWS as i32)]).is_none());
    for (ctx, mut m) in both() {
        for (shape, triangle, polygons) in [("rectangle", false, 0), ("triangle", true, 0), ("two rectangle", false, 2)] {
            for height in [100000, (1 << 27) - 1, 1 << 27, 1 << 28, 0x7FFF_FFFF, -100000, -(1 << 27) - 1] {
                let line = made(&ctx, &mut m, height, triangle, polygons);
                let answer = windows(&format!("polygon {shape} height={height}"));
                // (A triangle's box depends on how its thin end rounds:
                // only whether there is a region, and an empty one's.)
                if triangle && answer.starts_with("kind=3") {
                    assert!(line.starts_with("kind=3 "), "{shape} {height}: {line}");
                } else {
                    assert!(answer.starts_with(&line), "{shape} {height}: {line}");
                }
            }
        }
    }
}
