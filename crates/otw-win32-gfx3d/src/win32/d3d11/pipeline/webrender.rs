//! WebRender's pixel shaders, as Firefox's ANGLE hands them to D3DCompile,
//! drawn over a whole target (#260): their output pinned bit for bit, and
//! a benchmark of the pixel stage (`cargo test --profile profiling
//! webrender_bench -- --ignored --nocapture`).

use super::*;

const IMAGE_PS: &str = include_str!("testdata/webrender_image_ps.hlsl");
const SHADOW_PS: &str = include_str!("testdata/webrender_shadow_ps.hlsl");
const GRADIENT_PS: &str = include_str!("testdata/webrender_gradient_ps.hlsl");

/// A vertex shader for any of them: each TEXCOORDn is flat[n] plus
/// slope[n] times the vertex's local position (xyxy); TEXCOORD2 is the
/// flags, as integers.
const VS: &str = r#"
cbuffer Params : register(b0)
{
    float4 flat[14];
    float4 slope[14];
    int4 flags;
};
struct VS_OUTPUT
{
    float4 pos : SV_Position;
    float4 t0 : TEXCOORD0;
    float4 t1 : TEXCOORD1;
    nointerpolation int4 t2 : TEXCOORD2;
    float4 t3 : TEXCOORD3;
    float4 t4 : TEXCOORD4;
    float4 t5 : TEXCOORD5;
    float4 t6 : TEXCOORD6;
    float4 t7 : TEXCOORD7;
    float4 t8 : TEXCOORD8;
    float4 t9 : TEXCOORD9;
    float4 t10 : TEXCOORD10;
    float4 t11 : TEXCOORD11;
    float4 t12 : TEXCOORD12;
    float4 t13 : TEXCOORD13;
};
VS_OUTPUT main(float4 p : POSITION)
{
    VS_OUTPUT o;
    float4 l = float4(p.z, p.w, p.z, p.w);
    o.pos = float4(p.x, p.y, 0.5, 1.0);
    o.t0 = flat[0] + slope[0] * l;
    o.t1 = flat[1] + slope[1] * l;
    o.t2 = flags;
    o.t3 = flat[3] + slope[3] * l;
    o.t4 = flat[4] + slope[4] * l;
    o.t5 = flat[5] + slope[5] * l;
    o.t6 = flat[6] + slope[6] * l;
    o.t7 = flat[7] + slope[7] * l;
    o.t8 = flat[8] + slope[8] * l;
    o.t9 = flat[9] + slope[9] * l;
    o.t10 = flat[10] + slope[10] * l;
    o.t11 = flat[11] + slope[11] * l;
    o.t12 = flat[12] + slope[12] * l;
    o.t13 = flat[13] + slope[13] * l;
    return o;
}
"#;

fn compile(source: &str, target: &str) -> Arc<Shader> {
    let defines = [("ANGLE_ENABLE_LOOP_FLATTEN".to_string(), "1".to_string())];
    let code = crate::win32::d3dcompiler::compile(source, &defines, "main", target, 0).unwrap_or_else(|e| panic!("{target}: {e}"));
    Arc::new(Shader::parse(&code).unwrap())
}

/// One of the shaders with its varyings: (flat, slope) per TEXCOORDn
/// (in local pixels of a 512 x 512 picture), and the flags.
struct Case {
    name: &'static str,
    ps: &'static str,
    flat: [[f32; 4]; 14],
    slope: [[f32; 4]; 14],
    flags: [i32; 4],
}

