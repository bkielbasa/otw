//! The container and signatures by hand, and shaders compiled from HLSL
//! (testdata/, by scripts/build-test-shaders.sh) run with known inputs.

use std::cell::Cell;

use super::{
    exec::{f16_to_f32, f32_to_f16},
    execute, Bindings, Invocation, Shader, Stage,
};

const VS_TRANSFORM: &[u8] = include_bytes!("testdata/vs_transform.dxbc");
const PS_TEXTURE: &[u8] = include_bytes!("testdata/ps_texture.dxbc");
const PS_FLOW: &[u8] = include_bytes!("testdata/ps_flow.dxbc");
const PS_INT: &[u8] = include_bytes!("testdata/ps_int.dxbc");
const VS_INDEX: &[u8] = include_bytes!("testdata/vs_index.dxbc");
const PS_MATH: &[u8] = include_bytes!("testdata/ps_math.dxbc");
const PS_RESOURCES: &[u8] = include_bytes!("testdata/ps_resources.dxbc");

fn fb(v: [f32; 4]) -> [u32; 4] {
    v.map(f32::to_bits)
}

fn bf(v: [u32; 4]) -> [f32; 4] {
    v.map(f32::from_bits)
}

fn close(actual: [f32; 4], expected: [f32; 4]) {
    for i in 0..4 {
        assert!((actual[i] - expected[i]).abs() < 1e-4, "{actual:?} != {expected:?}");
    }
}

/// Constant buffers as rows of floats or bits; textures answering with
/// what they were asked.
#[derive(Default)]
struct Fake {
    constants: Vec<Vec<[u32; 4]>>,
    sampled: Cell<Option<(u32, u32)>>,
}

impl Bindings for Fake {
    fn constant(&self, slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(slot as usize).and_then(|c| c.get(index as usize)).copied().unwrap_or_default()
    }

    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], lod: Option<f32>, _bias: f32, compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        self.sampled.set(Some((texture, sampler)));
        if let Some(reference) = compare {
            return [reference * 10.0, 0.0, 0.0, 0.0];
        }
        match lod {
            Some(lod) => [lod, 0.0, coord[0], coord[1]],
            None => [coord[0], coord[1], 0.5, 1.0],
        }
    }

    fn load(&self, _texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        fb([coord[0] as f32, coord[1] as f32, coord[2] as f32, 0.0])
    }

    fn resinfo(&self, _texture: u32, _mip: u32) -> [f32; 4] {
        [64.0, 32.0, 1.0, 7.0]
    }
}

fn input(shader: &Shader, inv: &mut Invocation, name: &str, value: [u32; 4]) {
    let e = shader.inputs.iter().find(|e| e.name.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("input {name}"));
    inv.inputs[e.register as usize] = value;
}

fn output(shader: &Shader, inv: &Invocation, name: &str) -> [u32; 4] {
    let e = shader.outputs.iter().find(|e| e.name.eq_ignore_ascii_case(name)).unwrap_or_else(|| panic!("output {name}"));
    inv.outputs[e.register as usize]
}

/// A container of the given chunks.
fn container(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let header = 32 + 4 * chunks.len();
    let mut out = b"DXBC".to_vec();
    out.extend([0u8; 16]);
    out.extend(1u32.to_le_bytes());
    let total = header + chunks.iter().map(|c| 8 + c.1.len()).sum::<usize>();
    out.extend((total as u32).to_le_bytes());
    out.extend((chunks.len() as u32).to_le_bytes());
    let mut at = header;
    for c in chunks {
        out.extend((at as u32).to_le_bytes());
        at += 8 + c.1.len();
    }
    for (tag, data) in chunks {
        out.extend(*tag);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
    }
    out
}

fn words(tokens: &[u32]) -> Vec<u8> {
    tokens.iter().flat_map(|t| t.to_le_bytes()).collect()
}

/// `ps_4_0` with `program` after the version and length tokens.
fn pixel_program(program: &[u32]) -> Vec<u8> {
    let mut tokens = vec![0x40, program.len() as u32 + 2];
    tokens.extend(program);
    container(&[(b"SHDR", words(&tokens))])
}

const O0: u32 = 0x0010_20F2; // o0.xyzw
const V0: u32 = 0x0010_1E46; // v0.xyzw
const IMM4: u32 = 0x0000_4E46; // l(a, b, c, d)

