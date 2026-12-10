//! Fragment shaders a 2x2 quad at a time (#323): the same pictures as a
//! fragment at a time, derivatives between the lanes (y upwards, as GL's
//! window), a discarded fragment that goes on as a helper, and what it
//! costs (`gl_quads_bench`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{ProgramObject, ShaderObject, GL_FRAGMENT_SHADER};
use super::shading::{FRAGMENT_AT_A_TIME, QUADS};

/// A context with a 2D projection of [0, w] x [0, h] (y up).
fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -1.0, 1.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

fn use_program(c: &mut Context, fs: &str) {
    let mut s = ShaderObject { kind: GL_FRAGMENT_SHADER, source: fs.to_string(), ..ShaderObject::default() };
    s.compile();
    assert!(s.status, "{}", s.log);
    let mut p = ProgramObject::default();
    p.link(&[(s.stage(), s.compiled.clone())]);
    assert!(p.status, "{}", p.log);
    let at = p.uniform_location("s");
    if at >= 0 {
        assert!(p.set_uniform(at, 1, 'i', 1, &[0]));
    }
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
}

/// Triangles with corners `(x, y, s, t)`, colour by vertex.
fn triangles(c: &mut Context, corners: &[(f32, f32, f32, f32)]) {
    c.command(Cmd::Begin(GL_TRIANGLES));
    for (i, &(x, y, s, t)) in corners.iter().enumerate() {
        c.command(Cmd::Color([s, t, (i % 3) as f32 * 0.5, 1.0]));
        c.command(Cmd::TexCoord([s, t, s * t, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
}

/// A texture of `size` x `size` with all its levels (each a pattern of
/// its own), filtered by `min_filter`, bound as texture 1.
fn mipmapped(c: &mut Context, size: u32, min_filter: u32) {
    c.command(Cmd::BindTexture(1));
    c.command(Cmd::TexParameter(0x2801, [min_filter as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameter(0x2800, [0x2601 as f32, 0.0, 0.0, 0.0]));
    let (mut level, mut n) = (0u32, size);
    loop {
        let texels = (0..n * n).map(|i| 0xFF00_0000 | (i.wrapping_mul(2_654_435_761) ^ level.wrapping_mul(0x9E37_79B9)) & 0x00FF_FFFF).collect();
        c.command(Cmd::TexImage(level, n, n, texels));
        if n == 1 {
            break;
        }
        (level, n) = (level + 1, n / 2);
    }
}

/// Programs that take derivatives (explicit, `fwidth`, a mipmapped
/// texture's level), discard, and branch per fragment; and some that
/// take none.
const PROGRAMS: &[(&str, bool)] = &[
    ("uniform sampler2D s; void main() { gl_FragColor = texture2D(s, gl_TexCoord[0].st * 3.0); }", true),
    (
        "void main() { vec2 p = gl_TexCoord[0].st - 0.5; float d = length(p) - 0.3; float w = fwidth(d); \
         gl_FragColor = vec4(gl_Color.rgb * clamp(0.5 - d / w, 0.0, 1.0), 1.0); }",
        true,
    ),
    (
        "void main() { gl_FragColor = vec4(dFdx(gl_TexCoord[0].s) * 8.0, -dFdy(gl_TexCoord[0].t) * 8.0, \
         fwidth(gl_FragCoord.x + gl_FragCoord.y) * 0.25, 1.0); }",
        true,
    ),
    (
        "uniform sampler2D s; void main() { if (gl_TexCoord[0].p > 0.2) discard; \
         vec4 c = texture2D(s, gl_TexCoord[0].st * 2.0); gl_FragColor = c + vec4(dFdx(gl_TexCoord[0].s), dFdy(gl_TexCoord[0].t), 0.0, 0.0); }",
        true,
    ),
    (
        "void main() { float a = 0.0; for (int i = 0; i < 6; i++) { if (float(i) > gl_TexCoord[0].s * 6.0) break; a += sin(gl_FragCoord.x * 0.1 * float(i)); } \
         if (gl_TexCoord[0].t > 0.7) discard; gl_FragColor = vec4(fract(a), gl_Color.g, gl_FragCoord.y / 64.0, 1.0); }",
        false,
    ),
    ("void main() { gl_FragColor = vec4(sqrt(gl_TexCoord[0].s), gl_Color.b * gl_TexCoord[0].t, sin(gl_FragCoord.x), 1.0); }", false),
];

/// Draw each program over uneven triangles and an aligned rectangle into
/// a `w` x `h` window, a fragment at a time or a quad at a time: the
/// pictures, and the quads and helper lanes run.
fn draw_all(w: u32, h: u32, by_fragment: bool) -> (Vec<Vec<u32>>, (u32, u32)) {
    FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
    QUADS.with(|n| n.set((0, 0)));
    let mut pictures = Vec::new();
    for (fs, _) in PROGRAMS {
        let mut c = context(w, h);
        mipmapped(&mut c, 32, 0x2703); // LINEAR_MIPMAP_LINEAR
        c.command(Cmd::Enable(GL_TEXTURE_2D, true));
        use_program(&mut c, fs);
        let (wf, hf) = (w as f32, h as f32);
        triangles(
            &mut c,
            &[
                (0.37, 0.61, 0.0, 0.0),
                (wf * 0.83, 1.29, 1.0, 0.13),
                (wf * 0.41, hf * 0.93, 0.31, 1.0),
                (wf * 0.95, hf * 0.11, 0.9, 0.2),
                (wf * 0.99, hf * 0.97, 0.0, 0.8),
                (wf * 0.53, hf * 0.71, 0.6, 0.6),
                (4.0, 4.0, 0.0, 0.0),
                (20.0, 4.0, 1.0, 0.0),
                (4.0, 20.0, 0.0, 1.0),
            ],
        );
        pictures.push(c.color.clone());
    }
    FRAGMENT_AT_A_TIME.with(|f| f.set(false));
    (pictures, QUADS.with(core::cell::Cell::get))
}

#[test]
fn fragment_programs_draw_the_same_a_quad_at_a_time() {
    // An odd height: GL's window y and the rasterizer's rows have
    // different parities.
    let (quads, (count, helpers)) = draw_all(45, 37, false);
    let (fragments, (none, _)) = draw_all(45, 37, true);
    assert_eq!(none, 0, "a fragment at a time runs no quads");
    assert!(count > 1000 && helpers > 100, "{count} quads, {helpers} helper lanes");
    for (i, ((q, f), (fs, derivatives))) in quads.iter().zip(&fragments).zip(PROGRAMS).enumerate() {
        let drawn = q.iter().filter(|&&p| p != 0).count();
        assert!(drawn > 400, "program {i}: {drawn} pixels drawn");
        let differ: Vec<usize> = (0..q.len()).filter(|&k| q[k] != f[k]).collect();
        if !derivatives {
            // No derivatives: every lane is the fragment's own run.
            assert!(differ.is_empty(), "program {i} ({fs}): {} pixels differ", differ.len());
            continue;
        }
        // With derivatives, a covered neighbour's values are now the
        // rasterizer's rather than the plane's: off by a rounding at
        // most, which a byte hardly sees; a discarded neighbour's
        // derivatives are now right (they were 0).
        let channel = |p: u32, s: u32| (p >> s & 0xFF) as i32;
        let worst = differ.iter().map(|&k| [0, 8, 16, 24].map(|s| (channel(q[k], s) - channel(f[k], s)).abs()).into_iter().max().unwrap_or(0)).max().unwrap_or(0);
        println!("program {i}: {} of {drawn} pixels differ, by {worst} at most", differ.len());
        if i < 3 {
            assert!(differ.len() * 50 <= drawn && worst <= 1, "program {i}: {} pixels differ, by up to {worst}", differ.len());
        }
    }
}

#[test]
fn a_rectangle_on_pixel_boundaries_draws_bit_for_bit_as_before() {
    // Exact values everywhere (corners on pixel edges, w = 1): the
    // neighbours' values are the same both ways, so is every bit.
    for (i, (fs, _)) in PROGRAMS.iter().enumerate() {
        let draw = |by_fragment: bool| {
            FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
            let mut c = context(32, 24);
            mipmapped(&mut c, 16, 0x2703);
            use_program(&mut c, fs);
            triangles(&mut c, &[(2.0, 2.0, 0.0, 0.0), (30.0, 2.0, 1.0, 0.0), (30.0, 22.0, 1.0, 1.0), (2.0, 2.0, 0.0, 0.0), (30.0, 22.0, 1.0, 1.0), (2.0, 22.0, 0.0, 1.0)]);
            FRAGMENT_AT_A_TIME.with(|f| f.set(false));
            c.color
        };
        let (quads, fragments) = (draw(false), draw(true));
        let differ = quads.iter().zip(&fragments).filter(|(a, b)| a != b).count();
        if i == 3 {
            // The discard: its neighbours' derivatives were 0 before.
            continue;
        }
        assert_eq!(differ, 0, "program {i}: {fs}");
    }
}

#[test]
fn a_discarded_fragment_still_gives_its_neighbours_their_derivatives() {
    // The left column of each quad is discarded; the right one's dFdx(s)
    // needs the left one's s (discard "keeps running as a helper").
    let fs = "void main() { if (mod(gl_FragCoord.x, 2.0) < 1.0) discard; gl_FragColor = vec4(dFdx(gl_TexCoord[0].s) * 4.0, 0.0, 0.0, 1.0); }";
    for (by_fragment, red) in [(false, 128), (true, 0)] {
        FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
        let mut c = context(8, 4);
        use_program(&mut c, fs);
        // s grows by 1/8 a pixel: dFdx(s) * 4 = 0.5.
        triangles(&mut c, &[(0.0, 0.0, 0.0, 0.0), (8.0, 0.0, 1.0, 0.0), (8.0, 4.0, 1.0, 1.0), (0.0, 0.0, 0.0, 0.0), (8.0, 4.0, 1.0, 1.0), (0.0, 4.0, 0.0, 1.0)]);
        FRAGMENT_AT_A_TIME.with(|f| f.set(false));
        let p = c.read(3, 1).unwrap();
        assert_eq!((p[0] * 255.0 + 0.5) as u32, red, "a fragment at a time: {by_fragment}");
        assert_eq!(c.read(2, 1).unwrap()[3], 0.0, "discarded");
    }
}

/// Fragment programs over a 512 x 512 window, a fragment at a time and a
/// quad at a time (`cargo test --profile profiling gl_quads_bench --
/// --ignored --nocapture`).
#[test]
#[ignore = "a benchmark: `cargo test --profile profiling gl_quads_bench -- --ignored --nocapture`"]
fn gl_quads_bench() {
    let names = ["mipmapped texture", "fwidth circle", "dFdx/dFdy", "discard + texture", "loop + discard", "math"];
    for ((fs, _), name) in PROGRAMS.iter().zip(names) {
        let mut times = Vec::new();
        let mut pictures = Vec::new();
        for by_fragment in [true, false] {
            FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
            let mut c = context(512, 512);
            mipmapped(&mut c, 256, 0x2703);
            use_program(&mut c, fs);
            let started = std::time::Instant::now();
            triangles(&mut c, &[(0.0, 0.0, 0.0, 0.0), (512.0, 0.0, 1.0, 0.0), (512.0, 512.0, 1.0, 1.0), (0.0, 0.0, 0.0, 0.0), (512.0, 512.0, 1.0, 1.0), (0.0, 512.0, 0.0, 1.0)]);
            times.push(started.elapsed());
            pictures.push(c.color.clone());
        }
        FRAGMENT_AT_A_TIME.with(|f| f.set(false));
        let same = pictures[0] == pictures[1];
        let us = |t: std::time::Duration| t.as_secs_f64() * 1e6 / (512.0 * 512.0);
        eprintln!(
            "{name:20} fragments {:7.1} ms ({:.2} µs/pixel), quads {:7.1} ms ({:.2} µs/pixel): {:.1} x, same picture: {same}",
            times[0].as_secs_f64() * 1e3,
            us(times[0]),
            times[1].as_secs_f64() * 1e3,
            us(times[1]),
            times[0].as_secs_f64() / times[1].as_secs_f64()
        );
    }
}