fn cases() -> Vec<Case> {
    let z = [0.0; 4];
    let local = [1.0, 1.0, 1.0, 1.0];
    let uv = [1.0 / 512.0; 4];
    let mut image = Case { name: "brush_image", ps: IMAGE_PS, flat: [z; 14], slope: [z; 14], flags: [1, 0, 0, 1] };
    image.flat[0] = [4.0, 4.0, 500.0, 500.0];
    image.flat[1] = [1.0, 0.8, 0.6, 1.0];
    image.flat[3] = [0.01, 0.01, 0.99, 0.99];
    image.slope[4] = local;
    image.slope[5] = uv;
    let mut shadow = Case { name: "box_shadow", ps: SHADOW_PS, flat: [z; 14], slope: [z; 14], flags: [0, 0, 0, 1] };
    shadow.flat[0] = [4.0, 4.0, 500.0, 500.0];
    shadow.flat[1] = [0.2, 0.2, 0.2, 0.8];
    shadow.slope[3] = [1.0 / 512.0, 1.0 / 512.0, 1.0, 1.0];
    shadow.flat[4] = [1.0, 1.0, 0.0, 0.0];
    shadow.flat[5] = [0.25, 0.25, 0.75, 0.75];
    shadow.flat[6] = [0.0, 0.0, 1.0, 1.0];
    shadow.flat[7] = [0.0, 0.0, 1.0, 1.0];
    shadow.flat[8] = [40.0, 40.0, 32.0, 32.0];
    shadow.flat[9] = [472.0, 40.0, 32.0, 32.0];
    shadow.flat[10] = [472.0, 472.0, 32.0, 32.0];
    shadow.flat[11] = [40.0, 472.0, 32.0, 32.0];
    shadow.slope[12] = local;
    // A linear gradient (header: kind 0, four stops, clamped, colours from
    // texel 0 of the texture as WebRender's GPU buffer), antialiased edges.
    let int = |v: [i32; 4]| v.map(|i| f32::from_bits(i as u32));
    let mut gradient = Case { name: "gradient", ps: GRADIENT_PS, flat: [z; 14], slope: [z; 14], flags: [0, 0, 0, 1] };
    gradient.flat[0] = [4.0, 4.0, 500.0, 500.0];
    gradient.flat[1] = [1.0, 1.0, 1.0, 1.0];
    gradient.flat[3] = int([0, 4, 0, 0]);
    gradient.slope[4] = [1.0, 1.0, 0.0, 0.0];
    gradient.flat[5] = [1.0 / 512.0, 1.0 / 1024.0, 0.0, 0.0];
    gradient.flat[6] = [0.1, 0.4, 0.7, 0.9];
    gradient.flat[7] = [1.0, 0.0, 0.0, 1.0];
    gradient.flat[8] = [0.0, 0.0, 1.0, 1.0];
    gradient.slope[9] = local;
    vec![image, shadow, gradient]
}

