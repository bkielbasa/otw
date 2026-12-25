//! GDI32's EqualRgn, CreatePolyPolygonRgn and LineDDA (#2261), as Windows
//! answered `gui2261.c` (testdata/gui2261-windows-x64.txt):
//!
//! - EqualRgn: TRUE for two regions of the same area however each was
//!   built (two halves and the whole, two empty ones); FALSE for anything
//!   that is no region, the last error left.
//! - CreatePolyPolygonRgn: the polygons together under the fill mode
//!   (ALTERNATE: where an odd number cover; WINDING: by direction). A
//!   polygon of fewer than two points or a negative count of polygons:
//!   NULL, ERROR_INVALID_PARAMETER; no polygons, a fill mode that is
//!   neither, no points or no counts: NULL, the last error left.
//! - LineDDA: one call for each point of the line from its start up to,
//!   not including, its end: as many as the longer of its width and
//!   height, the other coordinate rounded to the nearest (a half towards
//!   the start). No procedure: FALSE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::GdiObject,
    gfx::{self, Region},
    ApiContext, GuestMemory,
};

use super::{set_error, whole_all};

const ERROR_INVALID_PARAMETER: u32 = 87;
/// The most polygons and points taken from a program.
const MOST_POLYGONS: usize = 1 << 14;
const MOST_POINTS: usize = 1 << 16;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "EqualRgn" => 2,
        "CreatePolyPolygonRgn" => 4,
        "LineDDA" => 6,
        _ => return None,
    })
}

/// The points LineDDA names for the line from `(x1, y1)` to `(x2, y2)`.
pub fn line_points(x1: i32, y1: i32, x2: i32, y2: i32) -> Vec<(i32, i32)> {
    let (dx, dy) = (i64::from(x2) - i64::from(x1), i64::from(y2) - i64::from(y1));
    let (wide, tall) = (dx.abs(), dy.abs());
    let long = wide.max(tall).min(MOST_POINTS as i64);
    // The shorter side's step `i` along the longer: to the nearest, a
    // half towards the start.
    let across = |short: i64, i: i64| (2 * i * short + long - 1) / (2 * long);
    (0..long)
        .map(|i| {
            let (along_x, along_y) = if wide >= tall { (i, across(tall, i)) } else { (across(wide, i), i) };
            ((i64::from(x1) + along_x * dx.signum()) as i32, (i64::from(y1) + along_y * dy.signum()) as i32)
        })
        .collect()
}

fn read_i32s(memory: &mut dyn GuestMemory, at: u64, count: usize) -> Vec<i32> {
    memory.read_bytes_at(at, count * 4).unwrap_or_default().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    Some(match name {
        "EqualRgn" => {
            let shared = ctx.shared.borrow();
            let region = |handle: u32| match shared.gdi.objects.get(&handle) {
                Some(GdiObject::Region(region)) => Some(region),
                _ => None,
            };
            match (region(args[0]), region(args[1])) {
                (Some(a), Some(b)) => u32::from(a.xor(b).rects.iter().all(|r| r.is_empty())),
                _ => 0,
            }
        }
        // (points, each polygon's count of them, polygons, fill mode)
        "CreatePolyPolygonRgn" => {
            let a = whole_all(ctx, args);
            let (points_at, counts_at, polygons, mode) = (a[0], a[1], args[2] as i32, args[3]);
            if polygons < 0 {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            if polygons == 0 || points_at == 0 || counts_at == 0 || !(1..=2).contains(&mode) {
                return Some(0);
            }
            let counts = read_i32s(memory, counts_at, (polygons as usize).min(MOST_POLYGONS));
            if counts.iter().any(|&count| count < 2) {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            let total = counts.iter().fold(0usize, |sum, &count| sum.saturating_add(count as usize)).min(MOST_POINTS);
            let flat = read_i32s(memory, points_at, total * 2);
            let points: Vec<(i32, i32)> = flat.chunks_exact(2).map(|p| (p[0], p[1])).collect();
            // (Coordinates GDI makes no region of: NULL, the last error
            // left.)
            let Some(points) = crate::win32::gdi::more::region_points(&points) else { return Some(0) };
            let mut each: Vec<&[(i32, i32)]> = Vec::new();
            let mut at = 0usize;
            for &count in &counts {
                let end = (at + count as usize).min(points.len());
                each.push(&points[at.min(end)..end]);
                at = end;
            }
            let region = Region::from_spans(&gfx::polypolygon_spans(&each, mode == 2));
            ctx.shared.borrow_mut().gdi.insert(GdiObject::Region(region))
        }
        // (x1, y1, x2, y2, procedure, its data)
        "LineDDA" => {
            let a = whole_all(ctx, args);
            let (procedure, data) = (a[4], a[5]);
            if procedure == 0 {
                return Some(0);
            }
            for (x, y) in line_points(args[0] as i32, args[1] as i32, args[2] as i32, args[3] as i32) {
                let _ = memory.call_guest_at(procedure, &[u64::from(x as u32), u64::from(y as u32), data]);
            }
            1
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "gdi32_shapes_tests.rs"]
mod tests;
