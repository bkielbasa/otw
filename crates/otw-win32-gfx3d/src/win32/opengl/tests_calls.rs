//! Fragment shaders with functions of their own (subroutines) a quad at
//! a time (#2054): the same pictures as a fragment at a time, with
//! returns, discards, loops and calls that only some of a quad's pixels
//! take.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{ProgramObject, ShaderObject, GL_FRAGMENT_SHADER};
use super::shading::{FRAGMENT_AT_A_TIME, QUADS};

/// Programs whose functions return early, discard, loop, call each
/// other, take `out` and `inout` arguments, and are called by only some
/// pixels; none takes derivatives.
const PROGRAMS: &[&str] = &[
    // An early return in an if, the other return in its else.
    "float f(float x) { if (x > 0.4) { return x * 0.5; } else { return 1.0 - x; } }
     void main() { gl_FragColor = vec4(f(gl_TexCoord[0].s), f(gl_TexCoord[0].t), 0.25, 1.0); }",
    // An early return in a loop, a fall-through return after it.
    "float steps(float x) { float a = 0.0; for (int i = 0; i < 8; i++) { a += 0.1; if (a > x) return a; } return -1.0; }
     void main() { float s = steps(gl_TexCoord[0].s); gl_FragColor = vec4(s, s < 0.0 ? 1.0 : 0.0, gl_Color.b, 1.0); }",
    // A discard in a function, called by some pixels only.
    "void cut(float x) { if (x > 0.7) discard; }
     void main() { if (gl_TexCoord[0].t > 0.3) cut(gl_TexCoord[0].s); gl_FragColor = vec4(gl_Color.rgb, 1.0); }",
    // Nested calls, out and inout arguments, a void function's early return.
    "float sq(float x) { return x * x; }
     void both(float x, out float a, inout float b) { a = sq(x) + sq(b); if (x < 0.2) return; b = b * 0.5 + sq(x); }
     void main() { float a; float b = gl_TexCoord[0].t; both(gl_TexCoord[0].s, a, b); gl_FragColor = vec4(fract(a), b, gl_FragCoord.x / 64.0, 1.0); }",
    // A call in a loop, the function returning from inside its own loop.
    "float first(float x, float step) { for (int i = 1; i < 6; i++) { if (float(i) * step > x) return float(i) / 6.0; } return 0.0; }
     void main() { float a = 0.0; for (int k = 0; k < 3; k++) { a += first(gl_TexCoord[0].s + float(k) * 0.1, 0.2); if (a > 1.2) break; }
       gl_FragColor = vec4(a / 3.0, gl_Color.g, gl_TexCoord[0].t, 1.0); }",
];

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
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
}

/// Uneven triangles over a `w` x `h` window, a fragment at a time or a
/// quad at a time: the picture and the quads run.
fn draw(fs: &str, w: u32, h: u32, by_fragment: bool) -> (Vec<u32>, u32) {
    FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
    QUADS.with(|n| n.set((0, 0, 0)));
    let mut c = context(w, h);
    use_program(&mut c, fs);
    let (wf, hf) = (w as f32, h as f32);
    let corners = [(0.37, 0.61, 0.0, 0.0), (wf * 0.83, 1.29, 1.0, 0.13), (wf * 0.41, hf * 0.93, 0.31, 1.0), (wf * 0.95, hf * 0.11, 0.9, 0.2), (wf * 0.99, hf * 0.97, 0.0, 0.8), (wf * 0.53, hf * 0.71, 0.6, 0.6)];
    c.command(Cmd::Begin(GL_TRIANGLES));
    for (i, &(x, y, s, t)) in corners.iter().enumerate() {
        c.command(Cmd::Color([s, t, (i % 3) as f32 * 0.5, 1.0]));
        c.command(Cmd::TexCoord([s, t, s * t, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    FRAGMENT_AT_A_TIME.with(|f| f.set(false));
    (c.color, QUADS.with(core::cell::Cell::get).0)
}

#[test]
fn programs_with_functions_run_a_quad_at_a_time_and_draw_the_same() {
    for (i, fs) in PROGRAMS.iter().enumerate() {
        let (quads, count) = draw(fs, 45, 37, false);
        let (fragments, _) = draw(fs, 45, 37, true);
        assert!(count > 100, "program {i}: {count} quads (it did not run a quad at a time)");
        let drawn = quads.iter().filter(|&&p| p != 0).count();
        assert!(drawn > 300, "program {i}: {drawn} pixels drawn");
        let differ = quads.iter().zip(&fragments).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "program {i} ({fs}): {differ} pixels differ");
    }
}

#[test]
fn a_discard_in_a_function_leaves_its_pixels_undrawn() {
    let (quads, _) = draw(PROGRAMS[2], 45, 37, false);
    let (fragments, _) = draw(PROGRAMS[2], 45, 37, true);
    assert_eq!(quads, fragments);
    // Some covered pixels were cut (the triangles cover most of it).
    let drawn = quads.iter().filter(|&&p| p != 0).count();
    let (all, _) = draw("void main() { gl_FragColor = vec4(gl_Color.rgb, 1.0); }", 45, 37, false);
    let covered = all.iter().filter(|&&p| p != 0).count();
    assert!(drawn + 50 < covered, "{drawn} of {covered} pixels drawn");
}
