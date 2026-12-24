//! The compiler against the shaders of `otw-shader`'s `dxbc/testdata` (compiled by
//! vkd3d-shader there): both programs run on the same inputs and their
//! outputs compared; the container's checksum against vkd3d's; small
//! programs for each part of the language.

use std::cell::Cell;

use super::{compile, dxbc, preprocess, profile};
use otw_shader::dxbc::{execute, Bindings, Invocation, Lod, Shader, Stage};

const TESTDATA: &[(&str, &str, &[u8], &str)] = &[
    ("tri_vs", include_str!("../../../../otw-shader/src/dxbc/testdata/tri_vs.hlsl"), include_bytes!("../../../../otw-shader/src/dxbc/testdata/tri_vs.dxbc"), "vs_4_0"),
    ("tri_ps", include_str!("../../../../otw-shader/src/dxbc/testdata/tri_ps.hlsl"), include_bytes!("../../../../otw-shader/src/dxbc/testdata/tri_ps.dxbc"), "ps_4_0"),
    (
        "vs_transform",
        include_str!("../../../../otw-shader/src/dxbc/testdata/vs_transform.hlsl"),
        include_bytes!("../../../../otw-shader/src/dxbc/testdata/vs_transform.dxbc"),
        "vs_4_0",
    ),
    (
        "ps_texture",
        include_str!("../../../../otw-shader/src/dxbc/testdata/ps_texture.hlsl"),
        include_bytes!("../../../../otw-shader/src/dxbc/testdata/ps_texture.dxbc"),
        "ps_4_0",
    ),
    ("ps_flow", include_str!("../../../../otw-shader/src/dxbc/testdata/ps_flow.hlsl"), include_bytes!("../../../../otw-shader/src/dxbc/testdata/ps_flow.dxbc"), "ps_4_0"),
    ("ps_int", include_str!("../../../../otw-shader/src/dxbc/testdata/ps_int.hlsl"), include_bytes!("../../../../otw-shader/src/dxbc/testdata/ps_int.dxbc"), "ps_5_0"),
    ("vs_index", include_str!("../../../../otw-shader/src/dxbc/testdata/vs_index.hlsl"), include_bytes!("../../../../otw-shader/src/dxbc/testdata/vs_index.dxbc"), "vs_4_0"),
    ("ps_math", include_str!("../../../../otw-shader/src/dxbc/testdata/ps_math.hlsl"), include_bytes!("../../../../otw-shader/src/dxbc/testdata/ps_math.dxbc"), "ps_4_0"),
    (
        "ps_resources",
        include_str!("../../../../otw-shader/src/dxbc/testdata/ps_resources.hlsl"),
        include_bytes!("../../../../otw-shader/src/dxbc/testdata/ps_resources.dxbc"),
        "ps_4_1",
    ),
    ("ps_mip", include_str!("../../../../otw-shader/src/dxbc/testdata/ps_mip.hlsl"), include_bytes!("../../../../otw-shader/src/dxbc/testdata/ps_mip.dxbc"), "ps_4_0"),
    ("vs_point", include_str!("../../../../otw-shader/src/dxbc/testdata/vs_point.hlsl"), include_bytes!("../../../../otw-shader/src/dxbc/testdata/vs_point.dxbc"), "vs_4_0"),
];

/// A small deterministic generator.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }

    fn float(&mut self) -> f32 {
        (self.next() % 2000) as f32 / 500.0 - 2.0
    }
}

/// Constant buffers of made-up values; textures answering with what
/// they were asked.
struct Fake {
    constants: Vec<Vec<[u32; 4]>>,
    sampled: Cell<u32>,
}

