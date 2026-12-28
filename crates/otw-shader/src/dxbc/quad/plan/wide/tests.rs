//! Many pixels at a time against the quads: programs with every planned
//! operation, random inputs with special floats among them, the results
//! bit for bit (a NaN for a NaN).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::super::super::{execute_quad, Lanes4, Quad, ALL};
use super::*;
use crate::dxbc::testing::quad_inputs;
use crate::glsl::{compile, link, StageKind};

/// Uniforms by register; samples that answer with what they were asked.
struct Uniforms(Vec<[u32; 4]>);

impl Bindings for Uniforms {
    fn constant(&self, _slot: u32, index: u32) -> [u32; 4] {
        self.0.get(index as usize).copied().unwrap_or([0; 4])
    }
    fn sample(&self, texture: u32, _sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        if let Lod::Level(level) = lod {
            // (Recorded for a straight run; never sampled many at a time.)
            return [level; 4];
        }
        assert_eq!((lod, compare), (Lod::Gradient { ddx: [0.0; 4], ddy: [0.0; 4], bias: 0.0 }, None));
        [coord[0] * 0.5 + offset[0] as f32, coord[1] - texture as f32, coord[0] + coord[1] * 3.0, 0.75]
    }
    fn load(&self, _texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        coord.map(|c| c as u32)
    }
    fn resinfo(&self, _texture: u32, _mip: u32) -> [f32; 4] {
        [64.0, 32.0, 1.0, 7.0]
    }
}

fn fragment(source: &str) -> (Shader, HashMap<String, u32>) {
    let source = format!("#version 330\n{source}");
    let unit = compile(StageKind::Fragment, &source).unwrap_or_else(|e| panic!("{e}\n{source}"));
    let linked = link(None, Some(&unit), &HashMap::new()).unwrap();
    let registers = linked.layout.uniforms.iter().map(|u| (u.name.clone(), u.reg)).collect();
    (linked.fragment.unwrap().shader, registers)
}

/// `source` with uniforms `u` and `n`, for many pixels at a time.
fn wide(source: &str, u: [f32; 4], n: [u32; 4]) -> (Shader, Uniforms, Option<Wide>) {
    let (shader, registers) = fragment(source);
    let mut constants = vec![[0; 4]; 16];
    for (name, v) in [("u", u.map(f32::to_bits)), ("n", n)] {
        if let Some(&r) = registers.get(name) {
            constants[r as usize] = v;
        }
    }
    let bindings = Uniforms(constants);
    let wide = Straight::of(&shader, &bindings).and_then(|s| Wide::of(&shader, &s, &bindings));
    (shader, bindings, wide)
}

const SPECIAL: [u32; 12] = [
    0x8000_0000, 0x0000_0001, 0x807F_FFFF, 0x7FC0_0000, 0xFFC0_0001, 0x7F80_0000, 0xFF80_0000, 0x3F00_0000, 0xBF80_0000, 0x4B00_0001, 0xCF00_0000, 0x4A80_0000,
];

fn canonical(bits: u32) -> u32 {
    if f(bits).is_nan() { 0x7FC0_0000 } else { bits }
}