/// Resources: 1 the quad's vertices, 2 the constants, 3 a 64 x 64
/// texture, 4 the `size` x `size` target.
fn setup(case: &Case, size: u32) -> (HashMap<u32, Resource>, Pipeline) {
    let mut resources = HashMap::new();
    let mut vertices = Vec::new();
    // Clip-space corners and the local position (0..512) at each.
    for (x, y) in [(-1.0f32, 1.0f32), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        let local = [(x + 1.0) * 256.0, (1.0 - y) * 256.0];
        for v in [x, y, local[0], local[1]] {
            vertices.extend_from_slice(&v.to_le_bytes());
        }
    }
    resources.insert(1, Resource::new_buffer(vertices, 0, 0));
    let mut constants = Vec::new();
    for v in case.flat.iter().chain(&case.slope) {
        for c in v {
            constants.extend_from_slice(&c.to_le_bytes());
        }
    }
    for c in case.flags {
        constants.extend_from_slice(&c.to_le_bytes());
    }
    resources.insert(2, Resource::new_buffer(constants, 0, 0));
    let mut texture = Texture::new(format::R8G8B8A8_UNORM, 64, 64, 1, 1, 1);
    for (i, texel) in texture.data[0].chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i % 64) as u8, (i / 64) as u8);
        texel.copy_from_slice(&[x * 4, y * 4, (x ^ y) * 4, 255 - x]);
    }
    resources.insert(3, Resource::new_texture(texture, 3));
    resources.insert(4, Resource::new_texture(Texture::new(format::R8G8B8A8_UNORM, size, size, 1, 1, 1), 3));
    resources.insert(6, Resource::new_buffer([0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect(), 0, 0));
    let mut pipeline = Pipeline {
        topology: 4,
        layout: Some(Arc::new(vec![InputElement {
            name: "POSITION".into(),
            index: 0,
            format: format::R32G32B32A32_FLOAT,
            slot: 0,
            offset: 0,
            per_instance: false,
            step_rate: 0,
        }])),
        index_buffer: Some((6, format::R16_UINT, 0)),
        render_targets: [Some(View { resource: 4, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() }), None, None, None, None, None, None, None],
        viewports: vec![[0.0, 0.0, size as f32, size as f32, 0.0, 1.0]],
        rasterizer: RasterizerState { cull: 1, ..RasterizerState::default() },
        blend_factor: [1.0; 4],
        ..Pipeline::default()
    };
    // WebRender's premultiplied alpha: One, InvSrcAlpha.
    pipeline.blend.targets[0] = raster::Blend {
        enabled: true,
        src_rgb: blend_factor(2),
        dst_rgb: blend_factor(6),
        op_rgb: blend_op(1),
        src_alpha: blend_factor(2),
        dst_alpha: blend_factor(6),
        op_alpha: blend_op(1),
        ..pipeline.blend.targets[0]
    };
    pipeline.vertex_buffers[0] = Some(VertexBuffer { resource: 1, stride: 16, offset: 0 });
    pipeline.vs.shader = Some(compile(VS, "vs_5_0"));
    pipeline.vs.constants[0] = Some(ConstantBuffer { resource: 2, first: 0 });
    pipeline.ps.shader = Some(compile(case.ps, "ps_5_0"));
    pipeline.ps.resources = vec![Some(View { resource: 3, format: format::R8G8B8A8_UNORM, dimension: 4, mips: 1, slices: 1, ..View::default() })];
    pipeline.ps.samplers[0] = Some(Sampler::default());
    (resources, pipeline)
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// Draw `case` into a `size` x `size` target on `threads` processors, a
/// quad at a time (`quads`, #293) or a pixel at a time: the target's hash
/// and how long the draw took.
fn run(case: &Case, size: u32, threads: usize, quads: bool) -> (u64, core::time::Duration) {
    let (mut resources, mut pipeline) = setup(case, size);
    if !quads {
        let mut ps = Shader::clone(pipeline.ps.shader.as_deref().unwrap());
        ps.quad = false;
        pipeline.ps.shader = Some(Arc::new(ps));
    }
    // Something under the quad for the blend to read.
    for (i, b) in resources.get_mut(&4).unwrap().texture_mut().unwrap().data[0].iter_mut().enumerate() {
        *b = (i * 7 % 251) as u8;
    }
    let start = std::time::Instant::now();
    draw_on(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0), threads).unwrap();
    let took = start.elapsed();
    (fnv(&resources[&4].texture().unwrap().data[0]), took)
}

/// The targets' hashes as the interpreter drew them before the helper
/// programs and the other changes of #260 (the gradient's: a pixel at a
/// time, before #293): they must not change, a pixel at a time or a quad
/// at a time.
const PINNED: [(&str, u64); 3] =
    [("brush_image", 0xda8c_b120_0cd1_8770), ("box_shadow", 0xdcc0_d906_6773_e982), ("gradient", 0x81db_f948_2545_cbd9)];

#[test]
fn webrender_shaders_draw_the_same_pixels() {
    for case in cases() {
        let pinned = PINNED.iter().find(|p| p.0 == case.name).unwrap().1;
        for quads in [false, true] {
            let (one, _) = run(&case, 72, 1, quads);
            let (bands, _) = run(&case, 72, 4, quads);
            assert_eq!(one, pinned, "{} (quads {quads}): {one:#018x}", case.name);
            assert_eq!(bands, pinned, "{} in bands (quads {quads})", case.name);
        }
    }
}

#[test]
fn the_gradient_case_draws_a_gradient() {
    // Not one colour: the pinned hash covers stops, edges and the blend.
    let case = cases().into_iter().find(|c| c.name == "gradient").unwrap();
    let (mut resources, pipeline) = setup(&case, 72);
    draw_on(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0), 1).unwrap();
    let data = &resources[&4].texture().unwrap().data[0];
    let mut colours: Vec<&[u8]> = data.chunks_exact(4).collect();
    colours.sort();
    colours.dedup();
    assert!(colours.len() >= 16, "{} colours", colours.len());
}