impl Bindings for Fake {
    fn constant(&self, slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(slot as usize).and_then(|c| c.get(index as usize)).copied().unwrap_or_default()
    }

    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        self.sampled.set(self.sampled.get() + 1);
        let level = match lod {
            Lod::Level(l) => l,
            Lod::Gradient { bias, .. } => bias,
        };
        let c = compare.unwrap_or(0.0);
        [coord[0] + texture as f32, coord[1] * 2.0 + sampler as f32, level + c, offset[0] as f32 + 0.5]
    }

    fn load(&self, texture: u32, coord: [i32; 4], offset: [i32; 3]) -> [u32; 4] {
        [coord[0] + offset[0], coord[1] * 3, coord[3] + texture as i32, 7].map(|v| (v as f32).to_bits())
    }

    fn resinfo(&self, _texture: u32, mip: u32) -> [f32; 4] {
        [64.0 / (1 << mip) as f32, 32.0, 1.0, 7.0]
    }
}

fn fake(seed: u64) -> Fake {
    let mut r = Lcg(seed);
    let constants = (0..4)
        .map(|_| {
            (0..64)
                .map(|i| {
                    // Small integers in the first registers (counts and
                    // indices), floats after.
                    if i == 0 {
                        [r.next() % 5, r.float().to_bits(), r.next() % 8, r.float().to_bits()]
                    } else {
                        [r.float().to_bits(), r.float().to_bits(), r.float().to_bits(), r.float().to_bits()]
                    }
                })
                .collect()
        })
        .collect();
    Fake { constants, sampled: Cell::new(0) }
}

/// Run a shader with inputs made from `seed` by semantic name; its outputs
/// by semantic name and index.
fn run(shader: &Shader, seed: u64, bindings: &Fake) -> Result<Vec<(String, u32, [u32; 4], u32)>, String> {
    let mut inv = Invocation::new(shader);
    for e in &shader.inputs {
        let mut r = Lcg(seed ^ e.name.bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b))) ^ u64::from(e.semantic_index));
        let mut value = [0u32; 4];
        for v in &mut value {
            *v = match e.component_type {
                3 => {
                    let f = r.float();
                    if e.name.eq_ignore_ascii_case("SV_Position") {
                        (f.abs() * 10.0).floor().to_bits()
                    } else {
                        f.to_bits()
                    }
                }
                _ => r.next() % 40,
            };
        }
        if e.system_value == 9 {
            value = [u32::MAX; 4];
        }
        let reg = e.register as usize;
        let mut c = 0;
        for k in 0..4 {
            if e.mask & (1 << k) != 0 {
                inv.inputs[reg][k] = value[c];
                c += 1;
            }
        }
    }
    execute(shader, &mut inv, bindings)?;
    let mut out = Vec::new();
    for e in &shader.outputs {
        let mut value = [0u32; 4];
        if e.register != u32::MAX {
            let mut c = 0;
            for k in 0..4 {
                if e.mask & (1 << k) != 0 {
                    value[c] = inv.outputs[e.register as usize][k];
                    c += 1;
                }
            }
        }
        out.push((e.name.to_ascii_uppercase(), e.semantic_index, value, e.component_type));
    }
    if inv.discarded {
        out.push(("DISCARDED".into(), 0, [1; 4], 1));
    }
    out.sort_by(|a, b| (a.0.clone(), a.1).cmp(&(b.0.clone(), b.1)));
    Ok(out)
}

fn same(a: u32, b: u32, float: bool) -> bool {
    if !float {
        return a == b;
    }
    let (x, y) = (f32::from_bits(a), f32::from_bits(b));
    x == y || (x.is_nan() && y.is_nan()) || (x - y).abs() <= 2e-3 * x.abs().max(y.abs()).max(1.0)
}

