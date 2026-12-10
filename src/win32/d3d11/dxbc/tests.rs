//! The container and signatures by hand, and shaders compiled from HLSL
//! (testdata/, by scripts/build-test-shaders.sh) run with known inputs.

use std::cell::Cell;

use super::{
    exec::{f16_to_f32, f32_to_f16},
    execute, Bindings, Invocation, Lod, Shader, Stage,
};

const VS_TRANSFORM: &[u8] = include_bytes!("testdata/vs_transform.dxbc");
const PS_TEXTURE: &[u8] = include_bytes!("testdata/ps_texture.dxbc");
const PS_FLOW: &[u8] = include_bytes!("testdata/ps_flow.dxbc");
const PS_INT: &[u8] = include_bytes!("testdata/ps_int.dxbc");
const VS_INDEX: &[u8] = include_bytes!("testdata/vs_index.dxbc");
const PS_MATH: &[u8] = include_bytes!("testdata/ps_math.dxbc");
const PS_RESOURCES: &[u8] = include_bytes!("testdata/ps_resources.dxbc");
const GS_QUAD: &[u8] = include_bytes!("testdata/gs_quad.dxbc");
const PS_DERIV: &[u8] = include_bytes!("testdata/ps_deriv.dxbc");
const PS_MIP: &[u8] = include_bytes!("testdata/ps_mip.dxbc");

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
    /// Per interface slot: the function table and `this`.
    interfaces: Vec<(u32, [u32; 4])>,
}

