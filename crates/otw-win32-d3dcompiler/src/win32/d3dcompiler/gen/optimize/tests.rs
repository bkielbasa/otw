//! The optimized programs against the programs as generated
//! (D3DCOMPILE_SKIP_OPTIMIZATION): the same outputs bit for bit, a quad
//! at a time and a pixel at a time, on random inputs; and fewer
//! instructions where the generator moved values about.

use super::SKIP_OPTIMIZATION;
use crate::win32::d3dcompiler::compile;
use otw_shader::dxbc::testing::{noise, quad_inputs, LaneBindings, CHECK_STEP_LIMIT};
use otw_shader::dxbc::{execute, execute_quad, op, Invocation, Lanes4, Quad, Shader, Stage};

const SHADOW_PS: &str = include_str!("../../../../../../otw-win32-gfx3d/src/win32/d3d11/pipeline/testdata/webrender_shadow_ps.hlsl");
const GRADIENT_PS: &str = include_str!("../../../../../../otw-win32-gfx3d/src/win32/d3d11/pipeline/testdata/webrender_gradient_ps.hlsl");
const IMAGE_PS: &str = include_str!("../../../../../../otw-win32-gfx3d/src/win32/d3d11/pipeline/testdata/webrender_image_ps.hlsl");

/// The interpreter's testdata shaders (each a program of its own kind).
const TESTDATA: &[(&str, &str, &str)] = &[
    ("ps_colour", include_str!("../../../../../../otw-shader/src/dxbc/testdata/ps_colour.hlsl"), "ps_5_0"),
    ("ps_deriv", include_str!("../../../../../../otw-shader/src/dxbc/testdata/ps_deriv.hlsl"), "ps_5_0"),
    ("ps_flow", include_str!("../../../../../../otw-shader/src/dxbc/testdata/ps_flow.hlsl"), "ps_4_0"),
    ("ps_hdr", include_str!("../../../../../../otw-shader/src/dxbc/testdata/ps_hdr.hlsl"), "ps_5_0"),
    ("ps_int", include_str!("../../../../../../otw-shader/src/dxbc/testdata/ps_int.hlsl"), "ps_5_0"),
    ("ps_math", include_str!("../../../../../../otw-shader/src/dxbc/testdata/ps_math.hlsl"), "ps_4_0"),
    ("ps_mip", include_str!("../../../../../../otw-shader/src/dxbc/testdata/ps_mip.hlsl"), "ps_4_0"),
    ("ps_texture", include_str!("../../../../../../otw-shader/src/dxbc/testdata/ps_texture.hlsl"), "ps_4_0"),
    ("tri_ps", include_str!("../../../../../../otw-shader/src/dxbc/testdata/tri_ps.hlsl"), "ps_4_0"),
    ("tri_vs", include_str!("../../../../../../otw-shader/src/dxbc/testdata/tri_vs.hlsl"), "vs_4_0"),
    ("vs_transform", include_str!("../../../../../../otw-shader/src/dxbc/testdata/vs_transform.hlsl"), "vs_4_0"),
    ("vs_index", include_str!("../../../../../../otw-shader/src/dxbc/testdata/vs_index.hlsl"), "vs_4_0"),
    ("vs_clip", include_str!("../../../../../../otw-shader/src/dxbc/testdata/vs_clip.hlsl"), "vs_5_0"),
];

