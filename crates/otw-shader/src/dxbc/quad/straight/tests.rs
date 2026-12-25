//! Straight runs (#2202): made only for programs whose flow the
//! constants decide, and run as `execute_quad` runs the program, bit for
//! bit, on random quads (smooth with derivatives, random without, some
//! lanes pixels), special floats among the inputs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::super::super::{testing::quad_inputs, Bindings, Lod, Shader};
use super::super::{execute_quad, Lanes4, Quad, ALL};
use super::{execute_straight, Straight};
use crate::glsl::{compile, link, StageKind};

/// Uniforms by register; samples that answer with the coordinate and the
/// level of detail asked for (so derivatives show).
struct Uniforms(Vec<[u32; 4]>);

impl Bindings for Uniforms {
    fn constant(&self, _slot: u32, index: u32) -> [u32; 4] {
        self.0.get(index as usize).copied().unwrap_or([0; 4])
    }
    fn sample(&self, texture: u32, _sampler: u32, coord: [f32; 4], lod: Lod, _compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        match lod {
            Lod::Gradient { ddx, ddy, bias } => [coord[0] * 0.5 + offset[0] as f32, ddx[0] - ddy[1] + bias, coord[1] - texture as f32, 0.75],
            Lod::Level(level) => [level, coord[0], coord[1], 0.25],
        }
    }
    fn load(&self, texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        [coord[0] as u32, coord[1].wrapping_mul(3) as u32, texture, 0x3F80_0000]
    }
    fn resinfo(&self, _texture: u32, mip: u32) -> [f32; 4] {
        [64.0 / (1 << (mip & 7)) as f32, 32.0, 1.0, 7.0]
    }
}

fn fragment(source: &str) -> (Shader, HashMap<String, u32>) {
    let source = format!("#version 330\n{source}");
    let unit = compile(StageKind::Fragment, &source).unwrap_or_else(|e| panic!("{e}\n{source}"));
    let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
    let registers = linked.layout.uniforms.iter().map(|u| (u.name.clone(), u.reg)).collect();
    (linked.fragment.unwrap().shader, registers)
}

/// Uniforms `values` (by name, a register each) as constants.
fn uniforms(registers: &HashMap<String, u32>, values: &[(&str, [u32; 4])]) -> Uniforms {
    let mut constants = vec![[0; 4]; 16];
    for (name, v) in values {
        constants[registers[*name] as usize] = *v;
    }
    Uniforms(constants)
}

fn floats(v: [f32; 4]) -> [u32; 4] {
    v.map(f32::to_bits)
}

/// Bits a float input may have that arithmetic treats specially.
const SPECIAL: [u32; 10] = [0x8000_0000, 0x0000_0001, 0x807F_FFFF, 0x7FC0_0000, 0xFFC0_0001, 0x7F80_0000, 0xFF80_0000, 0x3F00_0000, 0xBF80_0000, 0x4B00_0001];

/// Programs whose flow depends only on uniforms and immediates: branches
/// both ways, loops with a uniform count (unrolled), functions with
/// early returns, a switch, a discard that never happens, selects,
/// derivatives and samples (an implicit level of detail).
const UNIFORM_FLOW: &[&str] = &[
    "uniform vec4 u; in vec4 a; out vec4 o; void main() { vec4 c = a * 2.0; if (u.x > 0.5) { c = fract(c * 52.9) - 0.5; } else { c = c.wzyx + u; } o = c; }",
    "uniform vec4 u; uniform ivec4 n; in vec4 a; out vec4 o; void main() { vec4 s = vec4(0.0); for (int i = 0; i < n.x; i++) { s += a * float(i) + u; if (i == n.y) break; } o = s; }",
    "uniform vec4 u; in vec4 a; in vec2 t; out vec4 o; uniform sampler2D tex;
     vec4 shade(vec2 p) { if (u.y == 0.0) { return texture(tex, p); } vec2 q = floor(p * 16.0); return vec4(q, fract(p * 3.0)); }
     vec3 dither(vec3 rgb, vec4 at) { float f = fract(52.982918 * fract(0.06711056 * at.x + 0.00583715 * at.y)); return rgb + vec3((f - 0.5) * 0.95 / 255.0); }
     void main() { vec4 c = a * shade(t); if (u.z == 1.0) { c = vec4(dither(c.xyz, gl_FragCoord), c.w); } o = c; }",
    "uniform ivec4 n; in vec4 a; out vec4 o; void main() { float r = 0.0; switch (n.x) { case 0: r = a.x; break; case 1: r = a.y * a.z; break; default: r = -a.w; } if (n.z > 100) discard; o = vec4(r, dFdx(a.x), dFdy(a.y), r * a.x); }",
    "uniform vec4 u; in vec4 a; out vec4 o; void main() { vec4 c = clamp(a, 0.0, 1.0); bvec4 low = lessThan(c, vec4(0.04045)); vec4 lin = mix(pow((c + 0.055) / 1.055, vec4(2.4)), c / 12.92, low); o = u.x > 0.0 ? lin : c * inversesqrt(abs(a) + 1.0); }",
];

