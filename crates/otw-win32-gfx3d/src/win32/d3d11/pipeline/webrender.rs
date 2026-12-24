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

/// Compiled as Firefox compiles them (the bench takes other D3DCOMPILE
/// flags from BENCH_FLAGS: 4 skips the compiler's optimizations, #1945).
fn compile(source: &str, target: &str) -> Arc<Shader> {
    let defines = [("ANGLE_ENABLE_LOOP_FLATTEN".to_string(), "1".to_string())];
    let flags = std::env::var("BENCH_FLAGS").ok().and_then(|f| f.parse().ok()).unwrap_or(0);
    let code = crate::win32::d3dcompiler::compile(source, &defines, "main", target, flags).unwrap_or_else(|e| panic!("{target}: {e}"));
    Arc::new(Shader::parse(&code).unwrap())
}

/// The other shapes of WebRender's draws (#1799), written by hand: a
/// solid colour (brush_solid), an image times a clip mask read texel by
/// texel (texelFetch, as WebRender reads its clip mask), and a run of
/// glyphs with subpixel coverage (dual-source blending: the colour, and
/// the coverage per channel as the second source).
const SOLID_PS: &str = r#"
struct PS_INPUT { float4 pos : SV_Position; float4 t0 : TEXCOORD0; float4 t1 : TEXCOORD1; };
float4 main(PS_INPUT i) : SV_Target { return i.t1; }
"#;
const MASKED_PS: &str = r#"
Texture2D<float4> color0 : register(t0);
Texture2D<float4> clip_mask : register(t1);
SamplerState s0 : register(s0);
struct PS_INPUT { float4 pos : SV_Position; float4 t0 : TEXCOORD0; float4 t1 : TEXCOORD1; float4 t3 : TEXCOORD3; float4 t4 : TEXCOORD4; float4 t5 : TEXCOORD5; };
float4 main(PS_INPUT i) : SV_Target {
    float2 uv = clamp(i.t5.xy, i.t3.xy, i.t3.zw);
    float4 c = color0.Sample(s0, uv) * i.t1;
    float m = clip_mask.Load(int3(int2(i.pos.xy) & 63, 0)).r;
    return c * m;
}
"#;
const TEXT_PS: &str = r#"
Texture2D<float4> glyphs : register(t0);
SamplerState s0 : register(s0);
struct PS_INPUT { float4 pos : SV_Position; float4 t0 : TEXCOORD0; float4 t1 : TEXCOORD1; float4 t5 : TEXCOORD5; };
struct PS_OUTPUT { float4 colour : SV_Target0; float4 coverage : SV_Target1; };
PS_OUTPUT main(PS_INPUT i) {
    float4 mask = glyphs.Sample(s0, i.t5.xy);
    PS_OUTPUT o;
    o.colour = i.t1 * mask;
    o.coverage = i.t1.a * mask;
    return o;
}
"#;

/// One of the shaders with its varyings: (flat, slope) per TEXCOORDn
/// (in local pixels of a 512 x 512 picture), and the flags; the target's
/// and the texture's format, whether t1 is a clip mask (an R8 texture),
/// and whether the blend is dual-source (One, InvSrc1Color; otherwise
/// WebRender's premultiplied One, InvSrcAlpha).
struct Case {
    name: &'static str,
    ps: &'static str,
    flat: [[f32; 4]; 14],
    slope: [[f32; 4]; 14],
    flags: [i32; 4],
    format: u32,
    mask: bool,
    dual: bool,
}