#[test]
fn the_testdata_shaders_compile_and_run_as_vkd3d_compiled_them() {
    for (name, source, reference, target) in TESTDATA {
        let ours = compile(source, &[], "main", target, 0).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ours = Shader::parse(&ours).unwrap_or_else(|e| panic!("{name}: our bytecode: {e}"));
        let theirs = Shader::parse(reference).unwrap();
        assert_eq!(ours.stage, theirs.stage, "{name}");
        for seed in 1..=12u64 {
            let bindings = fake(seed);
            let a = run(&ours, seed, &bindings).unwrap_or_else(|e| panic!("{name}: {e}"));
            let b = run(&theirs, seed, &bindings).unwrap();
            assert_eq!(a.len(), b.len(), "{name}: outputs {a:?} vs {b:?}");
            for (x, y) in a.iter().zip(&b) {
                assert_eq!((&x.0, x.1), (&y.0, y.1), "{name}");
                let float = y.3 == 3;
                for k in 0..4 {
                    assert!(same(x.2[k], y.2[k], float), "{name} seed {seed}: {} {}: ours {:?} theirs {:?}", x.0, x.1, x.2, y.2);
                }
            }
        }
    }
}

#[test]
fn the_checksum_is_direct3ds() {
    for (name, _, reference, _) in TESTDATA {
        let sum = dxbc::checksum(reference);
        let stored: Vec<u32> = (0..4).map(|i| u32::from_le_bytes(reference[4 + 4 * i..8 + 4 * i].try_into().unwrap())).collect();
        assert_eq!(sum.to_vec(), stored, "{name}");
    }
}

#[test]
fn compiled_containers_carry_a_valid_checksum_and_signatures() {
    let code = compile(TESTDATA[0].1, &[], "main", "vs_4_0", 0).unwrap();
    let stored: Vec<u32> = (0..4).map(|i| u32::from_le_bytes(code[4 + 4 * i..8 + 4 * i].try_into().unwrap())).collect();
    assert_eq!(dxbc::checksum(&code).to_vec(), stored);
    let shader = Shader::parse(&code).unwrap();
    let names: Vec<&str> = shader.inputs.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["POSITION", "COLOR", "TEXCOORD"]);
    assert_eq!(shader.inputs[0].mask, 0b0111);
    let out: Vec<(&str, u32)> = shader.outputs.iter().map(|e| (e.name.as_str(), e.system_value)).collect();
    assert_eq!(out, [("SV_Position", 1), ("COLOR", 0), ("TEXCOORD", 0)]);
}

/// Compile a pixel shader returning a float4 and run it with `v` in its
/// one input (TEXCOORD0, a float4) and `cb0` as its first constant
/// buffer.
fn eval_ps(body: &str, v: [f32; 4], cb0: &[[f32; 4]]) -> [f32; 4] {
    let source = format!("cbuffer C : register(b0) {{ float4 c[8]; }};\n{body}\nfloat4 main(float4 v : TEXCOORD0) : SV_Target {{ return f(v); }}\n");
    let code = compile(&source, &[], "main", "ps_5_0", 0).unwrap_or_else(|e| panic!("{e}\n{source}"));
    let shader = Shader::parse(&code).unwrap();
    let mut inv = Invocation::new(&shader);
    inv.inputs[0] = v.map(f32::to_bits);
    let bindings = Fake { constants: vec![cb0.iter().map(|r| r.map(f32::to_bits)).collect()], sampled: Cell::new(0) };
    execute(&shader, &mut inv, &bindings).unwrap();
    inv.outputs[0].map(f32::from_bits)
}

fn near(a: [f32; 4], b: [f32; 4]) {
    for k in 0..4 {
        assert!((a[k] - b[k]).abs() <= 1e-3 * b[k].abs().max(1.0), "{a:?} != {b:?}");
    }
}

#[test]
fn functions_are_inlined_with_out_parameters_and_early_returns() {
    let body = "
        void split(float4 x, out float2 a, inout float2 b) { a = x.xy; b += x.zw; }
        float pick(float x) { if (x > 1) return 10; for (int i = 0; i < 4; i++) { if (i == 2) return x + i; } return -1; }
        float4 f(float4 v) { float2 a; float2 b = 1; split(v, a, b); return float4(a, b.x, pick(v.x)); }";
    near(eval_ps(body, [0.5, 2.0, 3.0, 4.0], &[]), [0.5, 2.0, 4.0, 2.5]);
    near(eval_ps(body, [5.0, 2.0, 3.0, 4.0], &[]), [5.0, 2.0, 4.0, 10.0]);
}

