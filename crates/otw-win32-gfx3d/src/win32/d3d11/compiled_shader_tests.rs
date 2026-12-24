//! The shader interpreter (`otw-shader`'s `dxbc`) on shaders OTW's own
//! HLSL compiler (`d3dcompiler`) makes: WebRender's pixel shaders and
//! flow that goes a different way in every lane. The interpreter's tests
//! without the compiler are in `otw-shader` (`dxbc/tests.rs`); these need
//! both crates, so they live here, with the checks from
//! `otw_shader::dxbc::testing`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::dxbc::testing::{helper_records_the_same, quad_lanes_run_as_alone, quad_runs_as_pixels_do};
use super::dxbc::Shader;

const IMAGE_PS: &str = include_str!("pipeline/testdata/webrender_image_ps.hlsl");
const SHADOW_PS: &str = include_str!("pipeline/testdata/webrender_shadow_ps.hlsl");
// Loops, a switch, and arrays (x#) written and read by index.
const GRADIENT_PS: &str = include_str!("pipeline/testdata/webrender_gradient_ps.hlsl");

/// One of the pipeline's WebRender pixel shaders, compiled by OTW's HLSL
/// compiler.
fn webrender(source: &str) -> Shader {
    let defines = [("ANGLE_ENABLE_LOOP_FLATTEN".to_string(), "1".to_string())];
    Shader::parse(&crate::win32::d3dcompiler::compile(source, &defines, "main", "ps_5_0", 0).unwrap()).unwrap()
}

/// Flow that goes a different way in every lane: loops with a lane's own
/// trip count, break, continue, a switch, nested ifs, an early return and
/// a discard; then derivatives once the flow has joined again.
const QUAD_FLOW_HLSL: &str = r#"
Texture2D<float4> tex : register(t0);
SamplerState smp : register(s0);
struct PS_INPUT {
    float4 pos : SV_Position;
    float4 a : TEXCOORD0;
    nointerpolation int4 n : TEXCOORD1;
};
float4 main(PS_INPUT i) : SV_Target {
    float4 acc = float4(0, 0, 0, 0);
    int count = i.n.x & 7;
    [loop] for (int k = 0; k < 8; k++) {
        if (k >= count) break;
        if ((k & 1) == (i.n.y & 1)) continue;
        acc.x += i.a.x * k;
        [loop] for (int j = 0; j < k; j++) {
            if (acc.x > 4.0) break;
            acc.x += 0.5;
        }
    }
    switch (i.n.z & 3) {
        case 0: acc.y = 1.0; break;
        case 1: acc.y = i.a.y; break;
        case 2: { if (i.a.y > 0.0) { acc.y = 2.0; break; } acc.y = 3.0; break; }
        default: acc.y = -1.0; break;
    }
    if (i.a.z > 0.5) {
        acc.z = sqrt(i.a.z);
        if (i.a.w < -4.0) return float4(9, 9, 9, 9);
    } else {
        acc.z = -i.a.z;
    }
    if (i.n.w == 2) discard;
    float t = i.a.x;
    if (i.a.y > 0.0) t = t * 2.0; else t = t + 1.0;
    float4 c = tex.Sample(smp, float2(t, i.a.z));
    acc.w = ddx(t) + ddy(i.a.y) * 3.0 + c.y;
    return acc;
}
"#;

fn quad_flow_shader() -> Shader {
    Shader::parse(&crate::win32::d3dcompiler::compile(QUAD_FLOW_HLSL, &[], "main", "ps_5_0", 0).unwrap()).unwrap()
}

/// WebRender's brush_image, box_shadow and gradient pixel shaders.
fn webrender_shaders() -> [(&'static str, Shader); 3] {
    [("brush_image", webrender(IMAGE_PS)), ("box_shadow", webrender(SHADOW_PS)), ("gradient", webrender(GRADIENT_PS))]
}

#[test]
fn a_helper_run_of_a_compiled_shader_records_what_the_whole_program_does() {
    for (name, shader) in &webrender_shaders() {
        let helper = shader.helper.as_ref().unwrap_or_else(|| panic!("{name} has a helper program"));
        println!("{name}: helper {} of {} instructions", helper.instructions.len(), shader.program.instructions.len());
        assert!(helper.instructions.len() < shader.program.instructions.len(), "{name}");
        helper_records_the_same(shader, name);
    }
}

#[test]
fn the_lanes_of_a_quad_of_a_compiled_shader_run_as_pixels_on_their_own() {
    quad_lanes_run_as_alone(&quad_flow_shader(), "quad_flow");
    for (name, shader) in &webrender_shaders() {
        quad_lanes_run_as_alone(shader, name);
    }
}

#[test]
fn a_quad_of_a_compiled_shader_takes_the_derivatives_the_neighbours_runs_gave() {
    let (compared, _) = quad_runs_as_pixels_do(&quad_flow_shader(), "quad_flow");
    assert!(compared > 0, "some quads of quad_flow are uniform at their derivatives");
    for (name, shader) in &webrender_shaders() {
        let (compared, divergent) = quad_runs_as_pixels_do(shader, name);
        assert!(compared >= divergent, "{name}: most quads compared ({compared} against {divergent})");
    }
}

#[test]
fn a_planned_quad_of_a_compiled_shader_runs_as_the_plain_quad() {
    // #1799: WebRender's shaders and flow in every lane, by the plan and
    // decoded as they come.
    super::dxbc::testing::planned_quad_runs_as_the_plain_quad(&quad_flow_shader(), "quad_flow");
    for (name, shader) in &webrender_shaders() {
        println!("{name}: {} of {} instructions planned", shader.planned_instructions(), shader.program.instructions.len());
        assert!(shader.planned_instructions() > 0, "{name}: nothing planned");
        super::dxbc::testing::planned_quad_runs_as_the_plain_quad(shader, name);
    }
}

#[test]
fn a_compiled_shader_with_derivatives_runs_a_quad_at_a_time() {
    assert!(quad_flow_shader().runs_quads());
}