/// The uniforms each of them is run with (several settings each).
fn settings() -> Vec<Vec<(&'static str, [u32; 4])>> {
    let mut out = Vec::new();
    for x in [0.0f32, 1.0] {
        for y in [0.0f32, 2.0] {
            out.push(vec![("u", floats([x, y, 1.0 - x, -0.25])), ("n", [3, 1, 0, 0])]);
        }
    }
    out.push(vec![("u", floats([0.75, 0.0, 1.0, 8.5])), ("n", [5, 9, 7, 0])]);
    out.push(vec![("u", floats([-1.0, 1.0, 0.0, 0.0])), ("n", [2, 0, 1, 0])]);
    out.push(vec![("u", floats([f32::NAN, -0.0, 1.0, 0.0])), ("n", [0, 0, 0, 0])]);
    out
}

/// `straight` runs `shader` as `execute_quad` does over many quads (the
/// same two quads all along, as a band reuses its quad): returns the rounds.
fn compare(shader: &Shader, straight: &Straight, bindings: &Uniforms, name: &str) -> usize {
    let mut seed = 0x2202_5EEDu32;
    let count = super::super::super::Invocation::new(shader).inputs.len();
    let (mut ours, mut theirs) = (Quad::new(shader), Quad::new(shader));
    ours.y_up = true;
    theirs.y_up = true;
    for round in 0..300 {
        let smooth = round % 2 == 0;
        let mut lanes = quad_inputs(&mut seed, count, smooth);
        if round % 5 == 1 {
            for (k, v) in lanes.iter_mut().flatten().flatten().enumerate() {
                if k % 3 == round % 3 {
                    *v = SPECIAL[(k + round) % SPECIAL.len()];
                }
            }
        }
        let pixels = if round % 3 == 0 { ALL } else { (seed % 15 + 1) as u8 };
        let lanes4 = Lanes4 { pixels, derivatives: smooth };
        ours.inputs = lanes.clone();
        theirs.inputs = lanes;
        let a = execute_straight(shader, straight, &mut ours, bindings, lanes4);
        let b = execute_quad(shader, &mut theirs, bindings, lanes4);
        assert_eq!(a, b, "{name} round {round}");
        assert_eq!(ours.outputs, theirs.outputs, "{name} round {round}");
        assert_eq!(ours.depth.map(|d| d.map(f32::to_bits)), theirs.depth.map(|d| d.map(f32::to_bits)), "{name} round {round}");
        assert_eq!((ours.discarded, ours.divergent), (theirs.discarded, theirs.divergent), "{name} round {round}");
    }
    300
}

#[test]
fn a_straight_run_gives_what_the_quads_run_gives() {
    let mut runs = 0;
    for (i, source) in UNIFORM_FLOW.iter().enumerate() {
        let (shader, registers) = fragment(source);
        assert!(shader.runs_quads(), "program {i}");
        for (k, values) in settings().iter().enumerate() {
            let values: Vec<_> = values.iter().filter(|(n, _)| registers.contains_key(*n)).copied().collect();
            let bindings = uniforms(&registers, &values);
            let straight = Straight::of(&shader, &bindings).unwrap_or_else(|| panic!("program {i} setting {k}: no straight run"));
            assert!(!straight.is_empty());
            runs += compare(&shader, &straight, &bindings, &format!("program {i} setting {k}"));
        }
    }
    assert_eq!(runs, UNIFORM_FLOW.len() * settings().len() * 300);
}

#[test]
fn a_straight_run_leaves_the_compilers_copies_out() {
    // Functions' arguments and results are copies the plan keeps (a call
    // is between them and their readers): in a straight run they go.
    let (shader, registers) = fragment(UNIFORM_FLOW[2]);
    let straight = Straight::of(&shader, &uniforms(&registers, &[("u", floats([0.0, 1.0, 1.0, 0.0]))])).unwrap();
    assert!(straight.trimmed() * 4 > straight.len(), "{} left out, {} left", straight.trimmed(), straight.len());
}