#[test]
fn matrices_multiply_as_hlsl_says() {
    // A column-major cbuffer matrix: c[0..4] are its columns.
    let body = "
        cbuffer M : register(b1) { float4x4 m; };
        float4 f(float4 v) { float4x4 n = transpose(m); return mul(m, v) + mul(v, n) + mul(transpose(n), v) * 0; }";
    let source = format!("{body}\nfloat4 main(float4 v : TEXCOORD0) : SV_Target {{ return f(v); }}\n");
    let code = compile(&source, &[], "main", "ps_5_0", 0).unwrap();
    let shader = Shader::parse(&code).unwrap();
    let mut inv = Invocation::new(&shader);
    let v = [1.0f32, 2.0, 3.0, 4.0];
    inv.inputs[0] = v.map(f32::to_bits);
    // Columns of m: m[r][c] = r * 4 + c.
    let cols: Vec<[u32; 4]> = (0..4).map(|c| core::array::from_fn(|r| ((r * 4 + c) as f32).to_bits())).collect();
    let bindings = Fake { constants: vec![Vec::new(), cols], sampled: Cell::new(0) };
    execute(&shader, &mut inv, &bindings).unwrap();
    let got = inv.outputs[0].map(f32::from_bits);
    let expect: [f32; 4] = core::array::from_fn(|r| 2.0 * (0..4).map(|c| (r * 4 + c) as f32 * v[c]).sum::<f32>());
    near(got, expect);
}

/// `#pragma pack_matrix` holds from its line to the next one. ANGLE's
/// shaders turn `row_major` on for their row-major copies of each struct
/// and back to `column_major` after them, and then declare the uniforms
/// (WebRender's text shader: `uTransform` after such structs). Read as a
/// whole-file switch, the uniform was taken by rows: every glyph's
/// position came out transposed, with w < 0, and no text was drawn (#234).
#[test]
fn pack_matrix_holds_until_the_next_pragma() {
    let run = |source: &str| {
        let code = compile(source, &[], "main", "ps_5_0", 0).unwrap_or_else(|e| panic!("{e}\n{source}"));
        let shader = Shader::parse(&code).unwrap();
        let mut inv = Invocation::new(&shader);
        let v = [1.0f32, 2.0, 3.0, 4.0];
        inv.inputs[0] = v.map(f32::to_bits);
        // Register i holds 4i..4i+3.
        let regs: Vec<[u32; 4]> = (0..4).map(|i| core::array::from_fn(|k| ((i * 4 + k) as f32).to_bits())).collect();
        let bindings = Fake { constants: vec![regs], sampled: Cell::new(0) };
        execute(&shader, &mut inv, &bindings).unwrap();
        (inv.outputs[0].map(f32::from_bits), v)
    };
    let main = "float4 main(float4 v : TEXCOORD0) : SV_Target { return mul(m, v); }\n";
    // By columns: register c is column c, m[r][c] = 4c + r.
    let by_columns = |v: [f32; 4]| -> [f32; 4] { core::array::from_fn(|r| (0..4).map(|c| (4 * c + r) as f32 * v[c]).sum()) };
    // By rows: register r is row r, m[r][c] = 4r + c.
    let by_rows = |v: [f32; 4]| -> [f32; 4] { core::array::from_fn(|r| (0..4).map(|c| (4 * r + c) as f32 * v[c]).sum()) };

    let angle = format!(
        "#pragma pack_matrix(row_major)\nstruct rm_S {{ float2 a; }};\n#pragma pack_matrix(column_major)\nstruct S {{ float2 a; }};\nuniform float4x4 m : register(c0);\n{main}"
    );
    let (got, v) = run(&angle);
    near(got, by_columns(v));

    let rows = format!("#pragma pack_matrix(column_major)\nstruct S {{ float2 a; }};\n#pragma pack_matrix(row_major)\nuniform float4x4 m : register(c0);\n{main}");
    let (got, v) = run(&rows);
    near(got, by_rows(v));

    // Written on the declaration, the keyword wins over the pragma.
    let written = format!("#pragma pack_matrix(row_major)\nuniform column_major float4x4 m : register(c0);\n{main}");
    let (got, v) = run(&written);
    near(got, by_columns(v));
}

