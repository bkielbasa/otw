//! A triangle's rows against the fragments `triangle` hands out: the same
//! pixels in the same order, their depth, 1/w and values bit for bit.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{triangle, Convention};
use super::*;

/// A pixel's place, depth and 1/w, facing and values, as bits.
type Pixel = (i32, i32, u32, u32, bool, Vec<u32>);

fn one_by_one(setup: &Setup, corners: [&Vertex; 3], provoking: usize) -> Vec<Pixel> {
    let mut out = Vec::new();
    triangle(setup, corners, provoking, &mut |f| out.push((f.x, f.y, f.z.to_bits(), f.inv_w.to_bits(), f.front, f.values.iter().map(|v| v.to_bits()).collect())));
    out
}

/// The same from its rows, in pieces of `piece` pixels.
fn by_rows(spans: &Spans, values: usize, piece: usize) -> Vec<Pixel> {
    let mut out = Vec::new();
    let mut weights = Weights::default();
    let (y0, y1) = spans.rows();
    for y in y0..y1 {
        let (mut x, end) = spans.row(y);
        while x < end {
            let n = ((end - x) as usize).min(piece);
            spans.weigh(x, y, n, &mut weights);
            let columns: Vec<Vec<u32>> = (0..values)
                .map(|i| {
                    let mut column = vec![0; n];
                    spans.value(i, &weights, &mut column);
                    column
                })
                .collect();
            for k in 0..n {
                out.push((x + k as i32, y, weights.z[k].to_bits(), weights.inv_w[k].to_bits(), spans.front, columns.iter().map(|c| c[k]).collect()));
            }
            x += n as i32;
        }
    }
    out
}

fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*seed >> 8) as f32 / (1 << 24) as f32
}

/// `triangle` and the rows agree; how many pixels there were.
fn agree(setup: &Setup, v: &[Vertex; 3], provoking: usize, name: &str) -> usize {
    let corners = [&v[0], &v[1], &v[2]];
    let expected = one_by_one(setup, corners, provoking);
    match Spans::of(setup, corners, provoking) {
        Covered::Nothing => assert!(expected.is_empty(), "{name}"),
        Covered::Spans(spans) => {
            for piece in [SPAN, 5] {
                assert!(by_rows(&spans, v[0].values.len(), piece) == expected, "{name}, pieces of {piece}");
            }
        }
        Covered::Other => panic!("{name}: left to the rasterizer"),
    }
    expected.len()
}

#[test]
fn rows_are_the_fragments_the_rasterizer_makes() {
    let mut seed = 0x2140;
    let mut pixels = 0;
    for round in 0..600 {
        let convention = if round % 2 == 0 { Convention::OpenGl } else { Convention::Direct3D };
        let mut setup = Setup::new(convention, 97, 61);
        setup.clip = [Rect::new(0, 0, 97, 61), Rect::new(3, 7, 90, 9), Rect::new(13, 20, 14, 61)][round % 3];
        setup.flat = vec![false, round % 5 == 0];
        setup.linear = vec![false, false, round % 7 == 0];
        setup.cull = [Cull::None, Cull::None, Cull::Back, Cull::Front][round % 4];
        setup.front_ccw = round % 8 < 4;
        let grid = round % 3 == 1;
        let v: [Vertex; 3] = core::array::from_fn(|_| {
            // In the view, some corners on pixel centres and edges.
            let w = if round % 6 < 3 { 1.0 } else { 0.25 + 3.0 * noise(&mut seed) };
            let mut at = [noise(&mut seed), noise(&mut seed)];
            if grid {
                at = [(at[0] * 194.0).floor() / 194.0, (at[1] * 122.0).floor() / 122.0];
            }
            let position = [(at[0] * 2.0 - 1.0) * w, (at[1] * 2.0 - 1.0) * w, noise(&mut seed) * w, w];
            Vertex::new(position, (0..4).map(|k| if k == 3 { 0.75 } else { noise(&mut seed) * 9.0 - 3.0 }).collect())
        });
        pixels += agree(&setup, &v, round % 3, &format!("round {round}"));
    }
    assert!(pixels > 50_000, "{pixels} pixels");
}

#[test]
fn edges_on_pixel_centres_go_by_the_fill_rule() {
    // A rectangle whose sides run through pixel centres, as two triangles,
    // either way round; slivers; a triangle of no area.
    let setup = Setup::new(Convention::Direct3D, 16, 16);
    let at = |x: f32, y: f32| Vertex::new([x / 8.0 - 1.0, 1.0 - y / 8.0, 0.5, 1.0], vec![x, y]);
    let (a, b, c, d) = (at(2.5, 3.5), at(11.5, 3.5), at(11.5, 9.5), at(2.5, 9.5));
    let mut covered = 0;
    for t in [[&a, &b, &c], [&a, &c, &d], [&c, &b, &a], [&d, &c, &a]] {
        covered += agree(&setup, &t.map(Clone::clone), 0, "rectangle");
    }
    assert_eq!(covered, 2 * 9 * 6);
    assert!(agree(&setup, &[at(1.0, 1.0), at(15.0, 1.3), at(15.0, 1.6)], 0, "sliver") < 16);
    assert_eq!(agree(&setup, &[at(1.0, 1.0), at(5.0, 5.0), at(9.0, 9.0)], 0, "no area"), 0);
}

#[test]
fn what_rows_do_not_draw_is_left_to_the_rasterizer() {
    let plain = Setup::new(Convention::OpenGl, 16, 16);
    let v = |x: f32, y: f32, z: f32| Vertex::new([x, y, z, 1.0], Vec::new());
    let inside = [v(-0.5, -0.5, 0.0), v(0.5, -0.5, 0.0), v(0.0, 0.5, 0.0)];
    let other = |setup: &Setup, t: &[Vertex; 3]| matches!(Spans::of(setup, [&t[0], &t[1], &t[2]], 0), Covered::Other);
    assert!(!other(&plain, &inside));
    assert!(other(&plain, &[v(-0.5, -0.5, 0.0), v(1.5, -0.5, 0.0), v(0.0, 0.5, 0.0)]), "clipped");
    assert!(other(&plain, &[v(f32::NAN, -0.5, 0.0), v(0.5, -0.5, 0.0), v(0.0, 0.5, 0.0)]), "NaN");
    assert!(other(&Setup { wireframe: true, ..plain.clone() }, &inside));
    assert!(other(&Setup { samples: 4, ..plain.clone() }, &inside));
    assert!(other(&Setup { depth_bias: 0.1, ..plain.clone() }, &inside));
    assert!(other(&Setup { slope_bias: 1.0, ..plain }, &inside));
}
