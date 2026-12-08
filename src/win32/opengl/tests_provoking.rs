//! glProvokingVertex (#240): flat values from each primitive's first
//! or last vertex, for every primitive type, drawn directly and taken
//! whole (outlined polygons, lines against a user clip plane).

use super::clip::GL_CLIP_PLANE0;
use super::context::*;

/// Each vertex its own colour.
const PALETTE: [[f32; 4]; 6] = [
    [1.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 1.0],
    [0.0, 0.0, 1.0, 1.0],
    [1.0, 1.0, 0.0, 1.0],
    [0.0, 1.0, 1.0, 1.0],
    [1.0, 0.0, 1.0, 1.0],
];

fn byte(colour: [f32; 4]) -> [u8; 3] {
    [colour[0], colour[1], colour[2]].map(|v| (v * 255.0 + 0.5) as u8)
}

/// A 16x16 context with a 2D projection (y up), flat shading, and the
/// convention `first`.
fn context(first: bool) -> Context {
    let mut c = Context::new(16, 16);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, 16.0, 0.0, 16.0, -10.0, 10.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c.command(Cmd::ShadeModel(GL_FLAT));
    c.provoking_first = first;
    c
}

fn draw(c: &mut Context, mode: u32, vertices: &[(f32, f32)]) {
    c.command(Cmd::Begin(mode));
    for (i, &(x, y)) in vertices.iter().enumerate() {
        c.command(Cmd::Color(PALETTE[i]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
}

fn at(c: &Context, x: i32, y: i32) -> [u8; 3] {
    let p = c.read(x, y).unwrap();
    [p[0], p[1], p[2]].map(|v| (v * 255.0 + 0.5) as u8)
}

/// (mode, vertices, a pixel inside one primitive, that primitive's
/// first vertex, its last vertex), the provoking vertices by the
/// ARB_provoking_vertex table.
#[allow(clippy::type_complexity)]
fn cases() -> Vec<(&'static str, u32, Vec<(f32, f32)>, (i32, i32), usize, usize)> {
    vec![
        ("triangles", GL_TRIANGLES, vec![(0.0, 0.0), (16.0, 0.0), (0.0, 16.0)], (3, 3), 0, 2),
        // The second triangle: 1, 2, 3.
        ("triangle strip", GL_TRIANGLE_STRIP, vec![(0.0, 0.0), (0.0, 16.0), (16.0, 0.0), (16.0, 16.0)], (13, 13), 1, 3),
        // The second triangle: 0, 2, 3; its first is the fan's 2.
        ("triangle fan", GL_TRIANGLE_FAN, vec![(0.0, 0.0), (16.0, 0.0), (16.0, 16.0), (0.0, 16.0)], (3, 12), 2, 3),
        ("quads", GL_QUADS, vec![(0.0, 0.0), (16.0, 0.0), (16.0, 16.0), (0.0, 16.0)], (8, 8), 0, 3),
        // The second quad: 2, 3, 4, 5.
        ("quad strip", GL_QUAD_STRIP, vec![(0.0, 0.0), (0.0, 16.0), (8.0, 0.0), (8.0, 16.0), (16.0, 0.0), (16.0, 16.0)], (12, 8), 2, 5),
        // A polygon's is its first under both.
        ("polygon", GL_POLYGON, vec![(0.0, 0.0), (16.0, 0.0), (16.0, 16.0), (8.0, 16.0), (0.0, 16.0)], (8, 8), 0, 0),
        // The second line: 2, 3.
        ("lines", GL_LINES, vec![(0.0, 2.5), (16.0, 2.5), (0.0, 8.5), (16.0, 8.5)], (8, 8), 2, 3),
        // The second segment: 1, 2.
        ("line strip", GL_LINE_STRIP, vec![(0.0, 2.5), (15.5, 2.5), (15.5, 16.0)], (15, 8), 1, 2),
        // The closing segment: 3, then 0.
        ("line loop", GL_LINE_LOOP, vec![(2.5, 13.5), (2.5, 2.5), (13.5, 2.5), (13.5, 13.5)], (8, 13), 3, 0),
    ]
}

#[test]
fn flat_values_come_from_the_provoking_vertex_of_each_primitive_type() {
    for (what, mode, vertices, (x, y), first, last) in cases() {
        for (convention, expected) in [(true, first), (false, last)] {
            let mut c = context(convention);
            draw(&mut c, mode, &vertices);
            assert_eq!(at(&c, x, y), byte(PALETTE[expected]), "{what}, first convention {convention}");
        }
    }
}

#[test]
fn primitives_taken_whole_follow_the_convention_too() {
    // Lines against a user clip plane that keeps everything, and
    // polygons drawn as their outlines: `Context::assemble`'s path.
    for (what, mode, vertices, (x, y), first, last) in cases() {
        if !matches!(mode, GL_LINES | GL_LINE_STRIP | GL_LINE_LOOP) {
            continue;
        }
        for (convention, expected) in [(true, first), (false, last)] {
            let mut c = context(convention);
            c.command(Cmd::ClipPlane(GL_CLIP_PLANE0, [0.0, 0.0, 0.0, 1.0]));
            c.command(Cmd::Enable(GL_CLIP_PLANE0, true));
            draw(&mut c, mode, &vertices);
            assert_eq!(at(&c, x, y), byte(PALETTE[expected]), "{what} clipped, first convention {convention}");
        }
    }
    for (convention, expected) in [(true, 0), (false, 2)] {
        let mut c = context(convention);
        c.command(Cmd::PolygonMode(GL_FRONT_AND_BACK, GL_LINE));
        draw(&mut c, GL_TRIANGLES, &[(2.5, 2.5), (13.5, 2.5), (2.5, 13.5)]);
        // The bottom edge, from 0 to 1.
        assert_eq!(at(&c, 8, 2), byte(PALETTE[expected]), "outlined triangle, first convention {convention}");
    }
}

#[test]
fn smooth_shading_is_untouched_by_the_convention() {
    let mut c = context(true);
    c.command(Cmd::ShadeModel(0x1D01));
    draw(&mut c, GL_QUADS, &[(0.0, 0.0), (16.0, 0.0), (16.0, 16.0), (0.0, 16.0)]);
    // Near vertex 0 (red) and vertex 2 (blue).
    let (low, high) = (at(&c, 0, 0), at(&c, 15, 15));
    assert!(low[0] > 200 && low[2] < 60, "{low:?}");
    assert!(high[2] > 200 && high[0] < 60, "{high:?}");
}

#[test]
fn gl_provoking_vertex_reads_back() {
    let mut c = context(false);
    assert_eq!(super::modern::get_values(&c, 0x8E4F), Some(vec![f64::from(0x8E4Eu32)]));
    c.provoking_first = true;
    assert_eq!(super::modern::get_values(&c, 0x8E4F), Some(vec![f64::from(0x8E4Du32)]));
    // Quads follow the convention.
    assert_eq!(super::modern::get_values(&c, 0x8E4C), Some(vec![1.0]));
}
