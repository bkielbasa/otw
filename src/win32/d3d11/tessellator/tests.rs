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
    assert_eq!(segments(5.0, POW2, 64.0), 8);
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
