//! Copies left out of a plan (#2054): programs the GLSL compiler fills
//! with copies, planned with them left out, run a quad at a time as the
//! same program decoded instruction by instruction does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::dxbc::testing::planned_quad_runs_as_the_plain_quad;
use crate::glsl::{compile, link, StageKind};

/// Fragment programs with copies of every kind: swizzled and partial
/// ones, copies whose source is written again before (or after) they
/// are read, swaps, copies read in a loop's next turn or after a branch,
/// and arguments and results of functions.
const PROGRAMS: &[&str] = &[
    // Swizzles of swizzles, a copy into part of a vector.
    "varying vec4 a; void main() { vec4 v = a.wzyx; vec3 w = v.zxy; vec4 u = vec4(w.yx, v.w, 1.0); u.x = w.z; gl_FragColor = u * 0.5 + a; }",
    // A swap: each copy's source is written before its copy is read.
    "varying vec4 a; void main() { vec4 x = a; vec4 y = a.yzwx; vec4 t = x; x = y; y = t; x.y = x.y + 1.0; t = x; x = y * 2.0; gl_FragColor = x - t + y; }",
    // A copy read again in a loop's next turn, and after an if.
    "varying vec4 a; void main() { vec4 acc = vec4(0.0); vec4 c = a; for (int i = 0; i < 3; i++) { vec4 p = c; c = p.yzwx * 0.5; acc += p; } if (a.x > 0.5) { acc = c; } vec4 r = acc; gl_FragColor = r; }",
    // Arguments and results of functions.
    "varying vec4 a; vec3 f(vec3 x, float k) { vec3 y = x; return y.zyx * k; } float g(vec2 p) { vec2 q = p; return dot(q, q.yx); }
      void main() { vec3 r = f(a.xyz, a.w); float s = g(r.xy); gl_FragColor = vec4(r, s); }",
    // Integer copies, a copy feeding a select and a dot product.
    "varying vec4 a; void main() { ivec4 i = ivec4(a * 255.0); ivec4 j = i.wzyx; uvec2 u = uvec2(j.xy); uvec2 w = u; vec4 c = vec4(w, j.zw) / 255.0; vec4 d = c; float e = dot(d.xyz, a.xyz); gl_FragColor = e > 0.5 ? d : c.yxwz; }",
];

#[test]
fn copies_left_out_run_as_the_program_decoded() {
    let mut left_out = 0;
    for (i, source) in PROGRAMS.iter().enumerate() {
        let source = format!("#version 130\n{source}");
        let unit = compile(StageKind::Fragment, &source).unwrap_or_else(|e| panic!("program {i}: {e}"));
        let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
        let shader = &linked.fragment.as_ref().unwrap().shader;
        left_out += shader.plan.left_out();
        assert!(shader.plan.left_out() < shader.plan.planned(), "program {i}");
        let rounds = planned_quad_runs_as_the_plain_quad(shader, &format!("program {i}"));
        assert_eq!(rounds, 400);
    }
    // The compiler's copies are there to leave out.
    assert!(left_out >= PROGRAMS.len() * 2, "{left_out} copies left out");
}
