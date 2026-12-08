//! The tessellator's patches: covered once, edges split as their factors
//! say, triangles all turned one way.

use super::*;

fn flat(domain: u32, p: [f32; 3]) -> (f32, f32) {
    if domain == TRIANGLE { (p[1], p[2]) } else { (p[0], p[1]) }
}

/// Signed areas of the triangles in the plane of the domain.
fn areas(domain: u32, t: &Tessellation) -> Vec<f32> {
    t.primitives
        .iter()
        .map(|tri| {
            let [a, b, c] = [0, 1, 2].map(|k| flat(domain, t.points[tri[k] as usize]));
            ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)) / 2.0
        })
        .collect()
}

/// The distinct points on an edge of the domain.
fn on_edge(t: &Tessellation, test: impl Fn([f32; 3]) -> bool) -> usize {
    let mut points: Vec<[u32; 3]> = t.points.iter().filter(|p| test(**p)).map(|p| p.map(|c| (c * 4096.0).round() as u32)).collect();
    points.sort();
    points.dedup();
    points.len()
}

fn factors(edges: [f32; 4], inside: [f32; 2]) -> Factors {
    Factors { edges, inside }
}

#[test]
fn factors_round_up_as_the_partitioning_says() {
    assert_eq!(segments(2.2, INTEGER, 64.0), 3);
    assert_eq!(segments(0.5, INTEGER, 64.0), 1);
    // The hardware takes pow2 for integer: rounding to a power of two is
    // the hull shader's (ProcessTessFactors).
    assert_eq!(segments(5.0, POW2, 64.0), 5);
    assert_eq!(segments(4.2, POW2, 64.0), 5);
    assert_eq!(segments(0.5, FRACTIONAL_ODD, 64.0), 1);
    assert_eq!(segments(63.5, FRACTIONAL_ODD, 64.0), 63);
    assert_eq!(segments(3.5, FRACTIONAL_ODD, 64.0), 5);
    assert_eq!(segments(3.5, FRACTIONAL_EVEN, 64.0), 4);
    assert_eq!(segments(1.0, FRACTIONAL_EVEN, 64.0), 2);
    assert_eq!(segments(100.0, INTEGER, 64.0), 64);
    // The hull shader's declared largest factor.
    assert_eq!(segments(20.0, INTEGER, 8.0), 8);
    assert_eq!(segments(f32::NAN, INTEGER, 64.0), 1);
}

#[test]
fn a_patch_with_a_zero_edge_is_culled() {
    let t = tessellate(TRIANGLE, INTEGER, OUTPUT_TRIANGLE_CW, &factors([4.0, 0.0, 4.0, 0.0], [4.0, 0.0]), 64.0);
    assert!(t.primitives.is_empty());
    let t = tessellate(QUAD, INTEGER, OUTPUT_TRIANGLE_CW, &factors([4.0, 4.0, f32::NAN, 4.0], [4.0, 4.0]), 64.0);
    assert!(t.primitives.is_empty());
}

#[test]
fn factors_of_one_give_the_patch_itself() {
    let t = tessellate(TRIANGLE, INTEGER, OUTPUT_TRIANGLE_CW, &factors([1.0; 4], [1.0; 2]), 64.0);
    assert_eq!(t.primitives.len(), 1);
    let t = tessellate(QUAD, INTEGER, OUTPUT_TRIANGLE_CW, &factors([1.0; 4], [1.0; 2]), 64.0);
    assert_eq!(t.primitives.len(), 2);
}

#[test]
fn triangles_cover_their_domain_once_whatever_the_factors() {
    for edges in [[1.0, 1.0, 1.0], [4.0, 4.0, 4.0], [2.0, 5.0, 3.0], [7.0, 1.0, 2.0], [16.0, 16.0, 16.0]] {
        for inside in [1.0, 2.0, 3.0, 4.0, 5.0, 8.0, 13.0] {
            let f = factors([edges[0], edges[1], edges[2], 0.0], [inside, 0.0]);
            let t = tessellate(TRIANGLE, INTEGER, OUTPUT_TRIANGLE_CW, &f, 64.0);
            let a = areas(TRIANGLE, &t);
            // All turned the same way (cw: as u, v, w go), none flat,
            // adding up to the domain's area: no gaps, no overlaps.
            assert!(a.iter().all(|&x| x > 0.0), "{edges:?} {inside}: {a:?}");
            let total: f32 = a.iter().sum();
            assert!((total - 0.5).abs() < 1e-4, "{edges:?} {inside}: {total}");
            // Each outer edge split by its own factor: u = 0 by edge 0,
            // v = 0 by edge 1, w = 0 by edge 2.
            for (k, &e) in edges.iter().enumerate() {
                assert_eq!(on_edge(&t, |p| p[k].abs() < 1e-6), e as usize + 1, "{edges:?} {inside}: edge {k}");
            }
        }
    }
}