/// Runs `wide` and `execute_quad` over the same pixels.
fn compare(shader: &Shader, wide: &Wide, bindings: &Uniforms, name: &str) {
    let mut seed = 0x2140_5EEDu32;
    let count = crate::dxbc::Invocation::new(shader).inputs.len();
    let mut quad = Quad::new(shader);
    // The same columns run after run, as a band's.
    let mut columns = wide.columns();
    for round in 0..60 {
        let mut pixels: Vec<Vec<[u32; 4]>> = (0..WIDE / 4).flat_map(|_| quad_inputs(&mut seed, count, round % 2 == 0)).collect();
        if round % 3 == 1 {
            for (k, v) in pixels.iter_mut().flatten().flatten().enumerate() {
                if k % 5 == round % 5 {
                    *v = SPECIAL[(k + round) % SPECIAL.len()];
                }
            }
        }
        for (column, &(register, c)) in columns.iter_mut().zip(wide.inputs()) {
            *column = core::array::from_fn(|l| pixels[l].get(register).map_or(0, |r| r[c]));
        }
        let n = if round % 4 == 0 { 1 + round % WIDE } else { WIDE };
        wide.run(&mut columns, bindings, n);
        for q in 0..WIDE / 4 {
            quad.inputs = core::array::from_fn(|l| pixels[q * 4 + l].clone());
            execute_quad(shader, &mut quad, bindings, Lanes4 { pixels: ALL, derivatives: false }).unwrap();
            for l in (0..4).filter(|l| q * 4 + l < n) {
                let ours = wide.color().map(|c| canonical(columns[c][q * 4 + l]));
                assert_eq!(ours, quad.outputs[l][0].map(canonical), "{name}, round {round}, pixel {}: inputs {:x?}", q * 4 + l, pixels[q * 4 + l]);
            }
        }
    }
}

const PROGRAMS: &[&str] = &[
    // egui's: its texel times the colour, dithered, in functions.
    "uniform vec4 u; in vec4 a; in vec2 t; out vec4 o; uniform sampler2D tex;
     vec4 shade(vec2 p) { if (u.y == 0.0) { return texture(tex, p); } vec2 q = floor(p * 16.0); return vec4(q, fract(p * 3.0)); }
     vec3 dither(vec3 rgb, vec4 at) { float f = fract(52.982918 * fract(0.06711056 * at.x + 0.00583715 * at.y)); return rgb + vec3((f - 0.5) * 0.95 / 255.0); }
     void main() { vec4 c = a * shade(t); if (u.z == 1.0) { c = vec4(dither(c.xyz, gl_FragCoord), c.w); } o = c; }",
    "uniform vec4 u; in vec4 a; out vec4 o; void main() { vec4 c = clamp(a, 0.0, 1.0); bvec4 low = lessThan(c, vec4(0.04045)); vec4 lin = mix(pow((c + 0.055) / 1.055, vec4(2.4)), c / 12.92, low); o = u.x > 0.0 ? lin : c * inversesqrt(abs(a) + 1.0); }",
    // A register written from itself in another order, and swapped.
    "in vec4 a; in vec4 k; out vec4 o; void main() { vec4 c = a; c = c.wzyx * k + c; c.xy = c.yx; c.zw = -c.wz; vec4 d = c; c = c.yzwx; o = c - d * 0.5; }",
    "in vec4 a; in vec4 k; out vec4 o; void main() { o = vec4(dot(a, k), dot(a.xyz, k.zyx), clamp(dot(a.xy, k.zw), 0.0, 1.0), length(a.xyz)); }",
    "in vec4 a; in vec4 k; out vec4 o; void main() { o = vec4(sqrt(a.x), exp2(a.y), log2(a.z), trunc(a.w)) + vec4(ceil(k.x), roundEven(k.y), floor(k.z), fract(k.w)); }",
    "in vec4 a; in vec4 k; out vec4 o; void main() { o = mix(min(a, k), max(a, -k), vec4(a.x >= k.x, a.y == k.y, a.z != k.z, a.w < k.w)) / abs(k); }",
    "uniform ivec4 n; in vec4 a; in vec4 k; out vec4 o; void main() { ivec4 i = ivec4(clamp(a, -1.0e6, 1.0e6)); uvec4 j = uvec4(clamp(k, 0.0, 1.0e6));
     i = (i << (n.x & 7)) ^ ~(i >> 2) | (i & n) + min(i, n.wzyx); j = max(j >> 1u, min(j, uvec4(77u))) + uvec4(n);
     o = vec4(i) * 0.001 + vec4(j) + vec4(i.x < n.x, j.y >= 5u, i.z == n.z, j.w != 3u) + vec4(-i); }",
    // Three samples, one of them moved; its texels' components in turns.
    "in vec4 a; in vec2 t; out vec4 o; uniform sampler2D tex; uniform sampler2D other;
     void main() { vec4 c = texture(tex, t).wzyx; c.x += textureOffset(other, t * a.xy, ivec2(3, -2)).z; o = c + texture(tex, c.xy).yyxw * a; }",
    // Only constants; an output written in part.
    "uniform vec4 u; out vec4 o; void main() { o = fract(u * 3.7) + vec4(sqrt(abs(u.x)), u.yzw); }",
    "in vec4 a; out vec4 o; void main() { o = vec4(0.25, 0.5, 0.0, 1.0); o.y = a.x; }",
];