fn cases() -> Vec<Case> {
    let z = [0.0; 4];
    let local = [1.0, 1.0, 1.0, 1.0];
    let uv = [1.0 / 512.0; 4];
    let case = |name, ps, flags| Case { name, ps, flat: [z; 14], slope: [z; 14], flags, format: format::R8G8B8A8_UNORM, mask: false, dual: false };
    let mut image = case("brush_image", IMAGE_PS, [1, 0, 0, 1]);
    image.flat[0] = [4.0, 4.0, 500.0, 500.0];
    image.flat[1] = [1.0, 0.8, 0.6, 1.0];
    image.flat[3] = [0.01, 0.01, 0.99, 0.99];
    image.slope[4] = local;
    image.slope[5] = uv;
    let mut shadow = case("box_shadow", SHADOW_PS, [0, 0, 0, 1]);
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
    let mut gradient = case("gradient", GRADIENT_PS, [0, 0, 0, 1]);
    gradient.flat[0] = [4.0, 4.0, 500.0, 500.0];
    gradient.flat[1] = [1.0, 1.0, 1.0, 1.0];
    gradient.flat[3] = int([0, 4, 0, 0]);
    gradient.slope[4] = [1.0, 1.0, 0.0, 0.0];
    gradient.flat[5] = [1.0 / 512.0, 1.0 / 1024.0, 0.0, 0.0];
    gradient.flat[6] = [0.1, 0.4, 0.7, 0.9];
    gradient.flat[7] = [1.0, 0.0, 0.0, 1.0];
    gradient.flat[8] = [0.0, 0.0, 1.0, 1.0];
    gradient.slope[9] = local;
    // Premultiplied colours, a texture coordinate a little past the
    // texture's edge on both sides (clamped by the sampler or the shader).
    let mut solid = case("solid", SOLID_PS, [0; 4]);
    solid.flat[1] = [0.3, 0.45, 0.6, 0.75];
    solid.format = format::B8G8R8A8_UNORM;
    let mut masked = case("masked_image", MASKED_PS, [0; 4]);
    masked.flat[1] = [0.9, 0.9, 0.9, 0.9];
    masked.flat[3] = [0.01, 0.01, 0.99, 0.99];
    masked.flat[5] = [-0.05, -0.05, 0.0, 0.0];
    masked.slope[5] = [1.1 / 512.0, 1.1 / 512.0, 0.0, 0.0];
    masked.format = format::B8G8R8A8_UNORM;
    masked.mask = true;
    let mut text = case("text_subpixel", TEXT_PS, [0; 4]);
    text.flat[1] = [0.1, 0.2, 0.7, 1.0];
    text.slope[5] = [1.0 / 128.0, 1.0 / 128.0, 0.0, 0.0];
    text.format = format::B8G8R8A8_UNORM;
    text.dual = true;
    vec![image, shadow, gradient, solid, masked, text]
}

/// Resources: 1 the quad's vertices, 2 the constants, 3 a 64 x 64
/// texture, 4 the `width` x `height` target, 5 (`Case::mask`) a 64 x 64
/// clip mask.
fn setup(case: &Case, width: u32, height: u32) -> (HashMap<u32, Resource>, Pipeline) {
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
    let mut texture = Texture::new(case.format, 64, 64, 1, 1, 1);
    for (i, texel) in texture.data[0].chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i % 64) as u8, (i / 64) as u8);
        texel.copy_from_slice(&[x * 4, y * 4, (x ^ y) * 4, 255 - x]);
    }
    resources.insert(3, Resource::new_texture(texture, 3));
    resources.insert(4, Resource::new_texture(Texture::new(case.format, width, height, 1, 1, 1), 3));
    let mut mask = Texture::new(format::R8_UNORM, 64, 64, 1, 1, 1);
    for (i, texel) in mask.data[0].iter_mut().enumerate() {
        *texel = (i * 37 % 256) as u8;
    }
    resources.insert(5, Resource::new_texture(mask, 3));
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
        render_targets: [Some(View { resource: 4, format: case.format, dimension: 4, ..View::default() }), None, None, None, None, None, None, None],
        viewports: vec![[0.0, 0.0, width as f32, height as f32, 0.0, 1.0]],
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
    // Subpixel text: One, InvSrc1Color.
    if case.dual {
        pipeline.blend.targets[0].dst_rgb = blend_factor(17);
        pipeline.blend.targets[0].dst_alpha = blend_factor(19);
    }
    pipeline.vertex_buffers[0] = Some(VertexBuffer { resource: 1, stride: 16, offset: 0 });
    pipeline.vs.shader = Some(compile(VS, "vs_5_0"));
    pipeline.vs.constants[0] = Some(ConstantBuffer { resource: 2, first: 0 });
    pipeline.ps.shader = Some(compile(case.ps, "ps_5_0"));
    pipeline.ps.resources = vec![Some(View { resource: 3, format: case.format, dimension: 4, mips: 1, slices: 1, ..View::default() })];
    if case.mask {
        pipeline.ps.resources.push(Some(View { resource: 5, format: format::R8_UNORM, dimension: 4, mips: 1, slices: 1, ..View::default() }));
    }
    pipeline.ps.samplers[0] = Some(Sampler::default());
    (resources, pipeline)
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// Draw `case` into a `width` x `height` target on `threads` processors,
/// a quad at a time (`quads`, #293) or a pixel at a time: the target's
/// hash and how long the draw took.
fn run(case: &Case, size: (u32, u32), threads: usize, quads: bool) -> (u64, core::time::Duration) {
    run_plain(case, size, threads, quads, false)
}