impl Bindings for Fake {
    fn constant(&self, slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(slot as usize).and_then(|c| c.get(index as usize)).copied().unwrap_or_default()
    }

    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        self.sampled.set(Some((texture, sampler)));
        if let Some(reference) = compare {
            return [reference * 10.0, 0.0, 0.0, 0.0];
        }
        match lod {
            Lod::Level(lod) => [lod, 0.0, coord[0], coord[1]],
            Lod::Gradient { .. } => [coord[0], coord[1], 0.5, 1.0],
        }
    }

    fn load(&self, _texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        fb([coord[0] as f32, coord[1] as f32, coord[2] as f32, 0.0])
    }

    fn resinfo(&self, _texture: u32, _mip: u32) -> [f32; 4] {
        [64.0, 32.0, 1.0, 7.0]
    }

    /// What it was asked: texture and channel, the reference (-1: none),
    /// the offset.
    fn gather(&self, texture: u32, sampler: u32, coord: [f32; 4], channel: u32, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        self.sampled.set(Some((texture, sampler)));
        assert_eq!(&coord[..2], &[0.25, 0.75]);
        [(texture * 10 + channel) as f32, compare.unwrap_or(-1.0), offset[0] as f32, offset[1] as f32]
    }

    fn interface(&self, slot: u32) -> (u32, [u32; 4]) {
        self.interfaces.get(slot as usize).copied().unwrap_or((u32::MAX, [0; 4]))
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
    // sample_pos (110), with made-up operands, is kept but not run.
    let shader = Shader::parse(&pixel_program(&[110 | (3 << 24), 0, 0, 62 | (1 << 24)])).unwrap();
    let mut inv = Invocation::new(&shader);
    let error = execute(&shader, &mut inv, &Fake::default()).unwrap_err();
    assert!(error.contains("110"), "{error}");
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

#[test]
fn a_geometry_shader_turns_a_point_into_a_strip() {
    let shader = Shader::parse(GS_QUAD).unwrap();
    assert_eq!(shader.stage, Stage::Geometry);
    assert_eq!((shader.input_primitive(), shader.output_topology(), shader.max_output_vertices()), (1, 5, 4));
    assert_eq!(shader.input_vertices(), 1);
    let mut inv = Invocation::new(&shader);
    // POSITION in v[0][0].xy, SIZE in v[0][0].zw (packed by the compiler).
    let center = shader.inputs.iter().find(|e| e.name == "POSITION").unwrap();
    let size = shader.inputs.iter().find(|e| e.name == "SIZE").unwrap();
    assert_eq!((center.register, center.mask, size.register, size.mask), (0, 0x3, 0, 0xC));
    inv.inputs[0] = fb([0.5, -0.25, 0.25, 0.5]);
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    let position = shader.outputs.iter().find(|e| e.system_value == 1).unwrap().register as usize;
    let uv = shader.outputs.iter().find(|e| e.name == "TEXCOORD").unwrap().register as usize;
    assert_eq!(inv.emitted.len(), 5, "four vertices and a cut");
    assert!(inv.emitted[4].is_none());
    let vertices: Vec<([f32; 4], [f32; 2])> = inv.emitted[..4]
        .iter()
        .map(|v| {
            let v = v.as_ref().unwrap();
            let t = bf(v[uv]);
            (bf(v[position]), [t[0], t[1]])
        })
        .collect();
    assert_eq!(vertices[0], ([0.25, 0.25, 0.5, 1.0], [0.0, 0.0]));
    assert_eq!(vertices[1], ([0.75, 0.25, 0.5, 1.0], [1.0, 0.0]));
    assert_eq!(vertices[2], ([0.25, -0.75, 0.5, 1.0], [0.0, 1.0]));
    assert_eq!(vertices[3], ([0.75, -0.75, 0.5, 1.0], [1.0, 1.0]));
}

#[test]
fn a_geometry_shader_reads_each_vertex_of_its_primitive() {
    // gs_4_0, triangle in, point list out: o0 = v[2][0] then v[0][0].
    let tokens = [
        0x0002_0040, 0, // gs_4_0, length (patched)
        0x0100_185D, // dcl_inputprimitive triangle
        0x0100_085C, // dcl_outputtopology pointlist
        0x0200_005E, 2, // dcl_maxout 2
        0x0400_005F, 0x0020_10F2, 3, 0, // dcl_input v[3][0].xyzw
        0x0300_0065, O0, 0, // dcl_output o0.xyzw
        0x0600_0036, O0, 0, 0x0020_1E46, 2, 0, // mov o0, v[2][0]
        0x0100_0013, // emit
        0x0600_0036, O0, 0, 0x0020_1E46, 0, 0, // mov o0, v[0][0]
        0x0100_0013, // emit
        0x0100_0013, // emit: past dcl_maxout, dropped
        0x0100_003E, // ret
    ];
    let mut tokens = tokens.to_vec();
    tokens[1] = tokens.len() as u32;
    let shader = Shader::parse(&container(&[(b"SHDR", words(&tokens))])).unwrap();
    assert_eq!(shader.input_vertices(), 3);
    let mut inv = Invocation::new(&shader);
    assert_eq!((inv.vertex_stride, inv.inputs.len()), (1, 3));
    for (n, slot) in inv.inputs.iter_mut().enumerate() {
        *slot = [n as u32 + 10; 4];
    }
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    let emitted: Vec<u32> = inv.emitted.iter().map(|v| v.as_ref().unwrap()[0][0]).collect();
    assert_eq!(emitted, [12, 10]);
}

#[test]
fn derivatives_difference_the_neighbours_runs() {
    let shader = Shader::parse(PS_DERIV).unwrap();
    assert!(shader.uses_derivatives());
    let mut inv = Invocation::new(&shader);
    let run = |inv: &mut Invocation, uv: [f32; 2]| {
        input(&shader, inv, "TEXCOORD", fb([uv[0], uv[1], 0.0, 0.0]));
        execute(&shader, inv, &Fake::default()).unwrap();
    };
    // The neighbours first: right of the pixel, and below it.
    inv.record_derivatives();
    run(&mut inv, [0.5, 0.5]);
    let right = inv.take_recorded();
    inv.record_derivatives();
    run(&mut inv, [0.25, 0.75]);
    let below = inv.take_recorded();
    assert_eq!(right.len(), 3, "three derivative points: {right:?}");
    inv.use_derivatives(right, below, [1.0, 1.0]);
    run(&mut inv, [0.25, 0.5]);
    // ddx(uv.x), ddy(uv.y), ddx(uv.x * uv.x), ddy(uv.x)
    close(bf(output(&shader, &inv, "SV_Target")), [0.25, 0.25, 0.25 - 0.0625, 0.0]);
    // The neighbour on the left: the difference the other way round.
    inv.record_derivatives();
    run(&mut inv, [0.0, 0.5]);
    let left = inv.take_recorded();
    inv.use_derivatives(left, Vec::new(), [-1.0, 1.0]);
    run(&mut inv, [0.25, 0.5]);
    close(bf(output(&shader, &inv, "SV_Target")), [0.25, 0.0, 0.0625, 0.0]);
    // Alone: no derivatives.
    inv.no_derivatives();
    run(&mut inv, [0.25, 0.5]);
    close(bf(output(&shader, &inv, "SV_Target")), [0.0; 4]);
}

/// Samples answering with the level of detail they were given.
struct Gradients;

impl Bindings for Gradients {
    fn constant(&self, _slot: u32, _index: u32) -> [u32; 4] {
        [0; 4]
    }

    fn sample(&self, _texture: u32, _sampler: u32, _coord: [f32; 4], lod: Lod, _compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        match lod {
            Lod::Gradient { ddx, ddy, .. } => [ddx[0], ddy[1], 0.0, 1.0],
            Lod::Level(l) => [l, l, l, 1.0],
        }
    }

    fn load(&self, _texture: u32, _coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        [0; 4]
    }

    fn resinfo(&self, _texture: u32, _mip: u32) -> [f32; 4] {
        [0.0; 4]
    }
}

#[test]
fn an_implicit_sample_gets_its_coordinates_derivatives() {
    let shader = Shader::parse(PS_MIP).unwrap();
    assert!(shader.uses_derivatives());
    assert!(!Shader::parse(PS_MATH).unwrap().uses_derivatives());
    let mut inv = Invocation::new(&shader);
    let run = |inv: &mut Invocation, uv: [f32; 2]| {
        input(&shader, inv, "TEXCOORD", fb([uv[0], uv[1], 0.0, 0.0]));
        execute(&shader, inv, &Gradients).unwrap();
    };
    inv.record_derivatives();
    run(&mut inv, [0.125, 0.0]);
    let x = inv.take_recorded();
    inv.record_derivatives();
    run(&mut inv, [0.0, 0.0625]);
    let y = inv.take_recorded();
    inv.use_derivatives(x, y, [1.0, 1.0]);
    run(&mut inv, [0.0, 0.0]);
    // rgb * a, with a = 1: (ddx.u, ddy.v, 0).
    close(bf(output(&shader, &inv, "SV_Target")), [0.125, 0.0625, 0.0, 1.0]);
}

// ── Hull, domain and compute shaders, geometry streams ─────────────────

const HS_QUAD: &[u8] = include_bytes!("testdata/hs_quad.dxbc");
const DS_QUAD: &[u8] = include_bytes!("testdata/ds_quad.dxbc");
const CS_IMAGE: &[u8] = include_bytes!("testdata/cs_image.dxbc");
const GS_STREAMS: &[u8] = include_bytes!("testdata/gs_streams.dxbc");

#[test]
fn a_hull_shaders_declarations_and_phases_are_read() {
    let shader = Shader::parse(HS_QUAD).unwrap();
    assert_eq!(shader.stage, Stage::Hull);
    let p = shader.program();
    assert_eq!((p.input_control_points, p.output_control_points), (4, 4));
    // Quad domain, integer partitioning, clockwise triangles.
    assert_eq!((p.domain, p.partitioning, p.output_primitive), (3, 1, 3));
    let kinds: Vec<u16> = p.phases.iter().map(|ph| ph.kind).collect();
    assert_eq!(kinds, [super::op::HS_CONTROL_POINT_PHASE, super::op::HS_FORK_PHASE]);
    // The patch constant signature: four edges, two insides, a colour.
    let factors: Vec<u32> = shader.patch.iter().map(|e| e.system_value).collect();
    assert_eq!(factors, [11, 11, 11, 11, 12, 12, 0]);
}

#[test]
fn a_hull_shaders_phases_run_per_control_point_and_per_patch() {
    let shader = Shader::parse(HS_QUAD).unwrap();
    let p = shader.program();
    let mut inv = Invocation::new(&shader);
    let stride = inv.vertex_stride;
    for point in 0..4 {
        inv.inputs[point * stride] = fb([point as f32, 10.0 + point as f32, 0.0, 0.0]);
        inv.inputs[point * stride + 1] = fb([point as f32, 1.0, 0.0, 1.0]);
    }
    // The control point phase: point 2's position.
    inv.control_point = 2;
    super::resume(&shader, &mut inv, &Fake::default(), p.phases[0].start as usize, true, &mut []).unwrap();
    assert_eq!(bf(inv.outputs[0])[..2], [2.0, 12.0]);
    // The fork phase: the factors and the colours' average.
    inv.keep_outputs = true;
    super::resume(&shader, &mut inv, &Fake::default(), p.phases[1].start as usize, true, &mut []).unwrap();
    for r in 0..6 {
        assert_eq!(f32::from_bits(inv.outputs[r][0]), 8.0, "o{r}");
    }
    assert_eq!(bf(inv.outputs[6]), [1.5, 1.0, 0.0, 1.0]);
}

#[test]
fn a_domain_shader_reads_its_control_points_patch_and_location() {
    let shader = Shader::parse(DS_QUAD).unwrap();
    assert_eq!(shader.stage, Stage::Domain);
    let mut inv = Invocation::new(&shader);
    let stride = inv.vertex_stride;
    for (point, pos) in [[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]].iter().enumerate() {
        inv.inputs[point * stride] = fb([pos[0], pos[1], 0.0, 0.0]);
    }
    inv.patch[6] = fb([0.25, 0.5, 0.75, 1.0]);
    inv.domain = [0.5, 0.0, 0.0];
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    // The top edge's middle, raised by 0.4 * 0.25.
    close(bf(inv.outputs[0]), [0.0, 1.1, 0.5, 1.0]);
    assert_eq!(bf(inv.outputs[1]), [0.25, 0.5, 0.75, 1.0]);
    inv.domain = [0.25, 1.0, 0.0];
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    close(bf(inv.outputs[0]), [-0.5, -1.0, 0.5, 1.0]);
}

#[test]
fn a_compute_shaders_group_and_memory_are_declared() {
    let shader = Shader::parse(CS_IMAGE).unwrap();
    assert_eq!(shader.stage, Stage::Compute);
    let p = shader.program();
    assert_eq!(p.thread_group, [8, 8, 1]);
    assert_eq!(p.uavs, [(0, super::Access::Typed), (1, super::Access::Structured(4))]);
    // reds[8]: eight structures of four bytes.
    assert_eq!(p.shared, [(0, super::Access::Structured(4), 8)]);
}

#[test]
fn a_geometry_shader_emits_onto_its_streams() {
    let shader = Shader::parse(GS_STREAMS).unwrap();
    let mut inv = Invocation::new(&shader);
    inv.inputs[0] = fb([0.5, -0.5, 0.0, 0.0]);
    inv.inputs[1] = fb([1.0, 0.0, 0.0, 1.0]);
    inv.primitive_id = 3;
    execute(&shader, &mut inv, &Fake::default()).unwrap();
    assert_eq!(inv.streams, [0, 0, 0, 1]);
    let centre = inv.emitted[3].as_ref().unwrap();
    assert_eq!(bf(centre[0]), [0.5, -0.5, 3.0, 7.0]);
    // Its output signature tells the streams apart.
    let data = shader.outputs.iter().find(|e| e.name == "DATA").unwrap();
    assert_eq!((data.stream, data.register), (1, 0));
}

#[test]
fn fractional_hull_shaders_declare_their_partitioning() {
    // D3D11TS's point patches: fractional_odd (3) and fractional_even (4),
    // point output (1).
    for (bytes, partitioning) in [(&include_bytes!("testdata/hs_odd.dxbc")[..], 3), (&include_bytes!("testdata/hs_even.dxbc")[..], 4)] {
        let shader = Shader::parse(bytes).unwrap();
        let p = shader.program();
        assert_eq!((p.domain, p.partitioning, p.output_primitive), (3, partitioning, 1));
    }
}

const PS_GATHER: &[u8] = include_bytes!("testdata/ps_gather.dxbc");

#[test]
fn gather_picks_the_channel_offset_and_reference() {
    let shader = Shader::parse(PS_GATHER).unwrap();
    let mut inv = Invocation::new(&shader);
    input(&shader, &mut inv, "TEXCOORD", fb([0.25, 0.75, 0.0, 0.0]));
    // off = (-3, 40): a programmable offset keeps six bits (40 is -24).
    let bindings = Fake { constants: vec![vec![[(-3i32) as u32, 40, 0.5f32.to_bits(), 0]]], ..Fake::default() };
    execute(&shader, &mut inv, &bindings).unwrap();
    let out = |k: usize| bf(inv.outputs[k]);
    // Gather: t0's red.
    assert_eq!(out(0), [0.0, -1.0, 0.0, 0.0]);
    // GatherGreen with an immediate offset, on t1.
    assert_eq!(out(1), [11.0, -1.0, 1.0, -1.0]);
    // GatherAlpha with a register offset (gather4_po).
    assert_eq!(out(2), [3.0, -1.0, -3.0, -24.0]);
    // GatherCmp: red against the reference, with no offset, a register
    // one (gather4_po_c) and an immediate one.
    assert_eq!(out(3), [0.0, 0.5, 0.0, 0.0]);
    assert_eq!(out(4), [0.0, 0.5, -3.0, -24.0]);
    assert_eq!(out(5), [0.0, 0.5, -2.0, 3.0]);
    assert_eq!(bindings.sampled.get(), Some((0, 1)));
}

// ── Programs assembled by hand: doubles and interfaces (vkd3d's HLSL
// compiler does not emit them for shader model 5) ─────────────────────

const TEMP: u32 = 0;
const OUTPUT: u32 = 2;
const XYZW: [u32; 4] = [0, 1, 2, 3];
const XYXY: [u32; 4] = [0, 1, 0, 1];
const ZWZW: [u32; 4] = [2, 3, 2, 3];
const ZWXY: [u32; 4] = [2, 3, 0, 1];

fn swizzle(s: [u32; 4]) -> u32 {
    s[0] | (s[1] << 2) | (s[2] << 4) | (s[3] << 6)
}

/// A register written through a mask (x = 1 .. w = 8).
fn dst(file: u32, reg: u32, mask: u32) -> Vec<u32> {
    vec![2 | (mask << 4) | (file << 12) | (1 << 20), reg]
}

/// A register read through a swizzle.
fn src(file: u32, reg: u32, s: [u32; 4]) -> Vec<u32> {
    vec![2 | (1 << 2) | (swizzle(s) << 4) | (file << 12) | (1 << 20), reg]
}

fn cb0(reg: u32, s: [u32; 4]) -> Vec<u32> {
    vec![2 | (1 << 2) | (swizzle(s) << 4) | (8 << 12) | (2 << 20), 0, reg]
}

fn negate(mut operand: Vec<u32>) -> Vec<u32> {
    operand[0] |= 0x8000_0000;
    operand.insert(1, 0x41);
    operand
}

fn imm32(v: [u32; 4]) -> Vec<u32> {
    vec![IMM4, v[0], v[1], v[2], v[3]]
}

/// l(d(a), d(b)): two doubles.
fn imm64(a: f64, b: f64) -> Vec<u32> {
    let (a, b) = (a.to_bits(), b.to_bits());
    vec![0x5E46, a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]
}

fn ins(opcode: u32, operands: &[Vec<u32>]) -> Vec<u32> {
    let body = operands.concat();
    let mut out = vec![opcode | ((body.len() as u32 + 1) << 24)];
    out.extend(body);
    out
}

fn dregs(v: [f64; 2]) -> [u32; 4] {
    let (a, b) = (v[0].to_bits(), v[1].to_bits());
    [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]
}

fn d(r: [u32; 4]) -> [f64; 2] {
    [f64::from_bits(u64::from(r[0]) | (u64::from(r[1]) << 32)), f64::from_bits(u64::from(r[2]) | (u64::from(r[3]) << 32))]
}

/// Run a hand-assembled pixel program with eight temps; its temps.
fn run_temps(program: &[Vec<u32>], bindings: &Fake) -> Vec<[u32; 4]> {
    let mut tokens = vec![104 | (2 << 24), 8];
    for i in program {
        tokens.extend(i);
    }
    tokens.push(62 | (1 << 24));
    let shader = Shader::parse(&pixel_program(&tokens)).unwrap();
    let mut inv = Invocation::new(&shader);
    execute(&shader, &mut inv, bindings).unwrap();
    inv.temps.clone()
}

const TWO_24: f64 = 16_777_216.0;

#[test]
fn doubles_add_multiply_divide_and_choose() {
    let bindings = Fake { constants: vec![vec![dregs([TWO_24, 1.0]), dregs([3.0, 0.25])]], ..Fake::default() };
    let r = run_temps(
        &[
            // dadd r0.xy, cb0[0].xyxy, cb0[0].zwzw: 2^24 + 1, which a
            // float cannot hold.
            ins(191, &[dst(TEMP, 0, 0x3), cb0(0, XYXY), cb0(0, ZWZW)]),
            // dadd r0.zw, r0.xyxy, -cb0[0].xyxy: the second double from
            // the swizzles' z and w.
            ins(191, &[dst(TEMP, 0, 0xC), src(TEMP, 0, XYXY), negate(cb0(0, XYXY))]),
            // dmul r1, cb0[1], cb0[1].zwxy: both doubles.
            ins(194, &[dst(TEMP, 1, 0xF), cb0(1, XYZW), cb0(1, ZWXY)]),
            // dmax r2.xy, dmin r2.zw.
            ins(192, &[dst(TEMP, 2, 0x3), cb0(1, XYXY), cb0(1, ZWZW)]),
            ins(193, &[dst(TEMP, 2, 0xC), cb0(1, XYXY), cb0(1, ZWZW)]),
            // ddiv r3.xy, drcp r3.zw.
            ins(210, &[dst(TEMP, 3, 0x3), cb0(1, XYXY), cb0(1, ZWZW)]),
            ins(212, &[dst(TEMP, 3, 0xC), cb0(1, ZWZW)]),
            // dfma r4.xy: 3 * 3 + 1; dmov r4.zw, l(d(0.5), d(-2.0)).
            ins(211, &[dst(TEMP, 4, 0x3), cb0(1, XYXY), cb0(1, XYXY), cb0(0, ZWZW)]),
            ins(199, &[dst(TEMP, 4, 0xC), imm64(0.5, -2.0)]),
            // dmovc r5, l(0, 5, 1, 0), cb0[1], cb0[0]: a condition per
            // double, its x and z.
            ins(200, &[dst(TEMP, 5, 0xF), imm32([0, 5, 1, 0]), cb0(1, XYZW), cb0(0, XYZW)]),
        ],
        &bindings,
    );
    assert_eq!(d(r[0]), [TWO_24 + 1.0, 1.0]);
    assert_eq!(d(r[1]), [0.75, 0.75]);
    assert_eq!(d(r[2]), [3.0, 0.25]);
    assert_eq!(d(r[3]), [12.0, 4.0]);
    assert_eq!(d(r[4]), [10.0, -2.0]);
    assert_eq!(d(r[5]), [TWO_24, 0.25]);
}

#[test]
fn doubles_compare_and_convert() {
    let bindings = Fake { constants: vec![vec![dregs([TWO_24 + 1.0, 1.0]), dregs([3.0, 0.25])]], ..Fake::default() };
    let r = run_temps(
        &[
            // dlt r0.xy, cb0[1], cb0[0]: one 32-bit result per double, in
            // the components written, in order.
            ins(197, &[dst(TEMP, 0, 0x3), cb0(1, XYZW), cb0(0, XYZW)]),
            // dge r0.zw, cb0[1], cb0[1].zwxy: 3 >= 0.25, 0.25 >= 3.
            ins(196, &[dst(TEMP, 0, 0xC), cb0(1, XYZW), cb0(1, ZWXY)]),
            // deq r1.x, cb0[0].zwzw, l(d(1.0), d(1.0)); dne r1.y (one
            // double: the first).
            ins(195, &[dst(TEMP, 1, 0x1), cb0(0, ZWZW), imm64(1.0, 1.0)]),
            ins(198, &[dst(TEMP, 1, 0x2), cb0(0, XYXY), cb0(0, XYXY)]),
            // dtof r1.zw, cb0[0]: 2^24 + 1 rounds to 2^24.
            ins(201, &[dst(TEMP, 1, 0xC), cb0(0, XYZW)]),
            // dtoi r2.xy, l(d(-7.9), d(1000.5)); dtou r2.zw, l(d(7.9), d(-1)).
            ins(214, &[dst(TEMP, 2, 0x3), imm64(-7.9, 1000.5)]),
            ins(215, &[dst(TEMP, 2, 0xC), imm64(7.9, -1.0)]),
            // itod r3, l(-5, 9, 0, 0); utod r4.xy, l(0xFFFFFFFF); ftod
            // r4.zw, l(0.1f).
            ins(216, &[dst(TEMP, 3, 0xF), imm32([(-5i32) as u32, 9, 0, 0])]),
            ins(217, &[dst(TEMP, 4, 0x3), imm32([u32::MAX; 4])]),
            ins(202, &[dst(TEMP, 4, 0xC), imm32([0.1f32.to_bits(); 4])]),
            // msad r5.x, l(0x00FF0102), l(0x10F00304), l(5): the bytes'
            // differences where the reference is not 0.
            ins(213, &[dst(TEMP, 5, 0x1), imm32([0x00FF_0102; 4]), imm32([0x10F0_0304; 4]), imm32([5; 4])]),
        ],
        &bindings,
    );
    assert_eq!(r[0], [u32::MAX, u32::MAX, u32::MAX, 0]);
    assert_eq!(r[1], [u32::MAX, 0, 16_777_216f32.to_bits(), 1.0f32.to_bits()]);
    assert_eq!(r[2], [(-7i32) as u32, 1000, 7, 0]);
    assert_eq!(d(r[3]), [-5.0, 9.0]);
    assert_eq!(d(r[4]), [4_294_967_295.0, f64::from(0.1f32)]);
    assert_eq!(r[5][0], 24);
}

#[test]
fn d3d11sm5s_double_program_computes_its_four_results() {
    // scripts/guests/d3d11sm5.c's program, as its tokens, into r1.
    const R3: u32 = 0x0010_0032;
    const RXYXY: u32 = 0x0010_0446;
    let dd = |lo: u32, hi: u32| vec![0x5E46, lo, hi, lo, hi];
    let tokens: Vec<Vec<u32>> = vec![
        [vec![191 | (13 << 24), R3, 0], dd(0, 0x4170_0000), dd(0, 0x3FF0_0000)].concat(),
        [vec![191 | (10 << 24), R3, 0, RXYXY, 0], dd(0, 0xC170_0000)].concat(),
        vec![214 | (5 << 24), 0x0010_0012, 1, RXYXY, 0],
        [vec![210 | (13 << 24), R3, 0], dd(0, 0x401C_0000), dd(0, 0x4000_0000)].concat(),
        [vec![194 | (10 << 24), R3, 0, RXYXY, 0], dd(0, 0x4000_0000)].concat(),
        vec![214 | (5 << 24), 0x0010_0022, 1, RXYXY, 0],
        vec![202 | (5 << 24), R3, 0, 0x4001, 0x3DCC_CCCD],
        [vec![197 | (10 << 24), 0x0010_0042, 1], dd(0x9999_999A, 0x3FB9_9999), vec![RXYXY, 0]].concat(),
        [vec![211 | (18 << 24), R3, 0], dd(0, 0x4008_0000), dd(0, 0x4010_0000), dd(0, 0x4014_0000)].concat(),
        vec![215 | (5 << 24), 0x0010_0082, 1, RXYXY, 0],
    ];
    let r = run_temps(&tokens, &Fake::default());
    assert_eq!(r[1], [1, 7, u32::MAX, 17]);
}

#[test]
fn a_double_immediate_and_a_saturated_result() {
    // dadd_sat r0, l(d(0.25), d(3.0)), l(d(0.5), d(-9.0)): clamped to
    // [0, 1] as doubles.
    let mut add = ins(191, &[dst(TEMP, 0, 0xF), imm64(0.25, 3.0), imm64(0.5, -9.0)]);
    add[0] |= 1 << 13;
    let r = run_temps(&[add], &Fake::default());
    assert_eq!(d(r[0]), [0.75, 0.0]);
}

/// fcall fp0[array][0] in a program with two function bodies: fb0 writes
/// red, fb1 the class instance's constants (cb[this.x][this.y + 1]).
fn interface_program(array: u32, relative: bool) -> Shader {
    let fp = |array_index: Vec<u32>| -> Vec<u32> {
        // fp0[..]: no components, two indices, the second immediate or
        // immediate plus a register.
        let representation = if relative { 3 } else { 0 };
        let mut v = vec![(19 << 12) | (2 << 20) | (representation << 25), 0];
        v.extend(array_index);
        v
    };
    let this = |component: u32| vec![2 | (2 << 2) | (component << 4) | (29 << 12) | (1 << 20), 0];
    let mut cb = vec![2 | (1 << 2) | (swizzle(XYZW) << 4) | (8 << 12) | (2 << 20) | (2 << 22) | (3 << 25)];
    cb.extend(this(0));
    cb.push(1);
    cb.extend(this(1));
    let mut tokens = vec![
        104 | (2 << 24), 1,
        101 | (3 << 24), O0, 0,
        144 | (2 << 24), 0,
        144 | (2 << 24), 1,
        145 | (4 << 24), 0, 1, 0,
        145 | (4 << 24), 1, 1, 1,
        146 | (6 << 24), 0, 1, (array << 16) | 2, 0, 1,
    ];
    // mov r0.x, l(1); fcall fp0[0 (+ r0.x)][0]; ret
    tokens.extend(ins(54, &[dst(TEMP, 0, 0x1), imm32([1; 4])]));
    let index = if relative { [vec![0], src(TEMP, 0, [0; 4])].concat() } else { vec![0] };
    tokens.extend(ins(120, &[vec![0], fp(index)]));
    tokens.push(62 | (1 << 24));
    // label fb0; mov o0, l(1, 0, 0, 1); ret
    tokens.extend(ins(44, &[vec![(17 << 12) | (1 << 20), 0]]));
    tokens.extend(ins(54, &[dst(OUTPUT, 0, 0xF), imm32(fb([1.0, 0.0, 0.0, 1.0]))]));
    tokens.push(62 | (1 << 24));
    // label fb1; mov o0, cb[this[0].x][this[0].y + 1]; ret
    tokens.extend(ins(44, &[vec![(17 << 12) | (1 << 20), 1]]));
    tokens.extend(ins(54, &[dst(OUTPUT, 0, 0xF), cb]));
    tokens.push(62 | (1 << 24));
    Shader::parse(&pixel_program(&tokens)).unwrap()
}

#[test]
fn fcall_runs_the_body_of_the_bound_class() {
    let shader = interface_program(1, false);
    assert_eq!(shader.program.function_tables, vec![vec![0], vec![1]]);
    assert_eq!(shader.program.interfaces[0].tables, vec![0, 1]);
    let run = |interfaces: Vec<(u32, [u32; 4])>| {
        let bindings = Fake {
            constants: vec![vec![], vec![[0; 4], [0; 4], [0; 4], fb([0.0, 0.5, 1.0, 1.0])]],
            interfaces,
            ..Fake::default()
        };
        let mut inv = Invocation::new(&shader);
        execute(&shader, &mut inv, &bindings).unwrap();
        bf(inv.outputs[0])
    };
    // A class whose table is ft0.
    assert_eq!(run(vec![(0, [0; 4])]), [1.0, 0.0, 0.0, 1.0]);
    // ft1, its data in cb1 from register 2: reads cb1[3].
    assert_eq!(run(vec![(1, [1, 2, 0, 0])]), [0.0, 0.5, 1.0, 1.0]);
    // Nothing bound, or a table the interface does not allow: no call.
    assert_eq!(run(vec![]), [0.0; 4]);
    assert_eq!(run(vec![(7, [0; 4])]), [0.0; 4]);
}

#[test]
fn an_interface_array_is_indexed_by_a_register() {
    // fp0[2][1], called as fp0[r0.x + 0] with r0.x = 1: slot 1's class.
    let shader = interface_program(2, true);
    let bindings = Fake { interfaces: vec![(1, [0; 4]), (0, [0; 4])], ..Fake::default() };
    let mut inv = Invocation::new(&shader);
    execute(&shader, &mut inv, &bindings).unwrap();
    assert_eq!(bf(inv.outputs[0]), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn class_types_instances_and_slots_are_read_from_ifce() {
    // Two types, one instance, one slot record of a slot: types 0 and 1
    // use tables 3 and 4.
    let mut ifce = words(&[1, 2, 1, 1, 0, 32, 92, 0x4E47_534F, (16 << 16) | 32, 0]);
    ifce.truncate(32);
    // Types at 32 (12 bytes each), the instance at 56 (16 bytes).
    for (name_at, id) in [(140u32, 0u16), (144, 1)] {
        ifce.extend(name_at.to_le_bytes());
        ifce.extend(id.to_le_bytes());
        ifce.extend([0u8; 6]);
    }
    ifce.extend(148u32.to_le_bytes());
    for v in [1u16, 1, 2, 5, 0xFFFF, 0xFFFF] {
        ifce.extend(v.to_le_bytes());
    }
    assert_eq!(ifce.len(), 72);
    ifce.extend([0u8; 20]);
    // The slot record at 92: span 1, two entries, type IDs at 108, table
    // IDs at 112.
    ifce.extend(words(&[1, 2, 108, 112]));
    ifce.extend([0u8, 0, 1, 0]);
    ifce.extend(words(&[3, 4]));
    ifce.extend([0u8; 20]);
    ifce.truncate(140);
    ifce.extend(b"Red\0Grn\0grn\0");
    let program = words(&[0x40, 3, 0x0100_003E]);
    let shader = Shader::parse(&container(&[(b"IFCE", ifce), (b"SHEX", program)])).unwrap();
    let c = &shader.classes;
    assert_eq!(c.types, vec![("Red".to_string(), 0), ("Grn".to_string(), 1)]);
    assert_eq!(c.instances.len(), 1);
    assert_eq!((c.instances[0].name.as_str(), c.instances[0].type_id, c.instances[0].data), ("grn", 1, [2, 5, 0xFFFF, 0xFFFF]));
    assert_eq!(c.table(0, "Red"), Some(3));
    assert_eq!(c.table(0, "Grn"), Some(4));
    assert_eq!(c.table(1, "Grn"), None);
    assert_eq!(c.table(0, "Blue"), None);
}

// ── Helper programs (#260) ─────────────────────────────────────────────

/// One of the pipeline's WebRender pixel shaders, compiled by OTW's HLSL
/// compiler.
fn webrender(source: &str) -> Shader {
    let defines = [("ANGLE_ENABLE_LOOP_FLATTEN".to_string(), "1".to_string())];
    Shader::parse(&crate::win32::d3dcompiler::compile(source, &defines, "main", "ps_5_0", 0).unwrap()).unwrap()
}

/// A pseudo-random input component from `seed`: mostly small floats,
/// now and then 0, 1 or 2 (WebRender's flags).
fn noise(seed: &mut u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    match *seed % 8 {
        0 => *seed % 3,
        1 => 0,
        _ => (((*seed >> 8) % 2048) as f32 / 64.0 - 8.0).to_bits(),
    }
}

/// The derivative points a neighbour's run records, through the whole
/// program and through its helper: the same, bit for bit, input for
/// input; and the pixel's own run after them gives the same outputs.
fn helper_records_the_same(shader: &Shader, name: &str) {
    let mut seed = 0x1234_5678u32;
    let (mut whole, mut helper) = (Invocation::new(shader), Invocation::new(shader));
    let bits = |v: &[[f32; 4]]| v.iter().map(|v| v.map(f32::to_bits)).collect::<Vec<_>>();
    for round in 0..300 {
        let inputs: Vec<[u32; 4]> = (0..whole.inputs.len()).map(|_| core::array::from_fn(|_| noise(&mut seed))).collect();
        whole.inputs.clone_from(&inputs);
        helper.inputs.clone_from(&inputs);
        whole.record_derivatives();
        helper.record_derivatives();
        let a = execute(shader, &mut whole, &Fake::default());
        let b = super::execute_helper(shader, &mut helper, &Fake::default());
        assert_eq!(a.is_ok(), b.is_ok(), "{name} round {round}");
        let (x, y) = (whole.take_recorded(), helper.take_recorded());
        assert_eq!(bits(&x), bits(&y), "{name} round {round}");
        whole.use_derivatives(x.clone(), x, [1.0, -1.0]);
        helper.use_derivatives(y.clone(), y, [1.0, -1.0]);
        let _ = execute(shader, &mut whole, &Fake::default());
        let _ = execute(shader, &mut helper, &Fake::default());
        assert_eq!(whole.outputs, helper.outputs, "{name} round {round}");
        assert_eq!(whole.discarded, helper.discarded, "{name} round {round}");
    }
}

#[test]
fn a_helper_run_records_what_the_whole_program_does() {
    for (name, bytes) in [("ps_deriv", PS_DERIV), ("ps_mip", PS_MIP), ("ps_texture", PS_TEXTURE), ("ps_flow", PS_FLOW), ("ps_math", PS_MATH)] {
        helper_records_the_same(&Shader::parse(bytes).unwrap(), name);
    }
    let image = webrender(include_str!("../pipeline/testdata/webrender_image_ps.hlsl"));
    let shadow = webrender(include_str!("../pipeline/testdata/webrender_shadow_ps.hlsl"));
    // Loops, a switch, and arrays (x#) written and read by index.
    let gradient = webrender(include_str!("../pipeline/testdata/webrender_gradient_ps.hlsl"));
    for (name, shader) in [("brush_image", &image), ("box_shadow", &shadow), ("gradient", &gradient)] {
        let helper = shader.helper.as_ref().unwrap_or_else(|| panic!("{name} has a helper program"));
        println!("{name}: helper {} of {} instructions", helper.instructions.len(), shader.program.instructions.len());
        assert!(helper.instructions.len() < shader.program.instructions.len(), "{name}");
        helper_records_the_same(shader, name);
    }
}

#[test]
fn a_helper_leaves_what_the_next_run_reads_before_writing_as_a_whole_run_does() {
    // mov o0.y, r1.x reads what the last run left in r1; add r1.x only
    // feeds that, not the derivative, but a helper run must still do it.
    let shader = Shader::parse(&pixel_program(&[
        0x0200_0068, 2, // dcl_temps 2
        0x0500_0036, 0x0010_2022, 0, 0x0010_000A, 1, // mov o0.y, r1.x
        0x0700_0000, 0x0010_0012, 1, 0x0010_100A, 1, 0x0010_101A, 1, // add r1.x, v1.x, v1.y
        0x0500_000B, 0x0010_2012, 0, 0x0010_1006, 1, // deriv_rtx o0.x, v1.xxxx
        0x0100_003E, // ret
    ]))
    .unwrap();
    let helper = shader.helper.as_ref().expect("a helper program");
    let opcodes: Vec<u16> = helper.instructions.iter().map(|i| i.opcode).collect();
    assert_eq!(opcodes, [0, 0x0B, 0x3E], "add, deriv_rtx, ret: not the mov");
    helper_records_the_same(&shader, "leftovers");
}