#[test]
fn signatures_are_read_by_hand() {
    // ISGN: one element, COLOR1 in v2.xyzw, xyz used.
    let mut isgn = words(&[1, 8, 32, 1, 0, 3, 2]);
    isgn.extend([0x0F, 0x07, 0, 0]);
    isgn.extend(b"COLOR\0\0\0");
    // OSG5: a stream, then SV_Target0 in o0.
    let mut osg5 = words(&[1, 8, 0, 36, 0, 0, 3, 0]);
    osg5.extend([0x0F, 0x00, 0, 0]);
    osg5.extend(b"SV_Target\0\0\0");
    let program = words(&[0x40, 3, 0x0100_003E]);
    let bytes = container(&[(b"ISGN", isgn), (b"OSG5", osg5), (b"SHEX", program)]);
    let shader = Shader::parse(&bytes).unwrap();
    assert_eq!(shader.stage, Stage::Pixel);
    assert_eq!(shader.version, (4, 0));
    let e = &shader.inputs[0];
    assert_eq!((e.name.as_str(), e.semantic_index, e.component_type, e.register, e.mask, e.used_mask), ("COLOR", 1, 3, 2, 0xF, 7));
    assert_eq!(shader.outputs[0].name, "SV_Target");
    assert!(!shader.writes_depth() && !shader.uses_discard());
    assert_eq!(Invocation::new(&shader).inputs.len(), 3);
}

#[test]
fn bad_containers_and_unknown_opcodes_are_errors() {
    assert!(Shader::parse(b"DXBX").is_err());
    let error = Shader::parse(&pixel_program(&[250 | (1 << 24)])).unwrap_err();
    assert!(error.contains("250"), "{error}");
}

#[test]
fn immediates_modifiers_and_saturate() {
    // dcl_output o0; mov o0, l(1, 2, 3, 4); ret
    let shader = Shader::parse(&pixel_program(&[
        101 | (3 << 24), O0, 0,
        54 | (8 << 24), O0, 0, IMM4, 1f32.to_bits(), 2f32.to_bits(), 3f32.to_bits(), 4f32.to_bits(),
        62 | (1 << 24),
    ]))
    .unwrap();
    let mut inv = Invocation::new(&shader);
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    assert_eq!(bf(inv.outputs[0]), [1.0, 2.0, 3.0, 4.0]);

    // dcl_input v0; mov o0, -|v0|
    let shader = Shader::parse(&pixel_program(&[
        95 | (3 << 24), 0x0010_10F2, 0,
        101 | (3 << 24), O0, 0,
        54 | (6 << 24), O0, 0, V0 | 0x8000_0000, 0xC1, 0,
        62 | (1 << 24),
    ]))
    .unwrap();
    let mut inv = Invocation::new(&shader);
    inv.inputs[0] = fb([1.0, -2.0, 3.0, -4.0]);
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    assert_eq!(bf(inv.outputs[0]), [-1.0, -2.0, -3.0, -4.0]);

    // mov_sat o0, v0
    let shader = Shader::parse(&pixel_program(&[54 | (1 << 13) | (5 << 24), O0, 0, V0, 0, 62 | (1 << 24)])).unwrap();
    let mut inv = Invocation::new(&shader);
    inv.inputs = vec![fb([-1.0, 0.5, 2.0, f32::NAN])];
    inv.outputs = vec![[0; 4]];
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    assert_eq!(bf(inv.outputs[0]), [0.0, 0.5, 1.0, 0.0]);
}

#[test]
fn the_immediate_constant_buffer_by_relative_index() {
    // dcl_immediateConstantBuffer { (1,2,3,4), (5,6,7,8) }; dcl_input v0;
    // dcl_output o0; mov o0, icb[v0.x + 0].wzyx; ret
    let mut program = vec![53 | (3 << 11), 10];
    program.extend((1..=8).map(|i| (i as f32).to_bits()));
    program.extend([95 | (3 << 24), 0x0010_10F2, 0, 101 | (3 << 24), O0, 0]);
    let icb_relative = 2 | 4 | (0x1B << 4) | (9 << 12) | (1 << 20) | (2 << 22);
    program.extend([54 | (6 << 24), O0, 0, icb_relative, 0x0010_100A, 0, 62 | (1 << 24)]);
    let shader = Shader::parse(&pixel_program(&program)).unwrap();
    let mut inv = Invocation::new(&shader);
    inv.inputs[0] = [1, 0, 0, 0];
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    assert_eq!(bf(inv.outputs[0]), [8.0, 7.0, 6.0, 5.0]);
}