#[test]
fn quads_cover_their_domain_once_whatever_the_factors() {
    for edges in [[1.0, 1.0, 1.0, 1.0], [4.0, 4.0, 4.0, 4.0], [2.0, 5.0, 3.0, 1.0], [8.0, 2.0, 8.0, 2.0]] {
        for inside in [[1.0, 1.0], [2.0, 2.0], [3.0, 5.0], [4.0, 1.0], [6.0, 9.0], [1.0, 7.0]] {
            let t = tessellate(QUAD, INTEGER, OUTPUT_TRIANGLE_CW, &factors(edges, inside), 64.0);
            let a = areas(QUAD, &t);
            assert!(a.iter().all(|&x| x > 0.0), "{edges:?} {inside:?}: {a:?}");
            let total: f32 = a.iter().sum();
            assert!((total - 1.0).abs() < 1e-4, "{edges:?} {inside:?}: {total}");
            // Edges u = 0, v = 0, u = 1, v = 1.
            let tests: [fn([f32; 3]) -> bool; 4] =
                [|p| p[0].abs() < 1e-6, |p| p[1].abs() < 1e-6, |p| (p[0] - 1.0).abs() < 1e-6, |p| (p[1] - 1.0).abs() < 1e-6];
            for k in 0..4 {
                assert_eq!(on_edge(&t, tests[k]), edges[k] as usize + 1, "{edges:?} {inside:?}: edge {k}");
            }
        }
    }
}

#[test]
fn a_uniform_quad_is_a_grid() {
    // Factor 2 everywhere: one ring of 2x2 and the centre, eight
    // triangles of a quarter cell each.
    let t = tessellate(QUAD, INTEGER, OUTPUT_TRIANGLE_CW, &factors([2.0; 4], [2.0; 2]), 64.0);
    assert_eq!(t.primitives.len(), 8);
    assert!(areas(QUAD, &t).iter().all(|&a| (a - 0.125).abs() < 1e-6));
}

#[test]
fn triangle_ccw_turns_them_the_other_way() {
    let f = factors([3.0, 3.0, 3.0, 0.0], [3.0, 0.0]);
    let t = tessellate(TRIANGLE, INTEGER, OUTPUT_TRIANGLE_CCW, &f, 64.0);
    assert!(areas(TRIANGLE, &t).iter().all(|&x| x < 0.0));
}

#[test]
fn isolines_are_lines_of_detail_segments() {
    // Detail 3 (by the partitioning), density 2.4: three lines at v = 0,
    // 1/3, 2/3, never v = 1.
    let t = tessellate(ISOLINE, INTEGER, OUTPUT_LINE, &factors([3.0, 2.4, 0.0, 0.0], [0.0; 2]), 64.0);
    assert_eq!(t.primitives.len(), 9);
    assert!(t.primitives.iter().all(|p| p.len() == 2));
    let mut vs: Vec<u32> = t.points.iter().map(|p| (p[1] * 3.0).round() as u32).collect();
    vs.dedup();
    assert_eq!(vs, [0, 1, 2]);
}

#[test]
fn point_and_line_output() {
    let f = factors([2.0, 2.0, 2.0, 0.0], [2.0, 0.0]);
    let triangles = tessellate(TRIANGLE, INTEGER, OUTPUT_TRIANGLE_CW, &f, 64.0);
    let points = tessellate(TRIANGLE, INTEGER, OUTPUT_POINT, &f, 64.0);
    assert_eq!(points.primitives.len(), points.points.len());
    let lines = tessellate(TRIANGLE, INTEGER, OUTPUT_LINE, &f, 64.0);
    assert_eq!(lines.primitives.len(), triangles.primitives.len() * 3);
}

fn near(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?} != {expected:?}");
    for (a, e) in actual.iter().zip(expected) {
        assert!((a - e).abs() < 2e-5, "{actual:?} != {expected:?}");
    }
}

#[test]
fn whole_factors_split_an_edge_evenly() {
    near(&edge_points(4.0, INTEGER, 64.0), &[0.0, 0.25, 0.5, 0.75, 1.0]);
    near(&edge_points(2.5, INTEGER, 64.0), &[0.0, 0.33333, 0.66667, 1.0]);
    near(&edge_points(3.0, POW2, 64.0), &[0.0, 0.33333, 0.66667, 1.0]);
    // An odd factor exactly: no fraction to blend.
    near(&edge_points(3.0, FRACTIONAL_ODD, 64.0), &[0.0, 0.33333, 0.66667, 1.0]);
    near(&edge_points(4.0, FRACTIONAL_EVEN, 64.0), &[0.0, 0.25, 0.5, 0.75, 1.0]);
}

