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