#[test]
#[ignore = "a benchmark: `cargo test --profile profiling webrender_bench -- --ignored --nocapture`"]
fn webrender_bench() {
    let threads = crate::platform::parallel::threads();
    for case in cases() {
        let size = 512;
        let pixels = f64::from(size * size);
        for quads in [false, true] {
            let mut best = f64::MAX;
            let mut hash = 0;
            for _ in 0..3 {
                let (h, took) = run(&case, size, 1, quads);
                hash = h;
                best = best.min(took.as_secs_f64());
            }
            let (_, parallel) = run(&case, size, threads, quads);
            println!(
                "[bench] {} ({}): {size}x{size} one processor {:.1} ms ({:.3} us a pixel), {threads} processors {:.1} ms, hash {hash:#018x}",
                case.name,
                if quads { "quads" } else { "pixels" },
                best * 1e3,
                best * 1e6 / pixels,
                parallel.as_secs_f64() * 1e3,
            );
        }
    }
}

/// Heap allocations of an instanced draw of `case` (the same quad
/// `instances` times) into a 16 x 16 target on one processor. (The
/// pixels are not what is counted: each instance fills the target, and on
/// a 72 x 72 one the test spent 4.7 s running the shaders, #937.)
fn allocations(case: &Case, instances: u32) -> u64 {
    let (mut resources, pipeline) = setup(case, 16);
    crate::kernel::sized::TestHeap::counted(|| draw_on(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, instances, 0), 1).unwrap()).1
}

#[test]
fn an_instance_allocates_only_its_six_corners() {
    // WebRender draws hundreds of instances, a quad each, per call; on
    // the bare-metal kernel each allocation takes the heap's one lock,
    // and a draw's instances and their triangles made millions a second
    // (#390). An instance now costs the copies of its two triangles'
    // corners (the primitives the pixel stage takes) and nothing else:
    // no cache, no invocation, no list of its own, and rasterizing its
    // triangles allocates nothing.
    // (40 instances more, each filling the 16 x 16 target: with 20 and 120
    // of them the test drew 140 for each shader and took 7 s, #937; with
    // 4 and 24 the two or three times a growing list is moved in between
    // were more than the tenth of an allocation allowed.)
    // The test threads are reused, and what an earlier test on this thread
    // left (a band's scratch, #394) decides how much the first draws must
    // grow: a draw of the larger count first leaves the steady state that
    // the two counted draws compare (without it brush_image once counted
    // 6.95 an instance on a loaded h13, 2026-12-19).
    // Another test's draw can take a scratch this one would have reused
    // (they are shared, #394), which only adds allocations: the least of
    // three draws is the draw's own (a 16 x 16 draw once counted 6.225 an
    // instance beside the other tests, #937).
    for case in cases() {
        allocations(&case, 50);
        let least = |instances: u32| (0..3).map(|_| allocations(&case, instances)).min().unwrap();
        let few = least(10);
        let many = least(50);
        let per_instance = (many - few) as f64 / 40.0;
        assert!(per_instance <= 6.1, "{}: {per_instance} allocations an instance ({few} for 10, {many} for 50)", case.name);
    }
}


#[test]
fn a_band_reuses_what_the_band_before_it_worked_in() {
    // #394: each band of a split draw (16 a draw on 4 processors) set up
    // its own invocation, quad registers, quad gatherer, set-up and lists:
    // about 30 heap allocations a band, while Firefox drew, each taking
    // the bare-metal heap's one lock. A band now takes the scratch an
    // earlier band left and allocates nothing. (Other tests' bands share
    // the scratches: the least of a few draws is the band's own.)
    for case in cases() {
        for quads in [false, true] {
            let (mut resources, mut pipeline) = setup(&case, 72);
            if !quads {
                let mut ps = Shader::clone(pipeline.ps.shader.as_deref().unwrap());
                ps.quad = false;
                pipeline.ps.shader = Some(Arc::new(ps));
            }
            let mut least = u64::MAX;
            for _ in 0..4 {
                band_allocations();
                draw_on(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0), 1).unwrap();
                let bands = band_allocations();
                assert_eq!(bands.len(), 1, "{}: one band on one processor", case.name);
                least = least.min(bands[0]);
            }
            assert_eq!(least, 0, "{} (quads {quads}): a band allocated {least} blocks", case.name);
        }
    }
}
