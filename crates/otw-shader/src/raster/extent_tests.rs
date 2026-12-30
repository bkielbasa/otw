//! The rows a triangle may draw on (#2979) against what the rasterizer
//! makes of it, for many triangles of every size and place.

#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{extent::rows, triangle, Convention, Cull, Rect, Setup, Vertex};

/// Numbers in [0, 1) that are the same each run.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The first and last rows it makes fragments on.
fn drawn(setup: &Setup, corners: [&Vertex; 3]) -> Option<(i32, i32)> {
    let mut seen: Option<(i32, i32)> = None;
    triangle(setup, corners, 0, &mut |f| {
        seen = Some(seen.map_or((f.y, f.y), |(top, bottom)| (top.min(f.y), bottom.max(f.y))));
    });
    seen
}

#[test]
fn no_row_a_triangle_draws_on_is_left_out() {
    let mut numbers = Numbers(7);
    let (mut some, mut none, mut left_out) = (0, 0, 0);
    for round in 0..24_000 {
        let mut setup = Setup::new(if round % 2 == 0 { Convention::OpenGl } else { Convention::Direct3D }, 64, 48);
        setup.cull = [Cull::None, Cull::Back, Cull::Front][round % 3];
        setup.front_ccw = round % 5 != 0;
        setup.samples = [1, 1, 2, 4][round / 7 % 4];
        if round % 4 == 0 {
            setup.clip = Rect::new(5, 9, 40, 31);
        }
        // From a fraction of a pixel to larger than the view, some of
        // them across its edges, at different w.
        let size = [0.02, 0.05, 0.4, 2.5][round / 3 % 4];
        let (x, y) = (numbers.next() * 2.4 - 1.2, numbers.next() * 2.4 - 1.2);
        let corners: [Vertex; 3] = core::array::from_fn(|_| {
            let w = 0.5 + numbers.next();
            let mut at = |c: f32| (c + (numbers.next() - 0.5) * size) * w;
            Vertex::new([at(x), at(y), at(0.5), w], Vec::new())
        });
        let corners = [&corners[0], &corners[1], &corners[2]];
        match (rows(&setup, corners), drawn(&setup, corners)) {
            (Some((top, bottom)), Some((first, last))) => {
                assert!(top <= first && last < bottom, "round {round}: rows {top}..{bottom}, drawn {first}..={last}");
                some += 1;
            }
            (None, Some(at)) => panic!("round {round}: taken to draw nothing, drawn {at:?}"),
            (None, None) => left_out += 1,
            (Some(_), None) => none += 1,
        }
    }
    // It leaves out most of those that draw nothing (not the small ones
    // whose rows have a centre but whose fragments miss it sideways).
    assert!(some > 5000 && left_out > 5000 && none < left_out / 2, "{some} drawn, {left_out} left out, {none} not");
}

#[test]
fn edges_have_every_row_and_samples_are_where_they_are() {
    // Smaller than a pixel, between the centres.
    let corners = [[0.001, 0.001], [0.004, 0.001], [0.001, 0.004]].map(|[x, y]| Vertex::new([x, y, 0.5, 1.0], Vec::new()));
    let corners = [&corners[0], &corners[1], &corners[2]];
    let mut setup = Setup::new(Convention::OpenGl, 64, 48);
    assert_eq!(rows(&setup, corners), None);
    // Between the four samples of the pixel (32, 23) too; larger, on the
    // first of them (0.375, 0.125 of the pixel).
    setup.samples = 4;
    assert_eq!(rows(&setup, corners), None);
    let larger = [[0.001, 0.041], [0.02, 0.041], [0.001, 0.03]].map(|[x, y]| Vertex::new([x, y, 0.5, 1.0], Vec::new()));
    assert_eq!(rows(&setup, [&larger[0], &larger[1], &larger[2]]), Some((23, 24)));
    setup.samples = 1;
    setup.wireframe = true;
    assert_eq!(rows(&setup, corners), Some((i32::MIN, i32::MAX)));
    setup.cull = Cull::Both;
    assert_eq!(rows(&setup, corners), None);
}