#[test]
fn unsupported_instructions_fail_when_reached() {
    // dadd (191), with made-up operands, is kept but not run.
    let shader = Shader::parse(&pixel_program(&[191 | (3 << 24), 0, 0, 62 | (1 << 24)])).unwrap();
    let mut inv = Invocation::new(&shader);
    let error = execute(&shader, &mut inv, &Fake::default()).unwrap_err();
    assert!(error.contains("191"), "{error}");
}

#[test]
fn half_floats_convert_both_ways() {
    assert_eq!(f32_to_f16(1.0), 0x3C00);
    assert_eq!(f32_to_f16(-2.5), 0xC100);
    assert_eq!(f32_to_f16(65536.0), 0x7C00);
    assert_eq!(f32_to_f16(5.960_464_5e-8), 0x0001);
    assert_eq!(f16_to_f32(0x3C00), 1.0);
    assert_eq!(f16_to_f32(0xC100), -2.5);
    assert_eq!(f16_to_f32(0x0001), 5.960_464_5e-8);
    assert!(f16_to_f32(0x7E00).is_nan());
}

#[test]
fn a_vertex_shader_transforms_by_a_constant_buffer_matrix() {
    let shader = Shader::parse(VS_TRANSFORM).unwrap();
    assert_eq!(shader.stage, Stage::Vertex);
    let mut inv = Invocation::new(&shader);
    input(&shader, &mut inv, "POSITION", fb([1.0, 2.0, 3.0, 0.0]));
    input(&shader, &mut inv, "COLOR", fb([1.0, 0.5, 0.25, 1.0]));
    // Column-major: each row of the buffer is a column of the matrix.
    let bindings = Fake {
        constants: vec![vec![
            fb([2.0, 0.0, 0.0, 10.0]),
            fb([0.0, 3.0, 0.0, 20.0]),
            fb([0.0, 0.0, 4.0, 30.0]),
            fb([0.0, 0.0, 0.0, 1.0]),
            fb([0.5, 1.0, 2.0, 1.0]),
        ]],
        ..Fake::default()
    };
    execute(&shader, &mut inv, &bindings).unwrap();
    assert_eq!(bf(output(&shader, &inv, "SV_Position")), [12.0, 26.0, 42.0, 1.0]);
    assert_eq!(bf(output(&shader, &inv, "COLOR")), [0.5, 0.5, 0.5, 1.0]);
}

#[test]
fn a_pixel_shader_samples_a_texture() {
    let shader = Shader::parse(PS_TEXTURE).unwrap();
    assert_eq!(shader.resources(), (&[0u32][..], &[0u32][..]));
    let color = shader.inputs.iter().find(|e| e.name == "COLOR").unwrap();
    assert_eq!(shader.interpolation(color.register), 2); // linear
    let mut inv = Invocation::new(&shader);
    input(&shader, &mut inv, "TEXCOORD", fb([0.25, 0.75, 0.0, 0.0]));
    input(&shader, &mut inv, "COLOR", fb([2.0, 2.0, 2.0, 0.5]));
    let bindings = Fake::default();
    execute(&shader, &mut inv, &bindings).unwrap();
    assert_eq!(bindings.sampled.get(), Some((0, 0)));
    assert_eq!(bf(output(&shader, &inv, "SV_Target")), [0.5, 1.5, 1.0, 0.5]);
}