#[test]
fn the_constants_decide_which_instructions_a_straight_run_has() {
    let (shader, registers) = fragment(UNIFORM_FLOW[1]);
    // The loop's turns, unrolled: more turns, more instructions.
    let lengths: Vec<usize> = [0, 1, 4, 9]
        .iter()
        .map(|&turns| Straight::of(&shader, &uniforms(&registers, &[("n", [turns, 99, 0, 0])])).unwrap().len())
        .collect();
    assert!(lengths.windows(2).all(|w| w[0] < w[1]), "{lengths:?}");
    // An early break (n.y) cuts the turns short.
    let broken = Straight::of(&shader, &uniforms(&registers, &[("n", [9, 1, 0, 0])])).unwrap().len();
    assert!(broken < lengths[3] && broken > lengths[0], "{broken} of {lengths:?}");
}

#[test]
fn flow_that_depends_on_the_inputs_has_no_straight_run() {
    for source in [
        "in vec4 a; out vec4 o; void main() { if (a.x > 0.5) { o = a; } else { o = a.yxzw; } }",
        "uniform ivec4 n; in vec4 a; out vec4 o; void main() { vec4 s = a; for (int i = 0; i < n.x; i++) { if (s.x > 4.0) break; s += a; } o = s; }",
        "in vec4 a; out vec4 o; float f(float x) { if (x < 0.0) return -x; return x * 2.0; } void main() { o = vec4(f(a.x)); }",
        "in vec4 a; out vec4 o; void main() { if (a.w < 0.0) discard; o = a; }",
    ] {
        let (shader, registers) = fragment(source);
        let bindings = uniforms(&registers, &[("n", [3, 0, 0, 0])].into_iter().filter(|(n, _)| registers.contains_key(*n)).collect::<Vec<_>>());
        assert!(Straight::of(&shader, &bindings).is_none(), "{source}");
    }
    // A discard the constants make happen: none either.
    let (shader, registers) = fragment(UNIFORM_FLOW[3]);
    assert!(Straight::of(&shader, &uniforms(&registers, &[("n", [1, 0, 101, 0])])).is_none());
    assert!(Straight::of(&shader, &uniforms(&registers, &[("n", [1, 0, 100, 0])])).is_some());
}

#[test]
fn a_straight_run_fails_past_the_step_limit_as_the_quads_run_does() {
    let (shader, registers) = fragment(UNIFORM_FLOW[1]);
    let bindings = uniforms(&registers, &[("u", floats([0.5; 4])), ("n", [40, 99, 0, 0])]);
    let straight = Straight::of(&shader, &bindings).unwrap();
    let lanes = Lanes4 { pixels: ALL, derivatives: false };
    // The limit at which the quad's run just ends, and one below.
    let ends = |limit: u32, straight_run: bool| {
        let mut quad = Quad::new(&shader);
        quad.step_limit = limit;
        if straight_run { execute_straight(&shader, &straight, &mut quad, &bindings, lanes) } else { execute_quad(&shader, &mut quad, &bindings, lanes) }.is_ok()
    };
    let least = (1..100_000).find(|&l| ends(l, false)).unwrap();
    assert!(least as usize > straight.len());
    for limit in [least - 1, least, least + 1, 1] {
        assert_eq!(ends(limit, true), ends(limit, false), "limit {limit}");
    }
}

#[test]
fn a_quad_that_ran_another_straight_run_gets_its_own_constants() {
    // One quad, two draws' straight runs in turns (as bands reuse a quad
    // from a template): each run reads its own draw's constants.
    let (shader, registers) = fragment(UNIFORM_FLOW[0]);
    let draws: Vec<(Uniforms, Straight)> = [0.25f32, 0.5, 0.75]
        .iter()
        .map(|&w| {
            let b = uniforms(&registers, &[("u", floats([0.0, 1.0, 2.0, w]))]);
            let s = Straight::of(&shader, &b).unwrap();
            (b, s)
        })
        .collect();
    let mut quad = Quad::new(&shader);
    let mut seed = 7;
    let count = super::super::super::Invocation::new(&shader).inputs.len();
    for round in 0..30 {
        let (bindings, straight) = &draws[round % 3];
        let lanes = quad_inputs(&mut seed, count, false);
        quad.inputs = lanes.clone();
        execute_straight(&shader, straight, &mut quad, bindings, Lanes4 { pixels: ALL, derivatives: false }).unwrap();
        let mut alone = Quad::new(&shader);
        alone.inputs = lanes;
        execute_quad(&shader, &mut alone, bindings, Lanes4 { pixels: ALL, derivatives: false }).unwrap();
        assert_eq!(quad.outputs, alone.outputs, "round {round}");
        // And a quad's run between them fills the bank itself.
        if round % 4 == 0 {
            execute_quad(&shader, &mut quad, &draws[(round + 1) % 3].0, Lanes4 { pixels: ALL, derivatives: false }).unwrap();
        }
    }
}