/// `run`, by the plain paths only when `plain` (`fast::plain`).
fn run_plain(case: &Case, (width, height): (u32, u32), threads: usize, quads: bool, plain: bool) -> (u64, core::time::Duration) {
    let (mut resources, mut pipeline) = setup(case, width, height);
    pipeline.ps.plain = plain;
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
/// at a time. The last three as the interpreter drew them before the
/// fast paths of #1799.
const PINNED: [(&str, u64); 6] = [
    ("brush_image", 0xda8c_b120_0cd1_8770),
    ("box_shadow", 0xdcc0_d906_6773_e982),
    ("gradient", 0x81db_f948_2545_cbd9),
    ("solid", 0x2525_22ec_6797_e4a7),
    ("masked_image", 0x1f0e_4019_6a2e_feaf),
    ("text_subpixel", 0x1c1e_1718_58eb_c658),
];

#[test]
fn webrender_shaders_draw_the_same_pixels() {
    let mut wrong = Vec::new();
    for case in cases() {
        let pinned = PINNED.iter().find(|p| p.0 == case.name).unwrap().1;
        for quads in [false, true] {
            let (one, _) = run(&case, (72, 72), 1, quads);
            let (bands, _) = run(&case, (72, 72), 4, quads);
            if one != pinned || bands != pinned {
                wrong.push(format!("{} (quads {quads}): {one:#018x}, in bands {bands:#018x}", case.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_fast_paths_draw_what_the_plain_paths_draw() {
    // #1799: every shader, a pixel or a quad at a time, on one processor
    // and in bands, on an odd-sized target (quads cut at its edges), drawn
    // by the plain paths and by the fast ones: the same bytes.
    let mut wrong = Vec::new();
    for case in cases() {
        for quads in [false, true] {
            for threads in [1, 4] {
                let (plain, _) = run_plain(&case, (75, 41), threads, quads, true);
                let (fast, _) = run_plain(&case, (75, 41), threads, quads, false);
                if plain != fast {
                    wrong.push(format!("{} (quads {quads}, {threads} processors): {fast:#018x}, plain {plain:#018x}", case.name));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_gradient_case_draws_a_gradient() {
    // Not one colour: the pinned hash covers stops, edges and the blend.
    let case = cases().into_iter().find(|c| c.name == "gradient").unwrap();
    let (mut resources, pipeline) = setup(&case, 72, 72);
    draw_on(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0), 1).unwrap();
    let data = &resources[&4].texture().unwrap().data[0];
    let mut colours: Vec<&[u8]> = data.chunks_exact(4).collect();
    colours.sort();
    colours.dedup();
    assert!(colours.len() >= 16, "{} colours", colours.len());
}

/// The nanoseconds this thread has run on a processor (Linux's
/// schedstat), for the bench.
fn on_cpu() -> Option<u64> {
    std::fs::read_to_string("/proc/thread-self/schedstat").ok()?.split_whitespace().next()?.parse().ok()
}

#[test]
#[ignore = "a benchmark: `cargo test --profile profiling webrender_bench -- --ignored --nocapture` (BENCH_CASE=name for one shader)"]
fn webrender_bench() {
    // A whole 1920 x 1080 frame per draw (#1799), the best of three on one
    // processor, then once on all of them.
    let threads = crate::platform::parallel::threads();
    let only = std::env::var("BENCH_CASE").ok();
    // BENCH_RUNS=n: the best of n (a loaded host's time varies by draw);
    // BENCH_SIZE=w,h: another target.
    let runs = std::env::var("BENCH_RUNS").ok().and_then(|n| n.parse().ok()).unwrap_or(3);
    let size = std::env::var("BENCH_SIZE").ok().and_then(|s| s.split_once(',').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
    let (width, height): (u32, u32) = size.unwrap_or((1920, 1080));
    let pixels = f64::from(width * height);
    for case in cases() {
        if only.as_deref().is_some_and(|o| o != case.name) {
            continue;
        }
        let mut best = f64::MAX;
        let mut best_cpu = f64::MAX;
        let mut hash = 0;
        for _ in 0..runs {
            let before = on_cpu();
            let (h, took) = run(&case, (width, height), 1, true);
            if let (Some(a), Some(b)) = (before, on_cpu()) {
                best_cpu = best_cpu.min((b - a) as f64 / pixels);
            }
            hash = h;
            best = best.min(took.as_secs_f64());
        }
        // On a loaded host the time on the processor says more than the
        // time on the clock.
        println!("[bench] {:<14} on the processor {best_cpu:6.1} ns a pixel", case.name);
        let (_, parallel) = run(&case, (width, height), threads, true);
        // The program's shape: its instructions, by opcode.
        let ps = compile(case.ps, "ps_5_0");
        let mut opcodes: Vec<(u16, usize)> = Vec::new();
        for ins in &ps.program().instructions {
            match opcodes.iter_mut().find(|o| o.0 == ins.opcode) {
                Some(o) => o.1 += 1,
                None => opcodes.push((ins.opcode, 1)),
            }
        }
        opcodes.sort_by_key(|o| core::cmp::Reverse(o.1));
        // BENCH_LISTING=1: the program as D3DDisassemble lists it.
        if std::env::var_os("BENCH_LISTING").is_some() {
            let defines = [("ANGLE_ENABLE_LOOP_FLATTEN".to_string(), "1".to_string())];
            let flags = std::env::var("BENCH_FLAGS").ok().and_then(|f| f.parse().ok()).unwrap_or(0);
            let code = crate::win32::d3dcompiler::compile(case.ps, &defines, "main", "ps_5_0", flags).unwrap();
            println!("{}", crate::win32::d3dcompiler::disassemble(&code, 0, None).unwrap_or_default());
        }
        println!(
            "[bench] {:<14} {} instructions, {} planned, quads {}, by opcode {opcodes:?}",
            case.name,
            ps.program().instructions.len(),
            ps.planned_instructions(),
            ps.runs_quads()
        );
        println!(
            "[bench] {:<14} {width}x{height}: one processor {:7.1} ms {:6.1} ns a pixel; {threads} processors {:6.1} ms; hash {hash:#018x}",
            case.name,
            best * 1e3,
            best * 1e9 / pixels,
            parallel.as_secs_f64() * 1e3,
        );
    }
}

/// Heap allocations of an instanced draw of `case` (the same quad
/// `instances` times) into a 16 x 16 target on one processor. (The
/// pixels are not what is counted: each instance fills the target, and on
/// a 72 x 72 one the test spent 4.7 s running the shaders, #937.)
fn allocations(case: &Case, instances: u32) -> u64 {
    allocations_plain(case, instances, false)
}

/// `allocations`, by the plain paths only when `plain`.
fn allocations_plain(case: &Case, instances: u32, plain: bool) -> u64 {
    let (mut resources, mut pipeline) = setup(case, 16, 16);
    pipeline.ps.plain = plain;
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
fn a_plain_draw_leaves_the_next_draw_fast() {
    // #1799: the plain paths' switch was one for the whole process, and
    // the test comparing them with the fast ones turned it while
    // `an_instance_allocates_only_its_six_corners` counted: its 10
    // instances drawn plain (8 allocations a draw fewer: no compacted
    // inputs), its 50 fast, 6.25 an instance (111 for 10, 361 for 50).
    // The switch is now the draw's own: the plain draws count less, and
    // fast draws each after a plain one cost six an instance.
    for case in cases() {
        allocations(&case, 50);
        let least = |instances: u32, plain: bool| (0..3).map(|_| allocations_plain(&case, instances, plain)).min().unwrap();
        let fast = least(10, false);
        let plain = least(10, true);
        assert!(plain < fast, "{}: plain {plain}, fast {fast}", case.name);
        let after_plain = |instances: u32| {
            (0..3)
                .map(|_| {
                    allocations_plain(&case, 50, true);
                    allocations(&case, instances)
                })
                .min()
                .unwrap()
        };
        let (few, many) = (after_plain(10), after_plain(50));
        let per_instance = (many - few) as f64 / 40.0;
        assert!((5.9..=6.1).contains(&per_instance), "{}: {per_instance} allocations an instance ({few} for 10, {many} for 50)", case.name);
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
            let (mut resources, mut pipeline) = setup(&case, 72, 72);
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
