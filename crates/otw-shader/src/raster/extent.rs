//! Where a triangle may draw, found before it is rasterized (#2979): a
//! draw rasterized in bands of rows leaves out, once for all bands, the
//! triangles that draw nothing (facing away, wholly outside the view or
//! between the pixels' samples) and gives the others only to the bands
//! their rows are in. libvgcode's G-code preview is tens of thousands of
//! triangles a frame, most of them smaller than a pixel or two.

#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::{plane_distances, sample_positions, to_screen, Cull, Setup, Vertex, SUB};

/// The rows `triangle` may make fragments on for these corners, `top` to
/// `bottom` (not in it); None: it makes none anywhere. A clipped one, or
/// one drawn as its edges, has every row it could have.
pub fn rows(setup: &Setup, corners: [&Vertex; 3]) -> Option<(i32, i32)> {
    const EVERY: Option<(i32, i32)> = Some((i32::MIN, i32::MAX));
    if setup.cull == Cull::Both {
        return None;
    }
    if setup.wireframe {
        return EVERY;
    }
    let distances = corners.map(|v| plane_distances(setup.convention, &v.position));
    if !distances.iter().flatten().all(|&d| d >= 0.0) {
        // Clipped: nothing is left when all three corners are outside of
        // the same plane (well outside: the polygon the clipping cuts is
        // rounded).
        let outside = |plane: usize| (0..3).all(|i| distances[i][plane] < -1e-3 * corners[i].position[3].abs().max(1e-3));
        return if (0..6).any(outside) { None } else { EVERY };
    }
    // As `raster_triangle` has the corners: on its grid of 1/256 pixel.
    let fx = |v: f32| (v * SUB).round() as i64;
    let at = corners.map(|v| {
        let s = to_screen(setup, v.position);
        (fx(s.x), fx(s.y))
    });
    let area = (at[1].0 - at[0].0) * (at[2].1 - at[0].1) - (at[1].1 - at[0].1) * (at[2].0 - at[0].0);
    if area == 0 {
        return None;
    }
    let front = (area > 0) != setup.front_ccw;
    if (setup.cull == Cull::Front && front) || (setup.cull == Cull::Back && !front) {
        return None;
    }
    // The pixels with a sample (p * 256 + its place; one: the centre, 128)
    // within the corners' box, its edges in.
    let within = |values: [i64; 3], place: fn(&(f32, f32)) -> f32, from: i32, to: i32| {
        let (low, high) = (values[0].min(values[1]).min(values[2]), values[0].max(values[1]).max(values[2]));
        let samples = if setup.samples > 1 { sample_positions(setup.samples) } else { &[(0.5, 0.5)] };
        let places = samples.iter().map(|s| (place(s) * SUB) as i64);
        let (near, far) = places.fold((255, 0), |(near, far): (i64, i64), at| (near.min(at), far.max(at)));
        let first = ((low - far + 255) >> 8).max(i64::from(from));
        let end = (((high - near) >> 8) + 1).min(i64::from(to));
        (first < end).then_some((first as i32, end as i32))
    };
    within(at.map(|(x, _)| x), |s| s.0, setup.clip.x0, setup.clip.x1)?;
    within(at.map(|(_, y)| y), |s| s.1, setup.clip.y0, setup.clip.y1)
}