#[test]
fn many_pixels_at_a_time_come_out_as_the_quads_do() {
    let floats = [[0.0, 0.0, 1.0, -0.25], [1.0, 2.0, 0.0, 8.5], [f32::NAN, -0.0, 1.0, 1.0e9]];
    let whole = [[3, 1, 0, 9], [5, u32::MAX, 7, 0x7FFF_FFFF], [0; 4]];
    for (i, source) in PROGRAMS.iter().enumerate() {
        for (k, (&u, &n)) in floats.iter().zip(&whole).enumerate() {
            let name = format!("program {i} setting {k}");
            let (shader, bindings, wide) = wide(source, u, n);
            compare(&shader, &wide.unwrap_or_else(|| panic!("{name}: not taken")), &bindings, &name);
        }
    }
}

#[test]
fn what_the_constants_decide_is_worked_out_once() {
    let (_, _, all) = wide(PROGRAMS[8], [0.5; 4], [0; 4]);
    assert!(all.unwrap().is_empty(), "nothing but constants: no operation left");
    // A value nothing reads is dropped, and copies cost nothing.
    let (_, _, few) = wide("uniform vec4 u; in vec4 a; out vec4 o; void main() { vec4 b = a; vec4 unused = sqrt(b); vec4 c = b; o = c * (u.x * 2.0 + 1.0); }", [0.5; 4], [0; 4]);
    let few = few.unwrap();
    assert_eq!((few.len(), few.inputs().len()), (4, 4));
}

#[test]
fn programs_of_other_steps_stay_with_the_quads() {
    for source in [
        // Its flow depends on its inputs; a sine; a level asked for; a
        // derivative; a depth of its own.
        "in vec4 a; out vec4 o; void main() { if (a.x > 0.5) { o = a; } else { o = a.yxzw; } }",
        "in vec4 a; out vec4 o; void main() { o = sin(a); }",
        "in vec4 a; out vec4 o; uniform sampler2D tex; void main() { o = textureLod(tex, a.xy, 1.0); }",
        "in vec4 a; out vec4 o; void main() { o = vec4(dFdx(a.x)); }",
        "in vec4 a; out vec4 o; void main() { gl_FragDepth = a.x; o = a; }",
    ] {
        assert!(wide(source, [0.0; 4], [0; 4]).2.is_none(), "{source}");
    }
}

#[test]
fn floors_are_each_values_floor() {
    let mut values: Vec<f32> = SPECIAL.iter().map(|&x| f(x)).collect();
    for x in [0.0f32, 0.3, 0.5, 1.0, 1.5, 2.0, 255.0, 4_194_303.5, 4_194_304.0, 8_388_607.5, 1.0e30] {
        for v in [x, f32::from_bits(x.to_bits() + 1), f32::from_bits(x.to_bits().saturating_sub(1))] {
            values.extend([v, -v]);
        }
    }
    let mut checked = 0;
    for &v in &values {
        // Among small values, and among all of them.
        let near: [f32; WIDE] = core::array::from_fn(|l| if l == 5 { v } else { l as f32 * 0.37 - 4.0 });
        let mixed: [f32; WIDE] = core::array::from_fn(|l| if l == 5 { v } else { values[l % values.len()] });
        for x in [near, mixed] {
            assert_eq!(floors(&x).map(|v| canonical(b(v))), x.map(|v| canonical(b(v.floor()))), "{v:?}");
            checked += 1;
        }
    }
    assert!(checked > 100);
}