#[test]
fn intrinsics_match_their_definitions() {
    let x = [0.3f32, -0.7, 2.5, 0.9];
    near(eval_ps("float4 f(float4 v) { return float4(atan2(v.x, v.y), atan(v.z), acos(v.w), asin(v.x)); }", x, &[]), [
        0.3f32.atan2(-0.7),
        2.5f32.atan(),
        0.9f32.acos(),
        0.3f32.asin(),
    ]);
    near(eval_ps("float4 f(float4 v) { return float4(pow(v.z, 1.5), exp(v.x), log(v.z), fmod(v.z, 0.7)); }", x, &[]), [
        2.5f32.powf(1.5),
        0.3f32.exp(),
        2.5f32.ln(),
        2.5 % 0.7,
    ]);
    near(eval_ps("float4 f(float4 v) { return float4(lerp(1, 3, v.x), smoothstep(0, 1, v.x), step(0.5, v.x), sign(v.y)); }", x, &[]), [
        1.6,
        0.3 * 0.3 * (3.0 - 0.6),
        0.0,
        -1.0,
    ]);
    near(
        eval_ps("float4 f(float4 v) { float3 a = normalize(v.xyz); return float4(cross(float3(1,0,0), float3(0,1,0)).z, length(a), distance(v.xy, 0), clamp(v.z, 0, 1)); }", x, &[]),
        [1.0, 1.0, (0.09f32 + 0.49).sqrt(), 1.0],
    );
    near(eval_ps("float4 f(float4 v) { return float4(tan(v.x), sinh(v.x), determinant(float2x2(1, 2, 3, 4)), any(v < 0) ? 1 : 0); }", x, &[]), [
        0.3f32.tan(),
        0.3f32.sinh(),
        -2.0,
        1.0,
    ]);
}

#[test]
fn integers_divide_and_shift_with_their_signs() {
    let body = "float4 f(float4 v) { int a = (int)v.x; int b = (int)v.y; uint u = (uint)v.z; return float4(a / b, a % b, u >> 1, (a << 2) | 1); }";
    near(eval_ps(body, [-7.0, 2.0, 9.0, 0.0], &[]), [-3.0, -1.0, 4.0, -27.0]);
    near(eval_ps(body, [7.0, -2.0, 9.0, 0.0], &[]), [-3.0, 1.0, 4.0, 29.0]);
}

#[test]
fn arrays_index_at_run_time() {
    let body = "
        static const float k[4] = { 10, 20, 30, 40 };
        float4 f(float4 v) { int i = (int)v.x; float a[3]; a[0] = 1; a[1] = 2; a[2] = 3; a[i] += 5; return float4(k[i], a[i], c[i + 1].y, a[0]); }";
    let cb: Vec<[f32; 4]> = (0..8).map(|i| [0.0, i as f32 * 100.0, 0.0, 0.0]).collect();
    near(eval_ps(body, [2.0, 0.0, 0.0, 0.0], &cb), [30.0, 8.0, 300.0, 1.0]);
    near(eval_ps(body, [0.0, 0.0, 0.0, 0.0], &cb), [10.0, 6.0, 100.0, 6.0]);
}