#[test]
fn fractional_even_shrinks_the_two_middle_segments() {
    // 3.5: half 1.75, between the lattices of 2 (0.5) and 4 (0.25) at
    // 0.75 of the way: 0.5 * 0.25 + 0.25 * 0.75 = 0.3125.
    near(&edge_points(3.5, FRACTIONAL_EVEN, 64.0), &[0.0, 0.3125, 0.5, 0.6875, 1.0]);
    // Just above 2 the new points still sit on the middle one; just
    // below 4 they have reached the lattice of 4 (16.16 rounding).
    near(&edge_points(2.0 + 1.0 / 1024.0, FRACTIONAL_EVEN, 64.0), &[0.0, 0.49988, 0.5, 0.50012, 1.0]);
    near(&edge_points(3.999, FRACTIONAL_EVEN, 64.0), &[0.0, 0.25012, 0.5, 0.74988, 1.0]);
    // 5: six segments of 0.208, 0.083, 0.208 a side, none empty,
    // symmetric about the middle.
    let p = edge_points(5.0, FRACTIONAL_EVEN, 64.0);
    near(&p[..4], &[0.0, 0.20833, 0.29167, 0.5]);
    let segments: Vec<f32> = p.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(segments.iter().all(|&s| s > 0.0), "{segments:?}");
    for i in 0..segments.len() {
        assert!((segments[i] - segments[segments.len() - 1 - i]).abs() < 1e-4, "{segments:?}");
    }
}

#[test]
fn fractional_odd_grows_two_segments_out_of_their_neighbours() {
    // 3.5: half 2.25, between the lattices of 3 and 5 a quarter of the
    // way; the new points come in after point 1 (the split) and its
    // mirror: segments 0.3, 0.05, 0.3, 0.05, 0.3.
    near(&edge_points(3.5, FRACTIONAL_ODD, 64.0), &[0.0, 0.3, 0.35001, 0.64999, 0.7, 1.0]);
    // Just above 3 the new segments are nothing, just below 5 they are a
    // fifth like the others.
    near(&edge_points(3.001, FRACTIONAL_ODD, 64.0), &[0.0, 0.33327, 0.33336, 0.66664, 0.66673, 1.0]);
    near(&edge_points(4.999, FRACTIONAL_ODD, 64.0), &[0.0, 0.20006, 0.39996, 0.60004, 0.79994, 1.0]);
    // Between 1 and 3: two thin segments at the ends of a long middle one
    // (the split is point 0).
    near(&edge_points(1.5, FRACTIONAL_ODD, 64.0), &[0.0, 0.08333, 0.91667, 1.0]);
}

/// The most any point of `b` is from the nearest point of `a`.
fn farthest(a: &Tessellation, b: &Tessellation) -> f32 {
    b.points
        .iter()
        .map(|p| a.points.iter().map(|q| (0..3).map(|c| (p[c] - q[c]).powi(2)).sum::<f32>().sqrt()).fold(f32::INFINITY, f32::min))
        .fold(0.0, f32::max)
}

#[test]
fn a_fractional_factor_morphs_where_an_integer_one_pops() {
    let grown = |f: Factors, d: f32| Factors { edges: f.edges.map(|x| x + d), inside: f.inside.map(|x| x + d) };
    for (domain, f) in [(QUAD, factors([3.0; 4], [3.0; 2])), (TRIANGLE, factors([3.0, 3.0, 3.0, 0.0], [3.0, 0.0]))] {
        for partitioning in [FRACTIONAL_ODD, FRACTIONAL_EVEN] {
            // A hundredth more moves no point more than a hundredth.
            let before = tessellate(domain, partitioning, OUTPUT_TRIANGLE_CW, &grown(f, 0.01), 64.0);
            let after = tessellate(domain, partitioning, OUTPUT_TRIANGLE_CW, &grown(f, 0.02), 64.0);
            assert_eq!(before.primitives.len(), after.primitives.len());
            assert!(farthest(&before, &after) < 0.01, "{domain} {partitioning}: {}", farthest(&before, &after));
        }
        // Integer: 3 to 3.01 adds a whole segment, points jump.
        let before = tessellate(domain, INTEGER, OUTPUT_TRIANGLE_CW, &f, 64.0);
        let after = tessellate(domain, INTEGER, OUTPUT_TRIANGLE_CW, &grown(f, 0.01), 64.0);
        assert!(farthest(&before, &after) > 0.05);
    }
}