/// Small programs for what each pass must leave alone: copies across
/// flow, derivatives of copies made under flow, partial writes, swizzled
/// gathers, loops that change what was copied, switches that fall
/// through, early returns.
const SNIPPETS: &[(&str, &str)] = &[
    (
        "copy_under_if_then_derivative",
        "struct I { float4 p : SV_Position; float4 a : TEXCOORD0; float4 b : TEXCOORD1; };
         float4 main(I i) : SV_Target { float4 v = i.a; if (i.b.x > 0.5) { v = i.b; } float4 w = v; return w + ddx(w) * 3.0 + ddy_fine(v.yxwz); }",
    ),
    (
        "derivative_inside_if_of_outer_copy",
        "struct I { float4 p : SV_Position; float4 a : TEXCOORD0; float4 b : TEXCOORD1; };
         float4 main(I i) : SV_Target { float4 v = i.a * 2.0; float4 u = v; float4 r = 0; if (i.b.y > 0.0) { u = i.b; r = ddx_coarse(u) + ddy(v); } else { r = ddx(u); } return r + u; }",
    ),
    (
        "sample_under_flow",
        "Texture2D t : register(t0); SamplerState s : register(s0);
         struct I { float4 p : SV_Position; float4 a : TEXCOORD0; float4 b : TEXCOORD1; };
         float4 main(I i) : SV_Target { float2 c = i.a.xy; float4 r = 0; if (i.b.x > 0.0) { c = i.b.yx; r = t.Sample(s, c); } r += t.Sample(s, c) + t.SampleLevel(s, c, 1.0); return r; }",
    ),
    (
        "loop_changes_its_copies",
        "struct I { float4 p : SV_Position; float4 a : TEXCOORD0; float4 b : TEXCOORD1; };
         float4 main(I i) : SV_Target { float s = 0; float t = i.a.x; float u = t; for (int k = 0; k < 5; k++) { s += t * u; u = t; t = s * 0.5 + i.b.y; if (s > 8.0) break; if (s < -3.0) continue; s -= 0.25; } return float4(s, t, u, i.a.w); }",
    ),
    (
        "switch_falls_through",
        "struct I { float4 p : SV_Position; float4 a : TEXCOORD0; nointerpolation int4 n : TEXCOORD1; };
         float4 main(I i) : SV_Target { float4 v = i.a; float4 w = v; switch (i.n.x & 3) { case 0: w = v.wzyx; case 1: v = w * 2.0; break; case 2: { float4 q = v; v = q + 1.0; w = q; break; } default: w = -v; break; } return v + w * 0.5; }",
    ),
    (
        "partial_writes_and_swaps",
        "struct I { float4 p : SV_Position; float4 a : TEXCOORD0; float4 b : TEXCOORD1; };
         float4 main(I i) : SV_Target { float4 v = i.a; v.xy = v.yx; v.zw = v.xx; float4 g = float4(i.b.y, v.z, i.a.w, v.x); float4 h = g; h.y = h.w; g.w = 5.0; return h * g + v; }",
    ),
    (
        "integers_and_selects",
        "struct I { float4 p : SV_Position; float4 a : TEXCOORD0; nointerpolation int4 n : TEXCOORD1; };
         float4 main(I i) : SV_Target { int4 k = i.n; int4 m = k; m.x = k.y << 2; uint u = (uint)m.x >> 1; float4 v = i.a; float4 c = (m.z & 1) ? v : v.wzyx; c.y = (float)u; return saturate(c) + (float)(k.w ^ m.x); }",
    ),
    (
        "early_return_then_derivative",
        "struct I { float4 p : SV_Position; float4 a : TEXCOORD0; float4 b : TEXCOORD1; };
         float4 main(I i) : SV_Target { float4 v = i.a; if (i.b.z > 1.0) return v; float4 w = v * v; float4 x = w; return ddx(x) + ddy(w) + x; }",
    ),
    (
        "discard_and_sat_moves",
        "struct I { float4 p : SV_Position; float4 a : TEXCOORD0; float4 b : TEXCOORD1; };
         float4 main(I i) : SV_Target { float4 v = saturate(i.a); float4 w = v; if (w.x < 0.25) discard; w = -abs(w) + i.b; float4 o = w; o.zw = saturate(o.xy * 4.0); return o; }",
    ),
    (
        "arrays_and_matrices",
        "cbuffer C : register(b0) { float4x4 m; float4 k[4]; };
         struct I { float4 p : SV_Position; float4 a : TEXCOORD0; nointerpolation int4 n : TEXCOORD1; };
         float4 main(I i) : SV_Target { float4 l[3]; l[0] = i.a; l[1] = k[i.n.x & 3]; l[2] = l[i.n.y & 1]; float4 r = mul(m, l[i.n.z & 1]) + l[2]; float4 q = r; return q.wzyx * k[1]; }",
    ),
];

fn shader(source: &str, target: &str, flags: u32) -> Shader {
    let defines = [("ANGLE_ENABLE_LOOP_FLATTEN".to_string(), "1".to_string())];
    let code = compile(source, &defines, "main", target, flags).unwrap_or_else(|e| panic!("{target}: {e}"));
    Shader::parse(&code).unwrap()
}

fn movs(s: &Shader) -> usize {
    s.program().instructions.iter().filter(|i| i.opcode == op::MOV).count()
}