#[test]
fn structs_switches_and_ternaries() {
    let body = "
        struct S { float a; float3 b; };
        S make(float x) { S s; s.a = x; s.b = float3(x, x * 2, x * 3); return s; }
        float4 f(float4 v) {
            S s = make(v.x);
            float r = 0;
            switch ((int)v.y) { case 0: r = 1; break; case 1: case 2: r = 2; break; default: r = 3; break; }
            float3 t = v.xyz > 1 ? s.b : -s.b;
            return float4(s.a + r, t.x, t.y, t.z);
        }";
    near(eval_ps(body, [2.0, 1.0, 0.5, 0.0], &[]), [4.0, 2.0, -4.0, -6.0]);
    near(eval_ps(body, [0.5, 7.0, 3.0, 0.0], &[]), [3.5, -0.5, 1.0, 1.5]);
}

#[test]
fn the_preprocessor_takes_macros_from_the_caller() {
    let text = preprocess("#ifdef A\nfloat x = B;\n#endif\n", &[("A".into(), "".into()), ("B".into(), "2".into())]).unwrap();
    assert_eq!(text.trim(), "float x = 2 ;");
}

#[test]
fn profiles_name_stages_and_models() {
    assert_eq!(profile("vs_5_0").unwrap(), (Stage::Vertex, 5, 0));
    assert_eq!(profile("ps_4_0_level_9_3").unwrap(), (Stage::Pixel, 4, 0));
    assert!(profile("ps_3_0").is_err());
    assert!(profile("fx_5_0").is_err());
}

#[test]
fn errors_say_what_is_wrong() {
    let e = compile("float4 main() : SV_Target { return undefined_thing; }", &[], "main", "ps_4_0", 0).unwrap_err();
    assert!(e.contains("undefined_thing"), "{e}");
    let e = compile("float4 main() : SV_Target { return 1; }", &[], "other", "ps_4_0", 0).unwrap_err();
    assert!(e.contains("entrypoint"), "{e}");
}

/// A vertex shader written the way ANGLE writes them: statics for
/// attributes and varyings, a `$Globals` uniform with a register, a
/// driver cbuffer with packoffsets, helper constructors, and the input
/// and output structs filled by functions.
const ANGLE_STYLE_VS: &str = r#"
#pragma warning( disable: 3556 3571 )
float4 vec4_ctor(float2 x0, float x1, float x2) { return float4(x0, x1, x2); }
uniform float4x4 _uMatrix : register(c0);
#ifdef ANGLE_ENABLE_LOOP_FLATTEN
#define LOOP [loop]
#define FLATTEN [flatten]
#else
#define LOOP
#define FLATTEN
#endif
static float2 _aPosition = {0, 0};
static float3 _aColor = {0, 0, 0};
static float4 gl_Position = float4(0, 0, 0, 0);
static  float3 _vColor = {0, 0, 0};
cbuffer DriverConstants : register(b1)
{
    float4 dx_ViewAdjust : packoffset(c1);
    float2 dx_ViewCoords : packoffset(c2);
    float2 dx_ViewScale  : packoffset(c3);
    float clipControlOrigin : packoffset(c3.z);
    float clipControlZeroToOne : packoffset(c3.w);
};
struct VS_INPUT { float2 _aPosition : TEXCOORD0; float3 _aColor : TEXCOORD1; };
void initAttributes(VS_INPUT input) { _aPosition = input._aPosition; _aColor = input._aColor; }
struct VS_OUTPUT { float4 dx_Position : SV_Position; float4 gl_Position : TEXCOORD1; float3 v0 : TEXCOORD0; };
VS_OUTPUT generateOutput(VS_INPUT input)
{
    VS_OUTPUT output;
    output.gl_Position = gl_Position;
    output.dx_Position.x = gl_Position.x;
    output.dx_Position.y = clipControlOrigin * gl_Position.y;
    FLATTEN if (clipControlZeroToOne)
    {
        output.dx_Position.z = gl_Position.z;
    } else {
        output.dx_Position.z = (gl_Position.z + gl_Position.w) * 0.5;
    }
    output.dx_Position.w = gl_Position.w;
    output.v0 = _vColor;
    return output;
}
VS_OUTPUT main(VS_INPUT input){
    initAttributes(input);
    (_vColor = _aColor);
    (gl_Position = mul(transpose(_uMatrix), vec4_ctor(_aPosition, 0.0, 1.0)));
    return generateOutput(input);
}
"#;