#[test]
fn inner_rings_sit_on_the_inside_factors_points() {
    // Fractional even 3.5 everywhere: ring 1 of the quad at 0.3125, its
    // sides through 0.5 and 0.6875; the centre point at 0.5.
    let t = tessellate(QUAD, FRACTIONAL_EVEN, OUTPUT_TRIANGLE_CW, &factors([3.5; 4], [3.5; 2]), 64.0);
    let has = |u: f32, v: f32| t.points.iter().any(|p| (p[0] - u).abs() < 1e-4 && (p[1] - v).abs() < 1e-4);
    for (u, v) in [(0.3125, 0.3125), (0.5, 0.3125), (0.6875, 0.3125), (0.6875, 0.6875), (0.5, 0.5), (0.3125, 0.0), (0.0, 0.6875)] {
        assert!(has(u, v), "({u}, {v})");
    }
    // A triangle's ring 1 is two thirds of the inside factor's point 1
    // in from each edge.
    let t = tessellate(TRIANGLE, FRACTIONAL_ODD, OUTPUT_TRIANGLE_CW, &factors([3.5, 3.5, 3.5, 0.0], [3.5, 0.0]), 64.0);
    let s = 0.3 * 2.0 / 3.0;
    assert!(t.points.iter().any(|p| (p[0] - s).abs() < 1e-4 && (p[1] - s).abs() < 1e-4 && (p[2] - (1.0 - 2.0 * s)).abs() < 1e-4));
}

#[test]
fn fractional_patches_cover_their_domain_once() {
    for partitioning in [FRACTIONAL_ODD, FRACTIONAL_EVEN, POW2] {
        for edges in [[1.0, 1.0, 1.0, 1.0], [3.5, 3.5, 3.5, 3.5], [2.7, 5.3, 1.2, 7.9], [9.6, 2.1, 4.4, 3.3]] {
            for inside in [[1.0, 1.0], [3.5, 3.5], [2.2, 6.6], [7.1, 1.4], [12.5, 4.25]] {
                let t = tessellate(QUAD, partitioning, OUTPUT_TRIANGLE_CW, &factors(edges, inside), 64.0);
                let a = areas(QUAD, &t);
                assert!(a.iter().all(|&x| x >= 0.0), "{partitioning} {edges:?} {inside:?}: {a:?}");
                let total: f32 = a.iter().sum();
                assert!((total - 1.0).abs() < 1e-4, "{partitioning} {edges:?} {inside:?}: {total}");
                let f = factors([edges[0], edges[1], edges[2], 0.0], [inside[0], 0.0]);
                let t = tessellate(TRIANGLE, partitioning, OUTPUT_TRIANGLE_CW, &f, 64.0);
                let a = areas(TRIANGLE, &t);
                assert!(a.iter().all(|&x| x >= 0.0), "{partitioning} {edges:?} {inside:?}: {a:?}");
                let total: f32 = a.iter().sum();
                assert!((total - 0.5).abs() < 1e-4, "{partitioning} {edges:?} {inside:?}: {total}");
                // The v = 0 edge has its factor's points.
                let mut on_edge: Vec<f32> = t.points.iter().filter(|p| p[1] == 0.0).map(|p| p[2]).collect();
                on_edge.sort_by(f32::total_cmp);
                on_edge.dedup();
                near(&on_edge, &edge_points(edges[1], partitioning, 64.0));
            }
        }
    }
}

#[test]
fn fractional_odd_keeps_a_picture_frame_inside_edges_above_one() {
    // Inside 1, an edge 2: the inside is forced just above 1, so a ring
    // sits (all but) on the corners instead of the patch being one
    // triangle.
    let t = tessellate(TRIANGLE, FRACTIONAL_ODD, OUTPUT_TRIANGLE_CW, &factors([2.0, 1.0, 1.0, 0.0], [1.0, 0.0]), 64.0);
    assert!(t.primitives.len() > 3);
    let total: f32 = areas(TRIANGLE, &t).iter().sum();
    assert!((total - 0.5).abs() < 1e-4);
    // All 1: the patch itself.
    let t = tessellate(TRIANGLE, FRACTIONAL_ODD, OUTPUT_TRIANGLE_CW, &factors([1.0; 4], [1.0; 2]), 64.0);
    assert_eq!(t.primitives.len(), 1);
}

#[test]
fn isoline_detail_is_fractional_too() {
    let t = tessellate(ISOLINE, FRACTIONAL_EVEN, OUTPUT_LINE, &factors([3.5, 1.0, 0.0, 0.0], [0.0; 2]), 64.0);
    let us: Vec<f32> = t.points.iter().map(|p| p[0]).collect();
    near(&us, &[0.0, 0.3125, 0.5, 0.6875, 1.0]);
}