/// `optimized` against `plain` on the same inputs: quads with
/// derivatives on smooth inputs and without on random ones (some lanes
/// off), and pixels alone.
fn runs_the_same(name: &str, optimized: &Shader, plain: &Shader) {
    let mut seed = 0x0F7E_C0DEu32;
    let count = Invocation::new(plain).inputs.len().max(Invocation::new(optimized).inputs.len());
    let quads = optimized.stage == Stage::Pixel && optimized.runs_quads() && plain.runs_quads();
    let mut compared = 0;
    for round in 0..300 {
        let smooth = round % 2 == 0;
        let lanes = quad_inputs(&mut seed, count, smooth);
        if quads {
            let pixels = if round % 3 == 0 { 0xF } else { (noise(&mut seed) % 15 + 1) as u8 };
            let run = |s: &Shader| {
                let mut q = Quad::new(s);
                q.step_limit = CHECK_STEP_LIMIT;
                q.inputs = lanes.clone();
                let ok = execute_quad(s, &mut q, &LaneBindings, Lanes4 { pixels, derivatives: smooth }).is_ok();
                (ok, q)
            };
            let ((ok, a), (plain_ok, b)) = (run(optimized), run(plain));
            assert_eq!(ok, plain_ok, "{name} round {round}");
            assert_eq!(a.discarded, b.discarded, "{name} round {round}");
            // A derivative with a lane off is undefined: compared only
            // when neither run took one.
            if ok && !a.divergent && !b.divergent {
                for l in (0..4).filter(|l| pixels & (1 << l) != 0 && a.discarded & (1 << l) == 0) {
                    assert_eq!(a.outputs[l], b.outputs[l], "{name} round {round} lane {l}");
                    assert_eq!(a.depth[l].map(f32::to_bits), b.depth[l].map(f32::to_bits), "{name} round {round} lane {l}");
                }
            }
        }
        let run = |s: &Shader| {
            let mut inv = Invocation::new(s);
            inv.step_limit = CHECK_STEP_LIMIT;
            inv.inputs = lanes[0].clone();
            inv.inputs.resize(Invocation::new(s).inputs.len(), [0; 4]);
            inv.no_derivatives();
            let ok = execute(s, &mut inv, &LaneBindings).is_ok();
            (ok, inv)
        };
        let ((ok, a), (plain_ok, b)) = (run(optimized), run(plain));
        assert_eq!(ok, plain_ok, "{name} round {round} alone");
        if ok {
            assert_eq!(a.discarded, b.discarded, "{name} round {round} alone");
            if !a.discarded {
                assert_eq!(a.outputs, b.outputs, "{name} round {round} alone");
                compared += 1;
            }
        }
    }
    // Most rounds end and keep their pixel (the checks compare something).
    assert!(compared >= 100, "{name}: {compared} of 300 rounds compared");
}

fn all() -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for (name, source) in [("box_shadow", SHADOW_PS), ("gradient", GRADIENT_PS), ("brush_image", IMAGE_PS)] {
        out.push((name.into(), source.into(), "ps_5_0".into()));
    }
    for (name, source, target) in TESTDATA {
        out.push(((*name).into(), (*source).into(), (*target).into()));
    }
    for (name, source) in SNIPPETS {
        out.push(((*name).into(), (*source).into(), "ps_5_0".into()));
    }
    out
}

#[test]
fn optimized_programs_compute_what_the_generated_ones_do() {
    for (name, source, target) in all() {
        let (optimized, plain) = (shader(&source, &target, 0), shader(&source, &target, SKIP_OPTIMIZATION));
        runs_the_same(&name, &optimized, &plain);
    }
}

#[test]
fn optimized_programs_are_no_longer() {
    for (name, source, target) in all() {
        let (optimized, plain) = (shader(&source, &target, 0), shader(&source, &target, SKIP_OPTIMIZATION));
        let (a, b) = (optimized.program(), plain.program());
        println!("{name}: {} instructions ({} mov), {} temps; generated {} ({} mov), {} temps", a.instructions.len(), movs(&optimized), a.temp_count, b.instructions.len(), movs(&plain), b.temp_count);
        assert!(a.instructions.len() <= b.instructions.len(), "{name}");
        assert!(a.temp_count <= b.temp_count, "{name}");
        // WebRender's (#1945): box_shadow 269 instructions, 166 of them
        // mov, came out as 122 with 19; gradient 464 (268) as 294 (99),
        // brush_image 78 (49) as 38 (9).
        if ["box_shadow", "gradient", "brush_image"].contains(&name.as_str()) {
            assert!(movs(&optimized) * 2 <= movs(&plain), "{name}: {} mov of {}", movs(&optimized), movs(&plain));
            assert!(a.instructions.len() * 3 <= b.instructions.len() * 2, "{name}");
        }
    }
}

#[test]
fn a_modifier_after_a_modifier_is_one_modifier() {
    // As the interpreter applies a float modifier: |x| first, then -x.
    let apply = |x: u32, m: u8| {
        let x = if m & 2 != 0 { x & 0x7FFF_FFFF } else { x };
        if m & 1 != 0 {
            x ^ 0x8000_0000
        } else {
            x
        }
    };
    for x in [0u32, 0x8000_0000, 1.5f32.to_bits(), (-2.25f32).to_bits(), f32::NAN.to_bits(), 0xFFC0_0001] {
        for inner in 0..4 {
            for outer in 0..4 {
                assert_eq!(apply(apply(x, inner), outer), apply(x, super::compose(inner, outer)), "{x:#x} {inner} {outer}");
            }
        }
    }
}