#[test]
fn an_angle_style_vertex_shader() {
    let code = compile(ANGLE_STYLE_VS, &[("ANGLE_ENABLE_LOOP_FLATTEN".into(), "1".into())], "main", "vs_5_0", 0).unwrap();
    let shader = Shader::parse(&code).unwrap();
    let mut inv = Invocation::new(&shader);
    let reg = |name: &str, index: u32| shader.inputs.iter().find(|e| e.name == name && e.semantic_index == index).unwrap().register as usize;
    inv.inputs[reg("TEXCOORD", 0)] = [1.0f32, 2.0, 0.0, 0.0].map(f32::to_bits);
    inv.inputs[reg("TEXCOORD", 1)] = [0.25f32, 0.5, 0.75, 0.0].map(f32::to_bits);
    // $Globals in b0: the matrix's registers, GL's columns as ANGLE
    // uploads them (a scale by 2 and a move of +3 in x).
    let m: [[f32; 4]; 4] = [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [3.0, 0.0, 0.0, 1.0]];
    let globals: Vec<[u32; 4]> = m.iter().map(|c| c.map(f32::to_bits)).collect();
    let mut driver = vec![[0u32; 4]; 4];
    driver[3][2] = (-1.0f32).to_bits();
    let bindings = Fake { constants: vec![globals, driver], sampled: Cell::new(0) };
    execute(&shader, &mut inv, &bindings).unwrap();
    let out = |name: &str, index: u32| {
        let e = shader.outputs.iter().find(|e| e.name.eq_ignore_ascii_case(name) && e.semantic_index == index).unwrap();
        inv.outputs[e.register as usize].map(f32::from_bits)
    };
    // The registers are HLSL columns (column_major): register j holds
    // column j of _uMatrix, which is then the matrix of the data, M;
    // mul(transpose(_uMatrix), v) is M^T v = (2, 4, 0, 3 + 1). The
    // position's y is flipped by clipControlOrigin and its z made
    // (z + w) / 2.
    near(out("SV_Position", 0), [2.0, -4.0, 2.0, 4.0]);
    near(out("TEXCOORD", 1), [2.0, 4.0, 0.0, 4.0]);
    let c = out("TEXCOORD", 0);
    near([c[0], c[1], c[2], 0.0], [0.25, 0.5, 0.75, 0.0]);
}

/// HLSL that ANGLE (Firefox's libGLESv2.dll) handed D3DCompile for
/// scripts/guests/angle.c's two programs, kept by OTW_DUMP_HLSL.
const ANGLE: &[(&str, &str, &str)] = &[
    ("angle_color_vs", include_str!("testdata/angle_color_vs.hlsl"), "vs_5_0"),
    ("angle_color_ps", include_str!("testdata/angle_color_ps.hlsl"), "ps_5_0"),
    ("angle_texture_vs", include_str!("testdata/angle_texture_vs.hlsl"), "vs_5_0"),
    ("angle_texture_ps", include_str!("testdata/angle_texture_ps.hlsl"), "ps_5_0"),
];

fn angle(name: &str) -> Shader {
    let (_, source, target) = ANGLE.iter().find(|(n, ..)| *n == name).unwrap();
    let defines = [("ANGLE_ENABLE_LOOP_FLATTEN".to_string(), "1".to_string())];
    let code = compile(source, &defines, "main", target, 0).unwrap_or_else(|e| panic!("{name}: {e}"));
    Shader::parse(&code).unwrap()
}

/// The register of the element with this semantic.
fn element(elements: &[otw_shader::dxbc::SignatureElement], name: &str, index: u32) -> usize {
    elements.iter().find(|e| e.name.eq_ignore_ascii_case(name) && e.semantic_index == index).unwrap().register as usize
}