#[test]
fn flow_discard_loops_and_branches() {
    let shader = Shader::parse(PS_FLOW).unwrap();
    assert!(shader.uses_discard());
    let run = |count: i32, threshold: f32, uv: [f32; 2]| {
        let mut inv = Invocation::new(&shader);
        input(&shader, &mut inv, "TEXCOORD", fb([uv[0], uv[1], 0.0, 0.0]));
        let bindings = Fake { constants: vec![vec![[count as u32, threshold.to_bits(), 0, 0]]], ..Fake::default() };
        execute(&shader, &mut inv, &bindings).unwrap();
        (inv.discarded, bf(output(&shader, &inv, "SV_Target")))
    };
    assert!(run(4, 0.5, [0.25, 0.75]).0);
    assert_eq!(run(4, 0.0, [0.5, 0.75]), (false, [3.0, 1.0, 0.0, 1.0]));
    assert_eq!(run(100, 0.0, [0.5, 3.0]), (false, [12.0, 1.0, 0.0, 1.0]));
    assert_eq!(run(2, 0.0, [0.5, 0.25]), (false, [0.5, 0.25, 0.0, 1.0]));
    assert_eq!(run(0, 0.0, [0.5, 0.25]), (false, [0.0, 0.25, 0.0, 1.0]));
}

#[test]
fn integer_and_bit_operations() {
    let shader = Shader::parse(PS_INT).unwrap();
    assert_eq!(shader.version, (5, 0));
    let a = shader.inputs.iter().find(|e| e.name == "A").unwrap();
    assert_eq!(shader.interpolation(a.register), 1); // constant
    let mut inv = Invocation::new(&shader);
    input(&shader, &mut inv, "A", [11, 0xF0, 16, 10]);
    input(&shader, &mut inv, "B", [-3i32 as u32, 5, 0, 0]);
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    assert_eq!(output(&shader, &inv, "SV_Target"), [10, 62, 132, -13i32 as u32]);
}

#[test]
fn immediate_constants_indexable_temps_relative_addressing_and_switch() {
    let shader = Shader::parse(VS_INDEX).unwrap();
    let bindings = Fake { constants: vec![(0..8).map(|i| fb([i as f32, i as f32 * 10.0, 0.0, 1.0])).collect()], ..Fake::default() };
    let run = |id: u32, k: i32| {
        let mut inv = Invocation::new(&shader);
        input(&shader, &mut inv, "SV_VertexID", [id; 4]);
        input(&shader, &mut inv, "K", [k as u32; 4]);
        execute(&shader, &mut inv, &bindings).unwrap();
        ["SV_Position", "COLOR", "TEX", "S"].map(|name| bf(output(&shader, &inv, name)))
    };
    let [pos, c, t, s] = run(2, 3);
    assert_eq!(pos, [-1.0, 1.0, 0.0, 1.0]);
    assert_eq!(c, [5.0, 50.0, 0.0, 1.0]);
    assert_eq!(t, [6.0, 9.0, 0.0, 0.0]);
    assert_eq!(s, [3.0; 4]);
    let [pos, c, t, s] = run(5, 1);
    assert_eq!(pos, [1.0, -1.0, 0.0, 1.0]);
    assert_eq!(c, [6.0, 60.0, 0.0, 1.0]);
    assert_eq!(t, [5.0, 0.0, 0.0, 0.0]);
    assert_eq!(s, [2.0; 4]);
    assert_eq!(run(0, 0)[3], [1.0; 4]);
}

#[test]
fn float_arithmetic() {
    let shader = Shader::parse(PS_MATH).unwrap();
    let mut inv = Invocation::new(&shader);
    let a = [0.25f32, 1.5, 4.0, 2.0];
    input(&shader, &mut inv, "A", fb(a));
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    let expected = [
        a[0].sin() + a[1].cos(),
        16.0 + 1.0 + 0.25,
        2.0 + 4.0 + 2.0 + 0.0,
        1.0 / 2f32.sqrt() + 2.0 + 0.75 + 7.0 + 1.5 + 2.0 + 0.25 + (0.375 + 6.0 + 8.0) + 0.125,
    ];
    close(bf(output(&shader, &inv, "SV_Target")), expected);
}

#[test]
fn texture_level_load_size_and_comparison() {
    let shader = Shader::parse(PS_RESOURCES).unwrap();
    let mut inv = Invocation::new(&shader);
    input(&shader, &mut inv, "SV_Position", fb([3.5, 4.5, 0.0, 1.0]));
    input(&shader, &mut inv, "UV", fb([0.5, 0.5, 0.0, 0.0]));
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    // ld r2.xyxz: the texel asked for is (3, 4, 3) at mip 0.
    close(bf(output(&shader, &inv, "SV_Target")), [74.0, 41.0, 8.5, 5.5]);
}