#[test]
fn angles_shaders_compile_and_run() {
    for (name, ..) in ANGLE {
        let _ = angle(name);
    }
    // The coloured triangle's pixel shader: the varying, opaque.
    let ps = angle("angle_color_ps");
    let mut inv = Invocation::new(&ps);
    inv.inputs[element(&ps.inputs, "TEXCOORD", 0)] = [0.1f32, 0.2, 0.3, 0.0].map(f32::to_bits);
    execute(&ps, &mut inv, &Fake { constants: vec![], sampled: Cell::new(0) }).unwrap();
    near(inv.outputs[element(&ps.outputs, "SV_TARGET", 0)].map(f32::from_bits), [0.1, 0.2, 0.3, 1.0]);

    // The textured quad's: texture2D through gl_texture2D(samplerIndex,
    // ...) on textures2D[0], times the tint, times the loop's sum (1).
    // The struct declared in DriverConstants is laid out, not read.
    let ps = angle("angle_texture_ps");
    let mut inv = Invocation::new(&ps);
    inv.inputs[element(&ps.inputs, "TEXCOORD", 0)] = [0.25f32, 0.75, 0.0, 0.0].map(f32::to_bits);
    let tint = vec![[1.0f32, 0.5, 1.0, 2.0].map(f32::to_bits)];
    let bindings = Fake { constants: vec![tint], sampled: Cell::new(0) };
    execute(&ps, &mut inv, &bindings).unwrap();
    assert_eq!(bindings.sampled.get(), 1);
    // The fake texel: (u + texture, 2v + sampler, lod, 0.5).
    near(inv.outputs[element(&ps.outputs, "SV_TARGET", 0)].map(f32::from_bits), [0.25, 0.75, 0.0, 1.0]);
}

#[test]
fn array_sizes_past_hlsls_are_refused_not_made() {
    // #351: an array's sizes were any i64 cut to u32, and their product
    // overflowed or was made as buffers of initialisers and registers.
    let ps = |decl: &str| compile(&format!("{decl}\nfloat4 main() : SV_Target {{ return 1; }}"), &[], "main", "ps_5_0", 0);
    assert!(ps("static float a[4] = { 1, 2, 3, 4 };").is_ok());
    assert!(ps("groupshared float g[8192];").is_ok());
    for decl in ["static float a[0];", "static float a[-1];", "static float a[65537];", "static float4 a[65536][65536];", "static float a[2048][2048];"] {
        let e = ps(decl).unwrap_err();
        assert!(e.contains("X3059"), "{decl}: {e}");
    }
}

#[test]
fn a_samplers_effect_state_block_is_read_and_left_out() {
    // OBS Studio writes each sampler with its states (#1916): `SamplerState
    // s { Filter = Linear; AddressU = Clamp; };`; every pixel shader of it
    // failed ("expected ';' near '{'"), and OBS said the GPU was not
    // supported. Outside an effect the states do nothing: the program
    // is the one without them.
    let ps = |sampler: &str| {
        let source = format!(
            "uniform Texture2D image;\n{sampler}\nstruct V {{ float4 pos : SV_Position; float2 uv : TEXCOORD0; }};\nfloat4 main(V v) : SV_Target {{ return image.Sample(s, v.uv); }}\n"
        );
        compile(&source, &[], "main", "ps_4_0", 0).unwrap_or_else(|e| panic!("{e}\n{source}"))
    };
    let plain = ps("SamplerState s;");
    assert_eq!(ps("SamplerState s {\n\tFilter = Linear;\n\n\tAddressU = Clamp;\n\tAddressV = Clamp;\n};"), plain);
    assert_eq!(ps("SamplerState s { Filter = MIN_MAG_MIP_POINT; BorderColor = float4(0, 0, 0, 1); };"), plain);
    assert_eq!(ps("sampler s = sampler_state { Texture = <image>; MinFilter = Linear; };"), plain);
    assert!(compile("SamplerState s { Filter = Linear;\nfloat4 main() : SV_Target { return 1; }", &[], "main", "ps_4_0", 0).is_err(), "an open block");
}
