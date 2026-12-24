//! The pipeline with D3D11TRI's shaders (vkd3d-compiled DXBC): vertex
//! fetch through an input layout, constants, texturing, the depth test,
//! blending and indexed drawing, on host resources alone.

use super::*;

const VS: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/tri_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/tri_ps.dxbc");

const W: u32 = 8;
const H: u32 = 8;

fn buffer(bytes: Vec<u8>) -> Resource {
    Resource::new_buffer(bytes, 0, 0)
}

fn texture(t: Texture) -> Resource {
    Resource::new_texture(t, 3)
}

/// A vertex: position, colour, texture coordinates (36 bytes).
fn vertex(out: &mut Vec<u8>, pos: [f32; 3], color: [f32; 4], uv: [f32; 2]) {
    for v in pos.iter().chain(&color).chain(&uv) {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Resources: 1 vertices, 2 constants (offset 0), 3 a white texture, 4
/// the render target, 5 the depth buffer, 6 indices.
fn setup(vertices: Vec<u8>, indices: &[u16]) -> (HashMap<u32, Resource>, Pipeline) {
    let mut resources = HashMap::new();
    resources.insert(1, buffer(vertices));
    resources.insert(2, buffer(vec![0; 16]));
    let mut white = Texture::new(format::R8G8B8A8_UNORM, 1, 1, 1, 1, 1);
    white.data[0] = vec![255; 4];
    resources.insert(3, texture(white));
    resources.insert(4, texture(Texture::new(format::R8G8B8A8_UNORM, W, H, 1, 1, 1)));
    let mut depth = Texture::new(format::D24_UNORM_S8_UINT, W, H, 1, 1, 1);
    for chunk in depth.data[0].chunks_exact_mut(4) {
        format::write_depth(format::D24_UNORM_S8_UINT, 1.0, chunk);
    }
    resources.insert(5, texture(depth));
    resources.insert(6, buffer(indices.iter().flat_map(|i| i.to_le_bytes()).collect()));
    let element = |name: &str, format, offset| InputElement { name: name.into(), index: 0, format, slot: 0, offset, per_instance: false, step_rate: 0 };
    let mut pipeline = Pipeline {
        topology: 4,
        layout: Some(Arc::new(vec![
            element("POSITION", format::R32G32B32_FLOAT, 0),
            element("COLOR", format::R32G32B32A32_FLOAT, 12),
            element("TEXCOORD", format::R32G32_FLOAT, 28),
        ])),
        index_buffer: Some((6, format::R16_UINT, 0)),
        render_targets: [Some(View { resource: 4, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() }), None, None, None, None, None, None, None],
        depth_stencil: Some(View { resource: 5, format: format::D24_UNORM_S8_UINT, dimension: 4, ..View::default() }),
        viewports: vec![[0.0, 0.0, W as f32, H as f32, 0.0, 1.0]],
        blend_factor: [1.0; 4],
        ..Pipeline::default()
    };
    pipeline.vertex_buffers[0] = Some(VertexBuffer { resource: 1, stride: 36, offset: 0 });
    pipeline.vs.shader = Some(Arc::new(Shader::parse(VS).expect("vertex shader")));
    pipeline.vs.constants[0] = Some(ConstantBuffer { resource: 2, first: 0 });
    pipeline.ps.shader = Some(Arc::new(Shader::parse(PS).expect("pixel shader")));
    pipeline.ps.resources = vec![Some(View { resource: 3, format: format::R8G8B8A8_UNORM, dimension: 4, mips: 1, slices: 1, ..View::default() })];
    pipeline.ps.samplers[0] = Some(Sampler { filter: 0, ..Sampler::default() });
    (resources, pipeline)
}

fn pixel(resources: &HashMap<u32, Resource>, x: u32, y: u32) -> [u8; 4] {
    let t = resources[&4].texture().unwrap();
    let at = ((y * W + x) * 4) as usize;
    t.data[0][at..at + 4].try_into().unwrap()
}

/// A quad over the whole target at depth z, in one colour (indices
/// 0 1 2, 0 2 3 from `first`).
fn quad(out: &mut Vec<u8>, z: f32, color: [f32; 4]) {
    for (x, y) in [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        vertex(out, [x, y, z], color, [0.0, 0.0]);
    }
}

#[test]
fn a_triangle_is_shaded_with_its_colours_and_texture() {
    let mut v = Vec::new();
    // Clockwise (front facing), over the top-left half.
    vertex(&mut v, [-1.0, 1.0, 0.5], [1.0, 0.0, 0.0, 1.0], [0.0, 0.0]);
    vertex(&mut v, [1.0, 1.0, 0.5], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0]);
    vertex(&mut v, [-1.0, -1.0, 0.5], [0.0, 0.0, 1.0, 1.0], [0.0, 0.0]);
    let (mut resources, pipeline) = setup(v, &[]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(3, 0, 1, 0)).unwrap();
    let corner = pixel(&resources, 0, 0);
    assert!(corner[0] > 200 && corner[1] < 40 && corner[2] < 40, "{corner:?}");
    let middle = pixel(&resources, 2, 2);
    assert!(middle.iter().take(3).all(|&c| c > 20), "{middle:?}");
    assert_eq!(pixel(&resources, 7, 7), [0; 4], "outside the triangle");
}

#[test]
fn back_faces_are_culled_by_default() {
    let mut v = Vec::new();
    vertex(&mut v, [-1.0, 1.0, 0.5], [1.0; 4], [0.0, 0.0]);
    vertex(&mut v, [-1.0, -1.0, 0.5], [1.0; 4], [0.0, 0.0]);
    vertex(&mut v, [1.0, 1.0, 0.5], [1.0; 4], [0.0, 0.0]);
    let (mut resources, pipeline) = setup(v, &[]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(3, 0, 1, 0)).unwrap();
    assert_eq!(pixel(&resources, 0, 0), [0; 4]);
}

#[test]
fn the_depth_test_keeps_the_nearer_quad() {
    let mut v = Vec::new();
    quad(&mut v, 0.2, [1.0, 0.0, 1.0, 1.0]);
    quad(&mut v, 0.6, [0.0, 1.0, 0.0, 1.0]);
    let (mut resources, pipeline) = setup(v, &[0, 1, 2, 0, 2, 3]);
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0)).unwrap();
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 4, 1, 0)).unwrap();
    assert_eq!(pixel(&resources, 3, 3), [255, 0, 255, 255]);
    let depth = resources[&5].texture().unwrap();
    assert!((format::read_depth(format::D24_UNORM_S8_UINT, &depth.data[0][0..4]) - 0.2).abs() < 1e-6);
}

#[test]
fn blending_mixes_into_the_target() {
    let mut v = Vec::new();
    quad(&mut v, 0.5, [1.0, 0.0, 0.0, 0.5]);
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2, 0, 2, 3]);
    let view = pipeline.render_targets[0].unwrap();
    clear_render_target(&mut resources, &view, [0.0, 0.0, 1.0, 1.0]);
    pipeline.blend.targets[0] = raster::Blend {
        enabled: true,
        src_rgb: raster::Factor::SrcAlpha,
        dst_rgb: raster::Factor::InvSrcAlpha,
        ..raster::Blend::default()
    };
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0)).unwrap();
    let p = pixel(&resources, 4, 4);
    assert!((p[0] as i32 - 128).abs() <= 1 && (p[2] as i32 - 128).abs() <= 1, "{p:?}");
}

/// WebRender's subpixel text on Direct3D 11 (#234): SV_Target0 is the text
/// colour times the glyph's coverage, SV_Target1 the coverage times the
/// colour's alpha, blended (ONE, INV_SRC1_COLOR) into target 0. Black text
/// writes zero to SV_Target0: read as the first output, INV_SRC1_COLOR is
/// 1 and the text vanished into the background.
#[test]
fn dual_source_blending_reads_the_second_output() {
    let source = "struct O { float4 c0 : SV_Target0; float4 c1 : SV_Target1; };\n\
        O main(float4 pos : SV_Position, float4 color : COLOR, float2 uv : TEXCOORD)\n\
        { O o; o.c0 = color * 0.75; o.c1 = float4(0.75, 0.5, 0.25, 1.0) * color.a; return o; }";
    let ps = crate::win32::d3dcompiler::compile(source, &[], "main", "ps_4_0", 0).expect("compiles");
    let mut v = Vec::new();
    quad(&mut v, 0.5, [0.0, 0.0, 0.0, 1.0]);
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2, 0, 2, 3]);
    pipeline.ps.shader = Some(Arc::new(Shader::parse(&ps).expect("pixel shader")));
    // Target 1 is bound too: the second output must not be written to it.
    resources.insert(7, texture(Texture::new(format::R8G8B8A8_UNORM, W, H, 1, 1, 1)));
    pipeline.render_targets[1] = Some(View { resource: 7, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() });
    let view = pipeline.render_targets[0].unwrap();
    clear_render_target(&mut resources, &view, [1.0, 1.0, 1.0, 1.0]);
    pipeline.blend.targets[0] = raster::Blend {
        enabled: true,
        src_rgb: blend_factor(2),
        dst_rgb: blend_factor(17),
        src_alpha: blend_factor(2),
        dst_alpha: blend_factor(19),
        ..raster::Blend::default()
    };
    assert!(pipeline.blend.targets[0].dual_source());
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0)).unwrap();
    // Black text over white, per channel: 0 + 1 * (1 - coverage).
    let p = pixel(&resources, 4, 4);
    assert!((p[0] as i32 - 64).abs() <= 1 && (p[1] as i32 - 128).abs() <= 1 && (p[2] as i32 - 191).abs() <= 1, "{p:?}");
    assert!((p[3] as i32 - 191).abs() <= 1, "alpha: 0.75 + 1 * (1 - 1): {p:?}");
    let other = resources[&7].texture().unwrap();
    assert!(other.data[0].iter().all(|&b| b == 0), "the second output is not a colour for target 1");
}

#[test]
fn blend_factors_name_both_sources() {
    use raster::Factor::*;
    assert_eq!([3, 4, 5, 6].map(blend_factor), [SrcColor, InvSrcColor, SrcAlpha, InvSrcAlpha]);
    assert_eq!([16, 17, 18, 19].map(blend_factor), [Src1Color, InvSrc1Color, Src1Alpha, InvSrc1Alpha]);
    let alpha = raster::Blend { enabled: true, src_rgb: One, dst_rgb: InvSrcAlpha, ..raster::Blend::default() };
    assert!(!alpha.dual_source());
    // Disabled blending reads nothing.
    let off = raster::Blend { enabled: false, dst_rgb: InvSrc1Color, ..raster::Blend::default() };
    assert!(!off.dual_source());
}

#[test]
fn strips_restart_at_a_cut_index() {
    // Two separate quads as strips: top-left and bottom-right corners.
    let mut v = Vec::new();
    for (x0, y0) in [(-1.0f32, 1.0f32), (0.0, 0.0)] {
        for (x, y) in [(x0, y0), (x0 + 1.0, y0), (x0, y0 - 1.0), (x0 + 1.0, y0 - 1.0)] {
            vertex(&mut v, [x, y, 0.5], [1.0; 4], [0.0, 0.0]);
        }
    }
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2, 3, 0xFFFF, 4, 5, 6, 7]);
    pipeline.topology = 5;
    pipeline.rasterizer.cull = 1;
    draw(&mut resources, &pipeline, DrawCall::Indexed(9, 0, 0, 1, 0)).unwrap();
    assert_eq!(pixel(&resources, 1, 1), [255; 4]);
    assert_eq!(pixel(&resources, 6, 6), [255; 4]);
    // Nothing joins them across the cut.
    assert_eq!(pixel(&resources, 6, 1), [0; 4]);
    assert_eq!(pixel(&resources, 1, 6), [0; 4]);
}

// ── Mip selection, block-compressed textures, the geometry stage ────────

const VS_POINT: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/vs_point.dxbc");
const GS_QUAD: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/gs_quad.dxbc");
const PS_MIP: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/ps_mip.dxbc");
const PS_DERIV: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/ps_deriv.dxbc");

fn sampler(filter: u32) -> Sampler {
    Sampler { filter, min_lod: 0.0, max_lod: f32::MAX, ..Sampler::default() }
}

#[test]
fn the_level_of_detail_is_the_log_of_the_footprint_in_texels() {
    // A 64x32 texture, one texel per pixel across, two down: lod 1.
    let lod = implicit_lod(4, [1.0 / 64.0, 0.0, 0.0, 0.0], [0.0, 2.0 / 32.0, 0.0, 0.0], (64, 32, 1), [0.0; 4]);
    assert!((lod - 1.0).abs() < 1e-5, "{lod}");
    // Magnified: half a texel per pixel.
    let lod = implicit_lod(4, [0.5 / 64.0, 0.0, 0.0, 0.0], [0.0, 0.5 / 32.0, 0.0, 0.0], (64, 32, 1), [0.0; 4]);
    assert!((lod + 1.0).abs() < 1e-5, "{lod}");
    // A diagonal footprint counts its length.
    let lod = implicit_lod(4, [4.0 / 64.0, 4.0 / 32.0, 0.0, 0.0], [0.0; 4], (64, 32, 1), [0.0; 4]);
    assert!((lod - (32f32.sqrt()).log2()).abs() < 1e-5, "{lod}");
    // 1D textures: u alone.
    let lod = implicit_lod(2, [8.0 / 64.0, 100.0, 0.0, 0.0], [0.0; 4], (64, 1, 1), [0.0; 4]);
    assert!((lod - 3.0).abs() < 1e-5, "{lod}");
    // No derivatives (a pixel alone, or the vertex stage): the top level.
    assert_eq!(implicit_lod(4, [0.0; 4], [0.0; 4], (64, 64, 1), [0.0; 4]), f32::NEG_INFINITY);
    assert_eq!(mip_levels(&sampler(0x15), f32::NEG_INFINITY, 7), (0, 0, 0.0, true));
}

#[test]
fn mip_levels_follow_the_samplers_filter_and_range() {
    // MIN_MAG_MIP_POINT: the nearest level.
    assert_eq!(mip_levels(&sampler(0), 1.4, 7), (1, 1, 0.0, false));
    assert_eq!(mip_levels(&sampler(0), 1.6, 7), (2, 2, 0.0, false));
    // MIN_MAG_MIP_LINEAR: two levels, weighted.
    let (a, b, w, linear) = mip_levels(&sampler(0x15), 2.25, 7);
    assert_eq!((a, b, linear), (2, 3, true));
    assert!((w - 0.25).abs() < 1e-6);
    // Clamped to the view's levels and the sampler's range.
    assert_eq!(mip_levels(&sampler(0), 9.0, 4), (3, 3, 0.0, false));
    assert_eq!(mip_levels(&Sampler { max_lod: 1.0, ..sampler(0) }, 5.0, 7), (1, 1, 0.0, false));
    assert_eq!(mip_levels(&Sampler { min_lod: 2.0, ..sampler(0) }, 0.0, 7), (2, 2, 0.0, false));
    // MIN_POINT_MAG_LINEAR_MIP_POINT (0x4): linear only when magnified.
    assert!(mip_levels(&sampler(0x4), -1.0, 7).3);
    assert!(!mip_levels(&sampler(0x4), 1.0, 7).3);
    // MIN_LINEAR_MAG_MIP_POINT (0x10): linear only when minified.
    assert!(!mip_levels(&sampler(0x10), -1.0, 7).3);
    assert!(mip_levels(&sampler(0x10), 1.0, 7).3);
    // Anisotropic: linear, between levels.
    assert_eq!(mip_levels(&sampler(0x55), 1.5, 7), (1, 2, 0.5, true));
}

#[test]
fn a_draws_indices_are_no_more_than_it_can_have() {
    // #351: Draw(0xFFFFFFFF) collected 16 GiB of vertex numbers, and
    // DrawIndexed as many indices past a 3-index buffer.
    let (resources, pipeline) = setup(vec![0; 36 * 3], &[0, 1, 2]);
    assert_eq!(indices(&resources, &pipeline, DrawCall::Vertices(3, 5, 1, 0)), [5, 6, 7]);
    assert_eq!(indices(&resources, &pipeline, DrawCall::Vertices(u32::MAX, 0, 1, 0)).len(), DRAW_LARGEST as usize);
    assert_eq!(indices(&resources, &pipeline, DrawCall::Indexed(3, 0, 1, 1, 0)), [1, 2, 3]);
    assert_eq!(indices(&resources, &pipeline, DrawCall::Indexed(u32::MAX, 1, 0, 1, 0)), [1, 2]);
    assert!(indices(&resources, &pipeline, DrawCall::Indexed(u32::MAX, u32::MAX, 0, 1, 0)).is_empty());
}

#[test]
fn a_textures_bytes_are_counted_before_it_is_made() {
    // #351: CreateTexture2D's 16384 x 16384 x 2048 slices, every level
    // made at once, were terabytes; it is counted first, in u64.
    assert_eq!(Texture::bytes_of(format::R8G8B8A8_UNORM, 4, 4, 1, 1, 0), (16 + 4 + 1) * 4);
    assert_eq!(Texture::bytes_of(bc::BC1_UNORM, 10, 6, 1, 1, 0), Texture::new(bc::BC1_UNORM, 10, 6, 1, 1, 0).data.iter().map(|l| l.len() as u64).sum::<u64>());
    assert!(Texture::bytes_of(format::R8G8B8A8_UNORM, 16384, 16384, 1, 2048, 1) > TEXTURE_LARGEST);
    assert!(Texture::bytes_of(format::R8G8B8A8_UNORM, 2048, 2048, 2048, 1, 1) > TEXTURE_LARGEST);
    assert!(Texture::bytes_of(format::R8G8B8A8_UNORM, 4096, 4096, 1, 1, 0) <= TEXTURE_LARGEST);
}

#[test]
fn block_compressed_textures_are_stored_in_blocks() {
    let t = Texture::new(bc::BC1_UNORM, 10, 6, 1, 1, 0);
    assert_eq!(t.mips, 4);
    assert_eq!(t.element_size(), 8);
    assert_eq!(t.mip_elements(0), (3, 2, 1));
    assert_eq!(t.mip_elements(1), (2, 1, 1));
    assert_eq!(t.mip_elements(3), (1, 1, 1));
    assert_eq!(t.row_pitch(0), 24);
    assert_eq!(t.data[0].len(), 48);
    assert_eq!(t.offset(0, 1, 1, 0), 32);
    let t = Texture::new(bc::BC7_UNORM, 16, 16, 1, 1, 1);
    assert_eq!((t.element_size(), t.data[0].len()), (16, 256));
}

/// A BC1 block of one RGB565 colour.
fn bc1(colour: u16) -> [u8; 8] {
    let c = colour.to_le_bytes();
    [c[0], c[1], c[0], c[1], 0, 0, 0, 0]
}

const RED: u16 = 0xF800;
const GREEN: u16 = 0x07E0;
const BLUE: u16 = 0x001F;
const YELLOW: u16 = 0xFFE0;

/// Resources and a pipeline drawing points as quads (VS_POINT, GS_QUAD)
/// with PS_MIP into a `size` x `size` target (resource 4), sampling a
/// 16x16 BC1 texture (resource 3) whose levels are red, green, blue,
/// yellow and white.
fn gs_setup(size: u32, points: &[[f32; 4]]) -> (HashMap<u32, Resource>, Pipeline) {
    let mut resources = HashMap::new();
    resources.insert(1, buffer(points.iter().flatten().flat_map(|v| v.to_le_bytes()).collect()));
    let mut t = Texture::new(bc::BC1_UNORM, 16, 16, 1, 1, 0);
    for (mip, colour) in [RED, GREEN, BLUE, YELLOW, 0xFFFF].iter().enumerate() {
        let blocks = t.data[mip].len() / 8;
        t.data[mip] = bc1(*colour).repeat(blocks);
    }
    resources.insert(3, texture(t));
    resources.insert(4, texture(Texture::new(format::R8G8B8A8_UNORM, size, size, 1, 1, 1)));
    let element = |name: &str, offset| InputElement { name: name.into(), index: 0, format: format::R32G32_FLOAT, slot: 0, offset, per_instance: false, step_rate: 0 };
    let mut pipeline = Pipeline {
        topology: 1,
        layout: Some(Arc::new(vec![element("POSITION", 0), element("SIZE", 8)])),
        render_targets: [Some(View { resource: 4, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() }), None, None, None, None, None, None, None],
        viewports: vec![[0.0, 0.0, size as f32, size as f32, 0.0, 1.0]],
        blend_factor: [1.0; 4],
        ..Pipeline::default()
    };
    pipeline.rasterizer.cull = 1;
    pipeline.vertex_buffers[0] = Some(VertexBuffer { resource: 1, stride: 16, offset: 0 });
    pipeline.vs.shader = Some(Arc::new(Shader::parse(VS_POINT).unwrap()));
    pipeline.gs.shader = Some(Arc::new(Shader::parse(GS_QUAD).unwrap()));
    pipeline.ps.shader = Some(Arc::new(Shader::parse(PS_MIP).unwrap()));
    pipeline.ps.resources = vec![Some(View { resource: 3, format: bc::BC1_UNORM, dimension: 4, mips: u32::MAX, slices: 1, ..View::default() })];
    pipeline.ps.samplers[0] = Some(sampler(0));
    (resources, pipeline)
}

fn pixel_of(resources: &HashMap<u32, Resource>, size: u32, x: u32, y: u32) -> [u8; 4] {
    let t = resources[&4].texture().unwrap();
    let at = ((y * size + x) * 4) as usize;
    t.data[0][at..at + 4].try_into().unwrap()
}

/// A point at pixel (x, y) of a `size` target, `side` pixels square.
fn point(size: u32, x: f32, y: f32, side: f32) -> [f32; 4] {
    let s = size as f32;
    [x / s * 2.0 - 1.0, 1.0 - y / s * 2.0, side / s, side / s]
}

#[test]
fn a_geometry_shader_draws_points_as_quads() {
    let (mut resources, pipeline) = gs_setup(32, &[point(32, 8.0, 8.0, 16.0)]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    // The quad covers pixels 0..16 both ways, nothing else.
    assert_ne!(pixel_of(&resources, 32, 0, 0), [0; 4]);
    assert_ne!(pixel_of(&resources, 32, 15, 15), [0; 4]);
    assert_eq!(pixel_of(&resources, 32, 16, 8), [0; 4]);
    assert_eq!(pixel_of(&resources, 32, 8, 16), [0; 4]);
    // Without the geometry shader a point list of these vertices draws
    // nothing visible of the sort (no position).
    let mut no_gs = pipeline.clone();
    no_gs.gs.shader = None;
    let (mut fresh, _) = gs_setup(32, &[point(32, 8.0, 8.0, 16.0)]);
    draw(&mut fresh, &no_gs, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    assert_eq!(pixel_of(&fresh, 32, 8, 8), [0; 4]);
}

#[test]
fn the_quads_size_on_screen_picks_the_texture_level() {
    // 16 texels across a quad of 16, 8, 4 and 2 pixels: levels 0 to 3.
    let points = [point(64, 8.0, 8.0, 16.0), point(64, 24.0, 4.0, 8.0), point(64, 34.0, 2.0, 4.0), point(64, 41.0, 1.0, 2.0)];
    let (mut resources, pipeline) = gs_setup(64, &points);
    draw(&mut resources, &pipeline, DrawCall::Vertices(4, 0, 1, 0)).unwrap();
    assert_eq!(pixel_of(&resources, 64, 8, 8), [255, 0, 0, 255], "level 0: red");
    assert_eq!(pixel_of(&resources, 64, 24, 4), [0, 255, 0, 255], "level 1: green");
    assert_eq!(pixel_of(&resources, 64, 34, 2), [0, 0, 255, 255], "level 2: blue");
    assert_eq!(pixel_of(&resources, 64, 41, 1), [255, 255, 0, 255], "level 3: yellow");
    // Every pixel of a quad has the same level (its quads' derivatives
    // agree), edges included.
    for (x, y) in [(0, 0), (15, 0), (0, 15), (15, 15)] {
        assert_eq!(pixel_of(&resources, 64, x, y), [255, 0, 0, 255], "({x}, {y})");
    }
    for (x, y) in [(20, 0), (27, 7)] {
        assert_eq!(pixel_of(&resources, 64, x, y), [0, 255, 0, 255], "({x}, {y})");
    }
}

#[test]
fn a_trilinear_sampler_blends_two_levels() {
    // A quad of 11 pixels: lod log2(16/11) = 0.54, between red and green.
    let (mut resources, mut pipeline) = gs_setup(32, &[point(32, 5.5, 5.5, 11.0)]);
    pipeline.ps.samplers[0] = Some(sampler(0x1)); // MIN_MAG_POINT_MIP_LINEAR
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    let p = pixel_of(&resources, 32, 5, 5);
    let weight = (16.0f32 / 11.0).log2();
    assert!((i32::from(p[1]) - (weight * 255.0).round() as i32).abs() <= 2, "{p:?}");
    assert!((i32::from(p[0]) - ((1.0 - weight) * 255.0).round() as i32).abs() <= 2, "{p:?}");
}

#[test]
fn derivatives_in_a_pixel_shader_are_the_change_per_pixel() {
    // PS_DERIV on a quad 16 pixels wide with uv 0..1: ddx(u) = 1/16 at
    // every pixel, ddy(v) = 1/16, ddx(u * u) = 2u/16 roughly.
    let (mut resources, mut pipeline) = gs_setup(32, &[point(32, 8.0, 8.0, 16.0)]);
    resources.insert(4, texture(Texture::new(format::R32G32B32A32_FLOAT, 32, 32, 1, 1, 1)));
    pipeline.render_targets[0] = Some(View { resource: 4, format: format::R32G32B32A32_FLOAT, dimension: 4, ..View::default() });
    pipeline.ps.shader = Some(Arc::new(Shader::parse(PS_DERIV).unwrap()));
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    let t = resources[&4].texture().unwrap();
    let at = |x: usize, y: usize| -> [f32; 4] { format::read_f32(format::R32G32B32A32_FLOAT, &t.data[0][(y * 32 + x) * 16..(y * 32 + x) * 16 + 16]) };
    for (x, y) in [(0, 0), (5, 9), (14, 3), (15, 15)] {
        let d = at(x, y);
        assert!((d[0] - 1.0 / 16.0).abs() < 1e-4, "ddx(u) at ({x}, {y}): {d:?}");
        assert!((d[1] - 1.0 / 16.0).abs() < 1e-4, "ddy(v) at ({x}, {y}): {d:?}");
        assert!(d[3].abs() < 1e-4, "ddy(u) at ({x}, {y}): {d:?}");
    }
    // ddx(u * u) between the quad's two columns: u = (x0 + 0.5)/16 and
    // (x0 + 1.5)/16.
    let d = at(6, 2);
    let (u0, u1) = (6.5f32 / 16.0, 7.5f32 / 16.0);
    assert!((d[2] - (u1 * u1 - u0 * u0)).abs() < 1e-4, "{d:?}");
}

/// PS_DERIV over a triangle with uneven corners and coordinates into a
/// 32 x 32 float target, a quad at a time or a pixel at a time: each
/// pixel's (ddx(u), ddy(v), ddx(u * u), ddy(u)), None where nothing was
/// drawn.
fn uneven_derivatives(quads: bool) -> Vec<Option<[f32; 4]>> {
    let mut v = Vec::new();
    vertex(&mut v, [-0.93, 0.87, 0.5], [1.0; 4], [0.13, 0.71]);
    vertex(&mut v, [0.81, 0.97, 0.5], [1.0; 4], [0.97, 0.29]);
    vertex(&mut v, [0.07, -0.91, 0.5], [1.0; 4], [0.41, 0.03]);
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2]);
    let mut target = Texture::new(format::R32G32B32A32_FLOAT, 32, 32, 1, 1, 1);
    for chunk in target.data[0].chunks_exact_mut(4) {
        chunk.copy_from_slice(&f32::NAN.to_le_bytes());
    }
    resources.insert(4, texture(target));
    pipeline.render_targets[0] = Some(View { resource: 4, format: format::R32G32B32A32_FLOAT, dimension: 4, ..View::default() });
    pipeline.depth_stencil = None;
    pipeline.viewports = vec![[0.0, 0.0, 32.0, 32.0, 0.0, 1.0]];
    pipeline.rasterizer.cull = 1;
    let mut ps = Shader::parse(PS_DERIV).unwrap();
    assert!(ps.runs_quads());
    ps.quad = quads;
    pipeline.ps.shader = Some(Arc::new(ps));
    draw(&mut resources, &pipeline, DrawCall::Indexed(3, 0, 0, 1, 0)).unwrap();
    let t = resources[&4].texture().unwrap();
    (0..32 * 32)
        .map(|i| {
            let d = format::read_f32(format::R32G32B32A32_FLOAT, &t.data[0][i * 16..i * 16 + 16]);
            (!d[0].is_nan()).then_some(d)
        })
        .collect()
}

#[test]
fn a_quads_two_pixels_in_a_row_share_their_x_derivative_and_in_a_column_their_y_one() {
    // D3D11's fine derivatives: one difference per row of a quad, one per
    // column. A pixel at a time, a pixel took its own (rasterized) value
    // less its neighbour's from the triangle's plane: the two pixels of a
    // row could differ in their last bits.
    let quads = uneven_derivatives(true);
    let pixels = uneven_derivatives(false);
    let (mut pairs, mut differed) = (0, 0);
    for y in 0..32 {
        for x in (0..32).step_by(2) {
            let (Some(a), Some(b)) = (quads[y * 32 + x], quads[y * 32 + x + 1]) else { continue };
            pairs += 1;
            assert_eq!(a[0].to_bits(), b[0].to_bits(), "ddx(u) at ({x}, {y})");
            assert_eq!(a[2].to_bits(), b[2].to_bits(), "ddx(u * u) at ({x}, {y})");
            if let (Some(c), Some(d)) = (pixels[y * 32 + x], pixels[y * 32 + x + 1]) {
                differed += usize::from(c[0].to_bits() != d[0].to_bits() || c[2].to_bits() != d[2].to_bits());
                // With the plane's corners snapped as the rasterizer's
                // are, in their last bits only (before: by the snap, 1e-4
                // of a value whose change a pixel is 0.03).
                assert!((c[0] - d[0]).abs() < 1e-6 && (c[2] - d[2]).abs() < 1e-6, "a pixel at a time at ({x}, {y}): {c:?} {d:?}");
            }
        }
    }
    for y in (0..32).step_by(2) {
        for x in 0..32 {
            let (Some(a), Some(b)) = (quads[y * 32 + x], quads[(y + 1) * 32 + x]) else { continue };
            assert_eq!(a[1].to_bits(), b[1].to_bits(), "ddy(v) at ({x}, {y})");
            assert_eq!(a[3].to_bits(), b[3].to_bits(), "ddy(u) at ({x}, {y})");
        }
    }
    println!("{pairs} pairs in a row; a pixel at a time, {differed} of them differed");
    assert!(pairs > 100);
    // Both ways, the derivatives are the change a pixel.
    for (q, p) in quads.iter().zip(&pixels) {
        if let (Some(q), Some(p)) = (q, p) {
            for c in 0..4 {
                assert!((q[c] - p[c]).abs() < 1e-6, "{q:?} {p:?}");
            }
        }
    }
}

/// `shader`'s DXBC container with its program replaced by `program` (a
/// pixel shader's tokens after the version and length): the signatures
/// stay.
fn with_program(shader: &[u8], program: &[u32]) -> Vec<u8> {
    let u32_at = |at: usize| u32::from_le_bytes(shader[at..at + 4].try_into().unwrap()) as usize;
    let mut chunks: Vec<([u8; 4], Vec<u8>)> = (0..u32_at(28))
        .map(|i| {
            let at = u32_at(32 + 4 * i);
            (shader[at..at + 4].try_into().unwrap(), shader[at + 8..at + 8 + u32_at(at + 4)].to_vec())
        })
        .filter(|(tag, _)| tag != b"SHDR" && tag != b"SHEX")
        .collect();
    let tokens = [&[0x50, program.len() as u32 + 2][..], program].concat();
    chunks.push((*b"SHEX", tokens.iter().flat_map(|t| t.to_le_bytes()).collect()));
    let header = 32 + 4 * chunks.len();
    let total = header + chunks.iter().map(|c| 8 + c.1.len()).sum::<usize>();
    let mut out = b"DXBC".to_vec();
    out.extend([0u8; 16]);
    for v in [1, total as u32, chunks.len() as u32] {
        out.extend(v.to_le_bytes());
    }
    let mut at = header;
    for c in &chunks {
        out.extend((at as u32).to_le_bytes());
        at += 8 + c.1.len();
    }
    for (tag, data) in &chunks {
        out.extend(tag);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
    }
    out
}

/// The uneven triangle into a 32 x 32 float target with a pixel shader
/// that takes ddx(u) and counts its runs with an atomic add on a raw UAV
/// (u1): the pixels drawn and the count.
fn counted_pixels(quads: bool) -> (usize, u32) {
    let mut v = Vec::new();
    vertex(&mut v, [-0.93, 0.87, 0.5], [1.0; 4], [0.13, 0.71]);
    vertex(&mut v, [0.81, 0.97, 0.5], [1.0; 4], [0.97, 0.29]);
    vertex(&mut v, [0.07, -0.91, 0.5], [1.0; 4], [0.41, 0.03]);
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2]);
    let mut target = Texture::new(format::R32G32B32A32_FLOAT, 32, 32, 1, 1, 1);
    for chunk in target.data[0].chunks_exact_mut(4) {
        chunk.copy_from_slice(&f32::NAN.to_le_bytes());
    }
    resources.insert(4, texture(target));
    resources.insert(7, buffer(vec![0; 4]));
    pipeline.render_targets[0] = Some(View { resource: 4, format: format::R32G32B32A32_FLOAT, dimension: 4, ..View::default() });
    pipeline.depth_stencil = None;
    pipeline.viewports = vec![[0.0, 0.0, 32.0, 32.0, 0.0, 1.0]];
    pipeline.rasterizer.cull = 1;
    pipeline.ps_uavs = vec![None, Some(View { resource: 7, dimension: 1, elements: 1, flags: 1, ..View::default() })];
    let program = with_program(
        PS_DERIV,
        &[
            0x0300_0062 | 2 << 11, 0x0010_1032, 1, // dcl_input_ps linear v1.xy
            0x0300_0065, 0x0010_20F2, 0, // dcl_output o0.xyzw
            0x0200_0068, 1, // dcl_temps 1
            0x0500_000B, 0x0010_0012, 0, 0x0010_100A, 1, // deriv_rtx r0.x, v1.x
            0x0700_00AD, 0x0011_E0F2, 1, 0x0000_4001, 0, 0x0000_4001, 1, // atomic_iadd u1, l(0), l(1)
            0x0500_0036, 0x0010_20F2, 0, 0x0010_0006, 0, // mov o0, r0.xxxx
            0x0100_003E,
        ],
    );
    let mut ps = Shader::parse(&program).unwrap();
    assert!(ps.runs_quads() && ps.uses_derivatives());
    ps.quad = quads;
    pipeline.ps.shader = Some(Arc::new(ps));
    draw(&mut resources, &pipeline, DrawCall::Indexed(3, 0, 0, 1, 0)).unwrap();
    let t = resources[&4].texture().unwrap();
    let drawn = (0..32 * 32).filter(|i| !format::read_f32(format::R32G32B32A32_FLOAT, &t.data[0][i * 16..i * 16 + 16])[0].is_nan()).count();
    (drawn, words(&resources, 7)[0])
}

#[test]
fn a_pixel_shader_with_derivatives_counts_each_pixel_once_in_a_uav() {
    // Helpers write no UAV (#322): before, every pixel's neighbours ran
    // the whole program for its derivatives, and the count came out
    // three times the pixels.
    for quads in [true, false] {
        let (drawn, count) = counted_pixels(quads);
        assert!(drawn > 100, "{drawn}");
        assert_eq!(count as usize, drawn, "quads: {quads}");
    }
}

/// Two 32 x 32 squares, the front one (z 0.2) drawn before the back one
/// (z 0.8), depth LESS, with a pixel shader that counts its runs with an
/// atomic add on a raw UAV it declares (u1); `flags` is its
/// dcl_globalFlags token's (bit 13 forceEarlyDepthStencil), `discard`
/// whether it may discard. The count, and the pixels whose depth is not
/// the front square's.
fn counted_behind(flags: Option<u32>, discard: bool, quads: bool) -> (u32, usize) {
    let mut v = Vec::new();
    for (z, red) in [(0.2, 1.0), (0.8, 0.0)] {
        for (x, y) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)] {
            vertex(&mut v, [x, y, z], [red, 1.0, 0.0, 1.0], [0.0, 0.0]);
        }
    }
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]);
    resources.insert(4, texture(Texture::new(format::R32G32B32A32_FLOAT, 32, 32, 1, 1, 1)));
    let mut depth = Texture::new(format::D32_FLOAT, 32, 32, 1, 1, 1);
    for chunk in depth.data[0].chunks_exact_mut(4) {
        format::write_depth(format::D32_FLOAT, 1.0, chunk);
    }
    resources.insert(5, texture(depth));
    resources.insert(7, buffer(vec![0; 4]));
    pipeline.render_targets[0] = Some(View { resource: 4, format: format::R32G32B32A32_FLOAT, dimension: 4, ..View::default() });
    pipeline.depth_stencil = Some(View { resource: 5, format: format::D32_FLOAT, dimension: 4, ..View::default() });
    pipeline.depth_state.depth = true;
    pipeline.depth_state.depth_write = true;
    pipeline.depth_state.depth_func = 2; // LESS
    pipeline.viewports = vec![[0.0, 0.0, 32.0, 32.0, 0.0, 1.0]];
    pipeline.rasterizer.cull = 1;
    pipeline.ps_uavs = vec![None, Some(View { resource: 7, dimension: 1, elements: 1, flags: 1, ..View::default() })];
    let mut tokens = Vec::new();
    if let Some(flags) = flags {
        tokens.extend([0x0100_006A | flags]); // dcl_globalFlags
    }
    tokens.extend([
        0x0300_009D, 0x0011_E000, 1, // dcl_uav_raw u1
        0x0300_0062 | 2 << 11, 0x0010_1032, 1, // dcl_input_ps linear v1.xy
        0x0300_0065, 0x0010_20F2, 0, // dcl_output o0.xyzw
        0x0700_00AD, 0x0011_E0F2, 1, 0x0000_4001, 0, 0x0000_4001, 1, // atomic_iadd u1, l(0), l(1)
    ]);
    if discard {
        // discard_nz l(0): never taken, but the program may discard.
        tokens.extend([0x0300_000D | 1 << 18, 0x0000_4001, 0]);
    }
    // mov o0, l(0.25, 0.25, 0.25, 0.25); ret
    tokens.extend([0x0800_0036, 0x0010_20F2, 0, 0x0000_4002, 0x3E80_0000, 0x3E80_0000, 0x3E80_0000, 0x3E80_0000, 0x0100_003E]);
    let mut ps = Shader::parse(&with_program(PS_DERIV, &tokens)).unwrap();
    assert!(ps.has_uavs());
    assert_eq!(ps.forces_early_depth(), flags.is_some_and(|f| f & 1 << 13 != 0));
    assert_eq!(ps.uses_discard(), discard);
    ps.quad = quads;
    pipeline.ps.shader = Some(Arc::new(ps));
    draw(&mut resources, &pipeline, DrawCall::Indexed(12, 0, 0, 1, 0)).unwrap();
    let d = &resources[&5].texture().unwrap().data[0];
    let behind = (0..32 * 32).filter(|i| format::read_depth(format::D32_FLOAT, &d[i * 4..i * 4 + 4]) >= 0.5).count();
    (words(&resources, 7)[0], behind)
}

#[test]
fn a_pixel_shader_with_uavs_runs_for_hidden_pixels_unless_it_declares_earlydepthstencil() {
    // #333: D3D11 tests depth before a pixel shader with UAVs only when
    // it declares [earlydepthstencil]; otherwise the shader runs (and
    // counts) for every pixel of the back square too, and the test after
    // it rejects them.
    for quads in [true, false] {
        for discard in [false, true] {
            let (count, behind) = counted_behind(None, discard, quads);
            assert_eq!((count, behind), (2 * 32 * 32, 0), "no flags, discard {discard}, quads {quads}");
            // Other global flags (refactoringAllowed) change nothing.
            let (count, _) = counted_behind(Some(1 << 11), discard, quads);
            assert_eq!(count, 2 * 32 * 32, "refactoringAllowed, discard {discard}, quads {quads}");
            // [earlydepthstencil]: the back square fails before it runs,
            // even with a discard in the program.
            let (count, behind) = counted_behind(Some(1 << 11 | 1 << 13), discard, quads);
            assert_eq!((count, behind), (32 * 32, 0), "earlydepthstencil, discard {discard}, quads {quads}");
        }
    }
}

#[test]
fn a_neighbours_values_come_from_the_triangles_plane() {
    // A triangle with a perspective-divided attribute: the plane's value
    // at a pixel matches what the rasterizer interpolates there.
    let viewport = Viewport { x: 0.0, y: 0.0, width: 8.0, height: 8.0, min_depth: 0.0, max_depth: 1.0 };
    let a = Vertex::new([-1.0, 1.0, 0.5, 1.0], vec![0.0, 10.0]);
    let b = Vertex::new([2.0, 2.0, 1.0, 2.0], vec![1.0, 20.0]);
    let c = Vertex::new([-4.0, -4.0, 2.0, 4.0], vec![2.0, 30.0]);
    let plane = Plane::new(&viewport, [&a, &b, &c]).unwrap();
    let mut setup = Setup::new(Convention::Direct3D, 8, 8);
    setup.viewport = viewport;
    setup.cull = Cull::None;
    let mut out = Vec::new();
    let mut checked = 0;
    raster::triangle(&setup, [&a, &b, &c], 0, &mut |f| {
        plane.values_at(f.x, f.y, &[], &[], f.values, &mut out);
        for (got, want) in out.iter().zip(f.values) {
            assert!((got - want).abs() < 1e-3, "at ({}, {}): {got} != {want}", f.x, f.y);
        }
        checked += 1;
    });
    assert!(checked > 10);
    // Screen-space (noperspective) values too, and flat ones stay.
    let linear = [true, false];
    setup.linear = linear.to_vec();
    raster::triangle(&setup, [&a, &b, &c], 0, &mut |f| {
        plane.values_at(f.x, f.y, &[false, true], &linear, f.values, &mut out);
        assert!((out[0] - f.values[0]).abs() < 1e-3, "at ({}, {}): {} != {}", f.x, f.y, out[0], f.values[0]);
        assert_eq!(out[1], f.values[1]);
    });
}

// ── Compute, stream output, tessellation, anisotropic filtering ─────────

const CS_IMAGE: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/cs_image.dxbc");
const VS_COLOUR: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/vs_colour.dxbc");
const VS_CLIP: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/vs_clip.dxbc");
const GS_STREAMS: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/gs_streams.dxbc");
const PS_COLOUR: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/ps_colour.dxbc");
const HS_QUAD: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/hs_quad.dxbc");
const DS_QUAD: &[u8] = include_bytes!("../../../../../otw-shader/src/dxbc/testdata/ds_quad.dxbc");

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn words(resources: &HashMap<u32, Resource>, id: u32) -> Vec<u32> {
    let Data::Buffer(bytes) = &resources[&id].data else { panic!("not a buffer") };
    bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

fn close(a: &[f32], b: &[f32]) {
    assert!(a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6), "{a:?} != {b:?}");
}

fn read_floats(resources: &HashMap<u32, Resource>, id: u32) -> Vec<f32> {
    words(resources, id).into_iter().map(f32::from_bits).collect()
}

/// CS_IMAGE over a 20x8 texture (resource 10) and a structured buffer of
/// two counts (11); the texture's size in constants (12).
fn cs_setup() -> (HashMap<u32, Resource>, Pipeline) {
    let mut resources = HashMap::new();
    resources.insert(10, texture(Texture::new(format::R8G8B8A8_UNORM, 20, 8, 1, 1, 1)));
    resources.insert(11, Resource::new_buffer(vec![0; 8], 0, 4));
    resources.insert(12, buffer([20u32, 8, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect()));
    let mut pipeline = Pipeline::default();
    pipeline.cs.shader = Some(Arc::new(Shader::parse(CS_IMAGE).unwrap()));
    pipeline.cs.constants[0] = Some(ConstantBuffer { resource: 12, first: 0 });
    pipeline.cs_uavs = vec![
        Some(View { resource: 10, format: format::R8G8B8A8_UNORM, dimension: 4, slices: 1, ..View::default() }),
        Some(View { resource: 11, dimension: 1, elements: 2, ..View::default() }),
    ];
    (resources, pipeline)
}

fn texel(resources: &HashMap<u32, Resource>, id: u32, x: u32, y: u32) -> [u8; 4] {
    let t = resources[&id].texture().unwrap();
    let at = ((y * t.width + x) * 4) as usize;
    t.data[0][at..at + 4].try_into().unwrap()
}

#[test]
fn a_compute_shader_writes_a_texture_through_group_shared_memory() {
    let (mut resources, pipeline) = cs_setup();
    dispatch(&mut resources, &pipeline, [3, 1, 1]).unwrap();
    // Red: what the group's first row put in shared memory before the
    // barrier, read back mirrored (7 - x); green: odd groups; blue 0.5.
    assert_eq!(texel(&resources, 10, 0, 0), [224, 0, 128, 255]);
    assert_eq!(texel(&resources, 10, 7, 5), [0, 0, 128, 255]);
    assert_eq!(texel(&resources, 10, 9, 7), [192, 255, 128, 255]);
    assert_eq!(texel(&resources, 10, 19, 3), [128, 0, 128, 255]);
    // 3 groups of 64 threads, the last group's number plus one.
    assert_eq!(words(&resources, 11), [192, 3]);
    // The UAVs are back in the resources.
    assert!(resources[&10].texture().is_some());
}

#[test]
fn dispatching_no_groups_or_no_shader_does_nothing() {
    let (mut resources, mut pipeline) = cs_setup();
    dispatch(&mut resources, &pipeline, [0, 4, 1]).unwrap();
    assert_eq!(words(&resources, 11), [0, 0]);
    pipeline.cs.shader = None;
    dispatch(&mut resources, &pipeline, [1, 1, 1]).unwrap();
    assert_eq!(words(&resources, 11), [0, 0]);
}

#[test]
fn unordered_access_views_clear_to_integers_or_floats() {
    let (mut resources, pipeline) = cs_setup();
    let image = pipeline.cs_uavs[0].unwrap();
    clear_uav(&mut resources, &image, [0.5f32.to_bits(), 0, 1.0f32.to_bits(), 1.0f32.to_bits()], true);
    assert_eq!(texel(&resources, 10, 19, 7), [128, 0, 255, 255]);
    clear_uav(&mut resources, &image, [1, 2, 3, 4], false);
    assert_eq!(texel(&resources, 10, 0, 0), [1, 2, 3, 4]);
    let counts = pipeline.cs_uavs[1].unwrap();
    clear_uav(&mut resources, &counts, [7, 8, 9, 10], false);
    assert_eq!(words(&resources, 11), [7, 7]);
}

/// Points (centre, colour) through VS_COLOUR and GS_STREAMS, stream
/// output into buffers 20 (stream 0: positions and colours) and 21
/// (stream 1: DATA) of `sizes` bytes; a 16x16 target (4).
fn so_setup(points: &[[f32; 6]], sizes: [usize; 2]) -> (HashMap<u32, Resource>, Pipeline) {
    let mut resources = HashMap::new();
    resources.insert(1, buffer(floats(&points.concat())));
    resources.insert(4, texture(Texture::new(format::R8G8B8A8_UNORM, 16, 16, 1, 1, 1)));
    resources.insert(20, buffer(vec![0; sizes[0]]));
    resources.insert(21, buffer(vec![0; sizes[1]]));
    let element = |name: &str, format, offset| InputElement { name: name.into(), index: 0, format, slot: 0, offset, per_instance: false, step_rate: 0 };
    let mut pipeline = Pipeline {
        topology: 1,
        layout: Some(Arc::new(vec![element("POSITION", format::R32G32_FLOAT, 0), element("COLOR", format::R32G32B32A32_FLOAT, 8)])),
        render_targets: [Some(View { resource: 4, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() }), None, None, None, None, None, None, None],
        viewports: vec![[0.0, 0.0, 16.0, 16.0, 0.0, 1.0]],
        blend_factor: [1.0; 4],
        so_targets: [Some(20), Some(21), None, None],
        ..Pipeline::default()
    };
    let entry = |stream, name: &str, count, slot| SoEntry { stream, name: Some(name.into()), index: 0, start: 0, count, slot };
    pipeline.stream_output = Some(Arc::new(StreamOutput {
        entries: vec![entry(0, "SV_Position", 4, 0), entry(0, "COLOR", 4, 0), entry(1, "DATA", 4, 1)],
        strides: [32, 16, 0, 0],
        rasterized: u32::MAX,
    }));
    pipeline.vertex_buffers[0] = Some(VertexBuffer { resource: 1, stride: 24, offset: 0 });
    pipeline.vs.shader = Some(Arc::new(Shader::parse(VS_COLOUR).unwrap()));
    pipeline.gs.shader = Some(Arc::new(Shader::parse(GS_STREAMS).unwrap()));
    pipeline.ps.shader = Some(Arc::new(Shader::parse(PS_COLOUR).unwrap()));
    (resources, pipeline)
}

#[test]
fn stream_output_writes_each_streams_vertices_into_its_buffers() {
    let points = [[0.5, 0.5, 1.0, 0.0, 0.0, 1.0], [-0.5, -0.5, 0.0, 1.0, 0.0, 1.0]];
    let (mut resources, pipeline) = so_setup(&points, [192, 32]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(2, 0, 1, 0)).unwrap();
    assert_eq!((resources[&20].filled, resources[&21].filled), (192, 32));
    let corners = read_floats(&resources, 20);
    // The first point's three corners, then the second's.
    close(&corners[..8], &[0.3, 0.3, 0.5, 1.0, 1.0, 0.0, 0.0, 1.0]);
    close(&corners[8..12], &[0.5, 0.7, 0.5, 1.0]);
    close(&corners[24..32], &[-0.7, -0.7, 0.5, 1.0, 0.0, 1.0, 0.0, 1.0]);
    // Stream 1: each point's centre, primitive ID and 7.
    assert_eq!(read_floats(&resources, 21), [0.5, 0.5, 0.0, 7.0, -0.5, -0.5, 1.0, 7.0]);
    // No stream rasterized: the target is untouched.
    assert!(resources[&4].texture().unwrap().data[0].iter().all(|&b| b == 0));
    // A second draw appends after what the first wrote, while it fits.
    let (mut resources, pipeline) = so_setup(&points[..1], [320, 32]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    assert_eq!((resources[&20].filled, resources[&21].filled), (192, 32));
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    assert_eq!(resources[&20].filled, 288, "stream 0 has room for three more");
    assert_eq!(resources[&21].filled, 32, "stream 1's buffer is full");
}

#[test]
fn a_buffer_overflowing_stops_its_stream_alone() {
    // Room for four corners and one centre: the fifth corner and the
    // second centre are dropped.
    let points = [[0.5, 0.5, 1.0, 0.0, 0.0, 1.0], [-0.5, -0.5, 0.0, 1.0, 0.0, 1.0]];
    let (mut resources, pipeline) = so_setup(&points, [140, 16]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(2, 0, 1, 0)).unwrap();
    assert_eq!((resources[&20].filled, resources[&21].filled), (128, 16));
}

#[test]
fn what_stream_output_wrote_draws_again() {
    let points = [[0.0, 0.0, 1.0, 0.0, 1.0, 1.0]];
    let (mut resources, pipeline) = so_setup(&points, [96, 16]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    // As DrawAuto: the buffer as vertices (position, colour), filled /
    // stride of them.
    let element = |name: &str, offset| InputElement { name: name.into(), index: 0, format: format::R32G32B32A32_FLOAT, slot: 0, offset, per_instance: false, step_rate: 0 };
    let mut second = pipeline.clone();
    second.topology = 4;
    second.layout = Some(Arc::new(vec![element("POSITION", 0), element("COLOR", 16)]));
    second.vertex_buffers[0] = Some(VertexBuffer { resource: 20, stride: 32, offset: 0 });
    second.vs.shader = Some(Arc::new(Shader::parse(VS_CLIP).unwrap()));
    second.gs.shader = None;
    second.stream_output = None;
    second.so_targets = [None; 4];
    second.rasterizer.cull = 1;
    let count = resources[&20].filled / 32;
    draw(&mut resources, &second, DrawCall::Vertices(count, 0, 1, 0)).unwrap();
    // The triangle (-0.2,-0.2) (0,0.2) (0.2,-0.2) around the middle.
    assert_eq!(pixel_of(&resources, 16, 8, 8), [255, 0, 255, 255]);
    assert_eq!(pixel_of(&resources, 16, 1, 1), [0; 4]);
}

#[test]
fn stream_output_without_a_geometry_shader_writes_the_vertex_shaders_outputs() {
    let points = [[0.25, 0.75, 1.0, 0.5, 0.0, 1.0]];
    let (mut resources, mut pipeline) = so_setup(&points, [24, 16]);
    pipeline.gs.shader = None;
    let entry = |name: &str, count| SoEntry { stream: 0, name: Some(name.into()), index: 0, start: 0, count, slot: 0 };
    pipeline.stream_output = Some(Arc::new(StreamOutput { entries: vec![entry("POSITION", 2), entry("COLOR", 4)], strides: [0; 4], rasterized: u32::MAX }));
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    assert_eq!(resources[&20].filled, 24);
    assert_eq!(read_floats(&resources, 20), [0.25, 0.75, 1.0, 0.5, 0.0, 1.0]);
}

/// Quad patches (four control points: position, colour) through
/// VS_COLOUR, HS_QUAD, DS_QUAD and PS_COLOUR into a 32x32 target (4).
fn ts_setup(points: &[[f32; 6]]) -> (HashMap<u32, Resource>, Pipeline) {
    let (mut resources, mut pipeline) = so_setup(points, [0, 0]);
    resources.insert(4, texture(Texture::new(format::R8G8B8A8_UNORM, 32, 32, 1, 1, 1)));
    pipeline.viewports = vec![[0.0, 0.0, 32.0, 32.0, 0.0, 1.0]];
    pipeline.topology = 36;
    pipeline.so_targets = [None; 4];
    pipeline.stream_output = None;
    pipeline.gs.shader = None;
    pipeline.hs.shader = Some(Arc::new(Shader::parse(HS_QUAD).unwrap()));
    pipeline.ds.shader = Some(Arc::new(Shader::parse(DS_QUAD).unwrap()));
    (resources, pipeline)
}

/// A patch from (-0.5, 0) to (0.5, -0.5) whose corners' colours average
/// to (0.5, 0.25, 1).
const PATCH: [[f32; 6]; 4] = [
    [-0.5, 0.0, 1.0, 0.0, 1.0, 1.0],
    [0.5, 0.0, 0.0, 1.0, 1.0, 1.0],
    [-0.5, -0.5, 1.0, 0.0, 1.0, 1.0],
    [0.5, -0.5, 0.0, 0.0, 1.0, 1.0],
];

fn pixel32(resources: &HashMap<u32, Resource>, x: u32, y: u32) -> [u8; 4] {
    pixel_of(resources, 32, x, y)
}

#[test]
fn hull_and_domain_shaders_tessellate_a_patch() {
    let (mut resources, pipeline) = ts_setup(&PATCH);
    draw(&mut resources, &pipeline, DrawCall::Vertices(4, 0, 1, 0)).unwrap();
    let colour = [128, 64, 255, 255];
    // The patch covers x 8..24, y 16..24, in the colour its hull shader
    // averaged; front facing (the default culls back faces).
    assert_eq!(pixel32(&resources, 16, 20), colour);
    assert_eq!(pixel32(&resources, 9, 23), colour);
    // Its top edge bulges up by 0.1 in the middle: points the domain
    // shader moved, which two triangles could not show.
    assert_eq!(pixel32(&resources, 16, 15), colour);
    assert_eq!(pixel32(&resources, 16, 13), [0; 4]);
    assert_eq!(pixel32(&resources, 8, 14), [0; 4]);
    assert_eq!(pixel32(&resources, 16, 25), [0; 4]);
}

#[test]
fn hull_and_domain_shaders_compiled_by_otw_draw_what_vkd3ds_draw() {
    // #375: the same HLSL through OTW's D3DCompile; every pixel alike.
    let compiled = |name: &str, source: &str, target: &str| {
        let code = crate::win32::d3dcompiler::compile(source, &[], "main", target, 0).unwrap_or_else(|e| panic!("{name}: {e}"));
        Arc::new(Shader::parse(&code).unwrap())
    };
    let (mut theirs, pipeline) = ts_setup(&PATCH);
    draw(&mut theirs, &pipeline, DrawCall::Vertices(4, 0, 1, 0)).unwrap();
    let (mut ours, mut pipeline) = ts_setup(&PATCH);
    pipeline.hs.shader = Some(compiled("hs_quad", include_str!("../../../../../otw-shader/src/dxbc/testdata/hs_quad.hlsl"), "hs_5_0"));
    pipeline.ds.shader = Some(compiled("ds_quad", include_str!("../../../../../otw-shader/src/dxbc/testdata/ds_quad.hlsl"), "ds_5_0"));
    draw(&mut ours, &pipeline, DrawCall::Vertices(4, 0, 1, 0)).unwrap();
    assert_eq!(pixel32(&ours, 16, 15), [128, 64, 255, 255]);
    assert!(ours[&4].texture().unwrap().data[0] == theirs[&4].texture().unwrap().data[0]);
}

#[test]
fn a_patch_list_without_tessellation_shaders_draws_nothing() {
    let (mut resources, mut pipeline) = ts_setup(&PATCH);
    pipeline.hs.shader = None;
    draw(&mut resources, &pipeline, DrawCall::Vertices(4, 0, 1, 0)).unwrap();
    assert!(resources[&4].texture().unwrap().data[0].iter().all(|&b| b == 0));
    // Nor do the shaders with a list that is not of patches.
    let (mut resources, mut pipeline) = ts_setup(&PATCH);
    pipeline.topology = 4;
    draw(&mut resources, &pipeline, DrawCall::Vertices(3, 0, 1, 0)).unwrap();
    assert_eq!(pixel32(&resources, 16, 20), [0; 4]);
}

#[test]
fn an_anisotropic_footprint_takes_taps_along_its_major_axis() {
    // 8 texels down per pixel, 1 across: 8 taps at the level of 1.
    let (lod, taps, axis) = anisotropy([1.0 / 16.0, 0.0, 0.0, 0.0], [0.0, 0.5, 0.0, 0.0], (16, 16), 16);
    assert_eq!((lod, taps, axis), (0.0, 8, [0.0, 0.5]));
    // At most MaxAnisotropy taps: the rest is blur.
    let (lod, taps, _) = anisotropy([1.0 / 16.0, 0.0, 0.0, 0.0], [0.0, 0.5, 0.0, 0.0], (16, 16), 2);
    assert_eq!((lod, taps), (2.0, 2));
    // A round footprint: one tap.
    let (lod, taps, _) = anisotropy([0.25, 0.0, 0.0, 0.0], [0.0, 0.25, 0.0, 0.0], (16, 16), 16);
    assert_eq!((lod, taps), (2.0, 1));
    // No footprint: the top level.
    assert_eq!(anisotropy([0.0; 4], [0.0; 4], (16, 16), 16).1, 1);
}

#[test]
fn an_anisotropic_sampler_keeps_a_squashed_quad_sharp() {
    // 16 texels across a quad 16 pixels wide and 2 tall, at (0, 0).
    let quad = [-0.5, 1.0 - 2.0 / 32.0, 16.0 / 32.0, 2.0 / 32.0];
    let (mut resources, mut pipeline) = gs_setup(32, &[quad]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    assert_eq!(pixel_of(&resources, 32, 8, 1), [255, 255, 0, 255], "isotropic: level 3, yellow");
    pipeline.ps.samplers[0] = Some(Sampler { filter: 0x55, max_anisotropy: 16, ..sampler(0) });
    let (mut resources, _) = gs_setup(32, &[quad]);
    draw(&mut resources, &pipeline, DrawCall::Vertices(1, 0, 1, 0)).unwrap();
    assert_eq!(pixel_of(&resources, 32, 8, 1), [255, 0, 0, 255], "anisotropic: level 0, red");
}

/// A quad over the target tilted in depth, 0.2 at the left edge and 0.8
/// at the right (0.075 a pixel), in `colour`.
fn tilted_quad(out: &mut Vec<u8>, colour: [f32; 4]) {
    for (x, y) in [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        vertex(out, [x, y, if x < 0.0 { 0.2 } else { 0.8 }], colour, [0.0, 0.0]);
    }
}

/// The tilted quad drawn into a cleared depth buffer of `format` with
/// the rasterizer state `rs`: the depth left at pixel (3, 3), whose
/// centre is at 0.4625.
fn tilted_depth(format: u32, rs: RasterizerState) -> f32 {
    let mut v = Vec::new();
    tilted_quad(&mut v, [1.0; 4]);
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2, 0, 2, 3]);
    let size = format::size(format).unwrap() as usize;
    let mut depth = Texture::new(format, W, H, 1, 1, 1);
    for chunk in depth.data[0].chunks_exact_mut(size) {
        format::write_depth(format, 1.0, chunk);
    }
    resources.insert(5, texture(depth));
    pipeline.depth_stencil = Some(View { resource: 5, format, dimension: 4, ..View::default() });
    pipeline.rasterizer = rs;
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0)).unwrap();
    let at = (3 * W as usize + 3) * size;
    format::read_depth(format, &resources[&5].texture().unwrap().data[0][at..at + size])
}

#[test]
fn the_rasterizer_states_depth_bias_follows_the_depth_format() {
    let rs = RasterizerState::default();
    let close = |a: f32, b: f32, e: f32| assert!((a - b).abs() <= e, "{a} against {b}");
    close(tilted_depth(format::D32_FLOAT, rs), 0.4625, 1e-6);
    // SlopeScaledDepthBias: times the quad's slope, 0.075 a pixel.
    close(tilted_depth(format::D32_FLOAT, RasterizerState { slope_bias: 1.0, ..rs }), 0.5375, 1e-6);
    // DepthBiasClamp limits it; a negative clamp only a negative bias.
    close(tilted_depth(format::D32_FLOAT, RasterizerState { slope_bias: 1.0, bias_clamp: 0.05, ..rs }), 0.5125, 1e-6);
    close(tilted_depth(format::D32_FLOAT, RasterizerState { slope_bias: 1.0, bias_clamp: -0.05, ..rs }), 0.5375, 1e-6);
    close(tilted_depth(format::D32_FLOAT, RasterizerState { slope_bias: -1.0, bias_clamp: -0.05, ..rs }), 0.4125, 1e-6);
    // DepthBias in steps of the format: 1/(2^n - 1) for UNORM depth...
    close(tilted_depth(format::D16_UNORM, RasterizerState { depth_bias: 100, ..rs }), 0.4625 + 100.0 / 65535.0, 1.0 / 65535.0);
    close(tilted_depth(format::D24_UNORM_S8_UINT, RasterizerState { depth_bias: 100, ..rs }), 0.4625 + 100.0 / 16_777_215.0, 2.0 / 16_777_215.0);
    // ...and of a float at the primitive's largest depth (0.8: 2^-24).
    close(tilted_depth(format::D32_FLOAT, RasterizerState { depth_bias: 1000, ..rs }), 0.4625 + 1000.0 / 16_777_216.0, 1e-7);
}

#[test]
fn a_negative_depth_bias_draws_a_surface_again_over_itself() {
    // Decals and shadow maps: the same quad drawn again, coplanar, fails
    // the LESS test without a bias and passes with one.
    let mut v = Vec::new();
    tilted_quad(&mut v, [1.0, 0.0, 0.0, 1.0]);
    tilted_quad(&mut v, [0.0, 0.0, 1.0, 1.0]);
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2, 0, 2, 3]);
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0)).unwrap();
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 4, 1, 0)).unwrap();
    assert_eq!(pixel(&resources, 3, 3), [255, 0, 0, 255]);
    pipeline.rasterizer = RasterizerState { depth_bias: -4, ..RasterizerState::default() };
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 4, 1, 0)).unwrap();
    for (x, y) in [(0, 0), (3, 3), (7, 7)] {
        assert_eq!(pixel(&resources, x, y), [0, 0, 255, 255], "({x}, {y})");
    }
}

#[test]
fn a_biased_depth_stays_in_the_viewports_range() {
    let mut v = Vec::new();
    quad(&mut v, 1.0, [1.0; 4]);
    let (mut resources, mut pipeline) = setup(v, &[0, 1, 2, 0, 2, 3]);
    pipeline.depth_stencil = Some(View { resource: 7, format: format::D32_FLOAT, dimension: 4, ..View::default() });
    let mut depth = Texture::new(format::D32_FLOAT, W, H, 1, 1, 1);
    for chunk in depth.data[0].chunks_exact_mut(4) {
        format::write_depth(format::D32_FLOAT, 1.0, chunk);
    }
    resources.insert(7, texture(depth));
    // Depth 0..0.5: the quad at 0.5, pushed further by its bias.
    pipeline.viewports = vec![[0.0, 0.0, W as f32, H as f32, 0.0, 0.5]];
    pipeline.rasterizer = RasterizerState { depth_bias: 1_000_000, ..RasterizerState::default() };
    draw(&mut resources, &pipeline, DrawCall::Indexed(6, 0, 0, 1, 0)).unwrap();
    assert_eq!(format::read_depth(format::D32_FLOAT, &resources[&7].texture().unwrap().data[0][0..4]), 0.5);
}

#[test]
fn lines_and_points_take_the_constant_bias_only() {
    let mut setup = Setup::new(Convention::Direct3D, 8, 8);
    let rs = RasterizerState { depth_bias: 1000, slope_bias: 5.0, ..RasterizerState::default() };
    set_depth_bias(&mut setup, &rs, Some(format::D24_UNORM_S8_UINT));
    let a = Vertex::new([-1.0, 0.0, 0.2, 1.0], vec![]);
    let b = Vertex::new([1.0, 0.0, 0.8, 1.0], vec![]);
    assert!((flat_bias(&setup, &[&a, &b]) - 1000.0 / 16_777_215.0).abs() < 1e-9);
    // No bias set: none, and nothing set in the setup.
    let mut plain = Setup::new(Convention::Direct3D, 8, 8);
    set_depth_bias(&mut plain, &RasterizerState::default(), Some(format::D32_FLOAT));
    assert_eq!(plain, Setup::new(Convention::Direct3D, 8, 8));
    assert_eq!(flat_bias(&plain, &[&a]), 0.0);
    // A float depth buffer: steps of the largest depth's float.
    set_depth_bias(&mut plain, &rs, Some(format::D32_FLOAT));
    assert!(plain.float_bias);
    assert_eq!(flat_bias(&plain, &[&a, &b]), 1000.0 / 16_777_216.0);
}

/// Resources and pipeline of `setup` with a `size` x `size` target and
/// depth buffer, and blending (SRC_ALPHA, INV_SRC_ALPHA).
fn big_setup(vertices: Vec<u8>, indices: &[u16], size: u32) -> (HashMap<u32, Resource>, Pipeline) {
    let (mut resources, mut pipeline) = setup(vertices, indices);
    resources.insert(4, texture(Texture::new(format::R8G8B8A8_UNORM, size, size, 1, 1, 1)));
    let mut depth = Texture::new(format::D24_UNORM_S8_UINT, size, size, 1, 1, 1);
    for chunk in depth.data[0].chunks_exact_mut(4) {
        format::write_depth(format::D24_UNORM_S8_UINT, 1.0, chunk);
    }
    resources.insert(5, texture(depth));
    pipeline.viewports = vec![[0.0, 0.0, size as f32, size as f32, 0.0, 1.0]];
    pipeline.blend.targets[0] = raster::Blend { enabled: true, src_rgb: raster::Factor::SrcAlpha, dst_rgb: raster::Factor::InvSrcAlpha, ..raster::Blend::default() };
    (resources, pipeline)
}

/// Overlapping, half-transparent triangles at different depths, with
/// edges that cross band boundaries at odd rows.
fn overlapping_triangles() -> (Vec<u8>, Vec<u16>) {
    let mut v = Vec::new();
    let mut indices = Vec::new();
    for i in 0..12u16 {
        let f = i as f32;
        let (x, y) = ((f * 0.37).sin() * 0.6, (f * 0.53).cos() * 0.6);
        let color = [f / 12.0, 1.0 - f / 12.0, (f * 0.7).fract(), 0.6];
        let z = 0.2 + (f * 0.29).fract() * 0.6;
        // Clockwise: front facing.
        vertex(&mut v, [x - 0.7, y + 0.6, z], color, [0.0, 0.0]);
        vertex(&mut v, [x + 0.8, y + 0.2, z], color, [0.0, 0.0]);
        vertex(&mut v, [x - 0.1, y - 0.9, z], color, [0.0, 0.0]);
        indices.extend([i * 3, i * 3 + 1, i * 3 + 2]);
    }
    (v, indices)
}

/// #255: a big draw's pixel stage runs in bands of rows on several
/// processors. Each pixel must come out as it does on one: blended in
/// primitive order, depth tested against what the earlier primitives
/// wrote.
#[test]
fn a_draw_split_into_bands_writes_what_one_processor_writes() {
    let (v, indices) = overlapping_triangles();
    let count = indices.len() as u32;
    let mut results = Vec::new();
    for threads in [1, 3, 8] {
        let (mut resources, mut pipeline) = big_setup(v.clone(), &indices, 200);
        pipeline.depth_state.depth = true;
        pipeline.depth_state.depth_write = true;
        pipeline.depth_state.depth_func = 2; // LESS
        draw_on(&mut resources, &pipeline, DrawCall::Indexed(count, 0, 0, 1, 0), threads).unwrap();
        let color = resources[&4].texture().unwrap().data[0].clone();
        let depth = resources[&5].texture().unwrap().data[0].clone();
        results.push((threads, color, depth));
    }
    let (_, color, depth) = &results[0];
    assert!(color.chunks(4).filter(|p| p[3] != 0).count() > 10_000, "the triangles cover much of the target");
    for (threads, other_color, other_depth) in &results[1..] {
        assert!(color == other_color, "colours on {threads} processors differ from one");
        assert!(depth == other_depth, "depths on {threads} processors differ from one");
    }
}

/// #382: many small triangles in one corner of a big target, as
/// WebRender draws into its texture cache: the bands cover only the rows
/// they touch, and primitives outside a band are passed over. Each pixel
/// still comes out as it does on one processor.
#[test]
fn a_draw_in_a_corner_split_into_weighted_bands_writes_what_one_processor_writes() {
    let mut v = Vec::new();
    let mut indices = Vec::new();
    let mut n = 0u16;
    for row in 0..12 {
        for col in 0..12 {
            let (x, y) = (-0.98 + col as f32 * 0.035, 0.98 - row as f32 * 0.03);
            let f = (row * 12 + col) as f32;
            let color = [(f * 0.13).fract(), (f * 0.29).fract(), (f * 0.07).fract(), 0.5];
            let z = 0.1 + (f * 0.37).fract() * 0.8;
            vertex(&mut v, [x, y, z], color, [0.0, 0.0]);
            vertex(&mut v, [x + 0.06, y - 0.01, z], color, [0.0, 0.0]);
            vertex(&mut v, [x + 0.01, y - 0.05, z], color, [0.0, 0.0]);
            indices.extend([n, n + 1, n + 2]);
            n += 3;
        }
    }
    let count = indices.len() as u32;
    let mut results = Vec::new();
    for threads in [1, 4, 8] {
        let (mut resources, mut pipeline) = big_setup(v.clone(), &indices, 512);
        pipeline.depth_state.depth = true;
        pipeline.depth_state.depth_write = true;
        pipeline.depth_state.depth_func = 2; // LESS
        draw_on(&mut resources, &pipeline, DrawCall::Indexed(count, 0, 0, 1, 0), threads).unwrap();
        let color = resources[&4].texture().unwrap().data[0].clone();
        let depth = resources[&5].texture().unwrap().data[0].clone();
        results.push((threads, color, depth));
    }
    let (_, color, depth) = &results[0];
    let covered = color.chunks(4).filter(|p| p[3] != 0).count();
    assert!(covered > 4_000, "the triangles cover {covered} pixels");
    assert!(color[512 * 4 * 300..].iter().all(|&b| b == 0), "nothing below the corner");
    for (threads, other_color, other_depth) in &results[1..] {
        assert!(color == other_color, "colours on {threads} processors differ from one");
        assert!(depth == other_depth, "depths on {threads} processors differ from one");
    }
}

/// Row weights of `rows` rows of `clip` from (y0, y1, width) boxes.
fn weights(clip: raster::Rect, boxes: &[(i32, i32, i64)]) -> Vec<i64> {
    row_weights(clip, &boxes.iter().copied().map(Some).collect::<Vec<_>>())
}

#[test]
fn row_weights_add_up_the_widths_of_the_boxes_on_each_row() {
    let clip = raster::Rect::new(0, 10, 100, 16);
    let w = row_weights(clip, &[Some((10, 13, 5)), None, Some((12, 16, 2)), Some((0, 100, 1))]);
    assert_eq!(w, [6, 6, 8, 3, 3, 3]);
}

#[test]
fn small_draws_and_one_processor_stay_on_one_thread() {
    let clip = raster::Rect::new(0, 0, 512, 512);
    assert!(bands(clip, &weights(clip, &[(0, 64, PARALLEL_PIXELS / 64 - 1)]), 4).is_empty(), "a small draw is not split");
    assert!(bands(clip, &weights(clip, &[(0, 512, 512)]), 1).is_empty(), "one processor: not split");
    assert!(bands(clip, &weights(clip, &[(100, 102, 1 << 20)]), 4).is_empty(), "too few rows to split");
}

#[test]
fn bands_cover_only_the_rows_a_draw_touches_cut_between_row_pairs() {
    // #382: a draw into rows 101..300 of a 2048x2048 target.
    let clip = raster::Rect::new(0, 0, 2048, 2048);
    let split = bands(clip, &weights(clip, &[(101, 300, 400)]), 4);
    assert_eq!(split.len(), 4 * BANDS_PER_THREAD);
    assert_eq!(split.first().unwrap().0, 101);
    assert_eq!(split.last().unwrap().1, 300);
    assert!(split.windows(2).all(|w| w[0].1 == w[1].0), "the bands follow on: {split:?}");
    assert!(split[..split.len() - 1].iter().all(|b| b.1 % 2 == 0), "cut between pairs of rows: {split:?}");
    assert!(split.iter().all(|b| b.1 - b.0 >= BAND_ROWS), "{split:?}");
}

#[test]
fn bands_carry_about_the_same_weight_each() {
    // The top 64 rows hold most of the draw: they get most of the bands.
    let clip = raster::Rect::new(0, 0, 512, 512);
    let w = weights(clip, &[(0, 64, 1000), (0, 512, 10)]);
    let split = bands(clip, &w, 4);
    let total: i64 = w.iter().sum();
    let per = total / split.len() as i64;
    let band_weight = |b: &(i32, i32)| w[b.0 as usize..b.1 as usize].iter().sum::<i64>();
    for b in &split {
        // Within a pair of the heaviest rows of the estimate.
        assert!((band_weight(b) - per).abs() <= 2 * 1010, "band {b:?} weighs {} of {per}: {split:?}", band_weight(b));
    }
    assert!(split.iter().filter(|b| b.1 <= 64).count() >= split.len() - 2, "the heavy rows get the bands: {split:?}");
}

#[test]
fn a_primitive_s_box_is_a_pixel_wider_than_it_and_clipped() {
    let mut setup = Setup::new(Convention::Direct3D, 100, 100);
    let at = |x: f32, y: f32, w: f32| Vertex { position: [x * w, y * w, 0.5, w], values: Vec::new() };
    // NDC (-1, 1)..(0, 0): pixels 0..50 across and down.
    let t = Primitive::Triangle([at(-1.0, 1.0, 1.0), at(0.0, 1.0, 1.0), at(-1.0, 0.0, 2.0)]);
    assert_eq!(screen_box(&setup, &t), Some((0, 52, 52)));
    // Outside the clip rectangle.
    setup.clip = raster::Rect::new(0, 60, 100, 100);
    assert_eq!(screen_box(&setup, &t), None);
    // A corner behind the eye: all of it.
    let behind = Primitive::Triangle([at(-1.0, 1.0, 1.0), at(0.0, 1.0, -1.0), at(-1.0, 0.0, 1.0)]);
    assert_eq!(screen_box(&setup, &behind), Some((60, 100, 100)));
}

#[test]
fn a_target_splits_into_the_rows_of_its_bands() {
    let mut texture = Texture::new(format::R8G8B8A8_UNORM, 4, 6, 1, 1, 1);
    for (i, b) in texture.data[0].iter_mut().enumerate() {
        *b = (i / 16) as u8; // the row
    }
    let mut resources = HashMap::new();
    resources.insert(1, Resource::new_texture(texture, 3));
    let view = View { resource: 1, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() };
    let mut target = Target::take(&mut resources, &view).unwrap();
    let mut rows = target.rows(0, &[(1, 3), (3, 6)]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].texel(2, 2).map(|t| t[0]), Some(2));
    assert_eq!(rows[0].texel(2, 3), None, "row 3 is the next band's");
    assert_eq!(rows[0].texel(0, 0), None, "row 0 is in no band");
    assert_eq!(rows[1].texel(3, 5).map(|t| t[0]), Some(5));
    assert_eq!(rows[1].texel(4, 5), None, "beyond the width");
}

/// A 4x4 R8 texture with two mips whose texel (x, y) of level 0 is
/// 10 * y + x, and level 1 zeros.
fn numbered() -> Resource {
    let mut texture = Texture::new(format::R8_UNORM, 4, 4, 1, 1, 2);
    for (i, b) in texture.data[0].iter_mut().enumerate() {
        *b = (10 * (i / 4) + i % 4) as u8;
    }
    Resource::new_texture(texture, 3)
}

#[test]
fn copy_region_copies_the_box_into_another_texture_clipped_to_it() {
    let mut resources = HashMap::new();
    resources.insert(1, numbered());
    resources.insert(2, Resource::new_texture(Texture::new(format::R8_UNORM, 3, 3, 1, 1, 1), 3));
    // Columns 1..3 of rows 1..4 to (1, 1): the last row and column fall
    // outside the 3x3 target.
    copy_region(&mut resources, 2, 0, [1, 1, 0], 1, 0, Some([1, 1, 0, 3, 4, 1]));
    assert_eq!(resources[&2].texture().unwrap().data[0], [0, 0, 0, 0, 11, 12, 0, 21, 22]);
}

#[test]
fn copy_region_within_one_texture_reads_the_box_before_writing() {
    let mut resources = HashMap::new();
    resources.insert(1, numbered());
    // Overlapping: rows 0..2 one row down.
    copy_region(&mut resources, 1, 0, [0, 1, 0], 1, 0, Some([0, 0, 0, 4, 2, 1]));
    assert_eq!(&resources[&1].texture().unwrap().data[0][..12], &[0, 1, 2, 3, 0, 1, 2, 3, 10, 11, 12, 13]);
    // Level 0 into level 1 (subresource 1), the whole level: clipped to
    // its 2x2.
    copy_region(&mut resources, 1, 1, [0; 3], 1, 0, None);
    assert_eq!(resources[&1].texture().unwrap().data[1], [0, 1, 0, 1]);
}

#[test]
fn copy_region_copies_bytes_of_buffers() {
    let mut resources = HashMap::new();
    resources.insert(1, Resource::new_buffer((0..16).collect(), 0, 0));
    resources.insert(2, Resource::new_buffer(vec![0; 8], 0, 0));
    copy_region(&mut resources, 2, 0, [2, 0, 0], 1, 0, Some([4, 0, 0, 8, 1, 1]));
    assert_eq!(resources[&2].buffer().unwrap(), &vec![0, 0, 4, 5, 6, 7, 0, 0]);
    // Too long for the target: nothing.
    copy_region(&mut resources, 2, 0, [6, 0, 0], 1, 0, Some([0, 0, 0, 4, 1, 1]));
    assert_eq!(resources[&2].buffer().unwrap(), &vec![0, 0, 4, 5, 6, 7, 0, 0]);
}

#[test]
fn views_of_a_video_texture_read_its_luma_or_its_chroma_plane() {
    // WebRender draws an NV12 frame through two views of it: R8 reads
    // the luma plane, R8G8 the half-size Cb, Cr plane after it (#391).
    let mut t = Texture::new(super::super::video::NV12, 4, 2, 1, 1, 1);
    t.data[0] = vec![10, 11, 12, 13, 20, 21, 22, 23, 100, 200, 101, 201];
    let mut resources = HashMap::new();
    resources.insert(1, texture(t));
    let view = |format| View { resource: 1, format, dimension: 4, mips: 1, slices: 1, ..View::default() };
    let stage = Stage {
        resources: vec![Some(view(61)), Some(view(49))],
        samplers: [Some(sampler(0)); 16],
        ..Stage::default()
    };
    let uavs = core::cell::RefCell::new(Uavs::new());
    let binds = Binds::new(&resources, &stage, &uavs);
    let unorm = |v: u8| (f32::from(v) / 255.0).to_bits();
    assert_eq!(binds.load(0, [3, 1, 0, 0], [0; 3])[0], unorm(23));
    assert_eq!(binds.load(1, [1, 0, 0, 0], [0; 3])[..2], [unorm(101), unorm(201)]);
    // The chroma plane is 2x1: its second texel's centre is at u 0.75.
    assert_eq!(binds.load(1, [2, 0, 0, 0], [0; 3]), [0; 4]);
    let chroma = binds.sample(1, 0, [0.75, 0.5, 0.0, 0.0], Lod::Level(0.0), None, [0; 3]);
    assert_eq!((chroma[0] * 255.0).round(), 101.0);
    assert_eq!((chroma[1] * 255.0).round(), 201.0);
    let luma = binds.sample(0, 0, [0.125, 0.75, 0.0, 0.0], Lod::Level(0.0), None, [0; 3]);
    assert_eq!((luma[0] * 255.0).round(), 20.0);
    // Asked for their size (GetDimensions), the views give their plane's.
    assert_eq!(binds.resinfo(0, 0)[..2], [4.0, 2.0]);
    assert_eq!(binds.resinfo(1, 0)[..2], [2.0, 1.0]);
    // A plain texture has no planes.
    assert_eq!(Texture::new(28, 4, 2, 1, 1, 1).plane(61, 0), None);
}

#[test]
fn a_level_worked_out_once_samples_as_every_sample_did() {
    // `Binds::sample` of a one-level view whose level of detail cannot
    // matter reads a `fast::Level` found once (#1946): the same bits as the
    // plain path, at the edges, past them, at -0.0, with offsets, for every
    // address mode, point and linear.
    let _lock = fast::PLAIN_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut t = Texture::new(28, 5, 3, 1, 1, 1);
    t.data[0] = (0..5 * 3 * 4).map(|i| (i * 37 % 251) as u8).collect();
    let mut resources = HashMap::new();
    resources.insert(1, texture(t));
    let view = View { resource: 1, format: 28, dimension: 4, mips: 1, slices: 1, ..View::default() };
    let mut samplers = [None; 16];
    let mut slot = 0;
    for filter in [0, 0x15] {
        for address in [1, 2, 3, 4, 5] {
            samplers[slot] = Some(Sampler { address: [address, address, address], border: [0.25, 0.5, 0.75, 1.0], ..sampler(filter) });
            slot += 1;
        }
    }
    let stage = Stage { resources: vec![Some(view)], samplers, ..Stage::default() };
    let uavs = core::cell::RefCell::new(Uavs::new());
    let coords = [-0.0f32, 0.0, 0.1, 0.5, 0.99, 1.0, -0.3, 1.7, 1.0 / 3.0];
    let draw = |plain: bool| {
        fast::set_plain(plain);
        let binds = Binds::new(&resources, &stage, &uavs);
        let mut out = Vec::new();
        for s in 0..slot as u32 {
            for &u in &coords {
                for &v in &coords {
                    for offset in [[0, 0, 0], [1, -2, 0], [-3, 1, 0]] {
                        for lod in [Lod::Level(0.0), Lod::Level(2.5)] {
                            out.push(binds.sample(0, s, [u, v, 0.0, 0.0], lod, None, offset).map(f32::to_bits));
                        }
                    }
                }
            }
        }
        fast::set_plain(false);
        out
    };
    let (plain, fast) = (draw(true), draw(false));
    assert_eq!(plain.len(), fast.len());
    for (i, (p, f)) in plain.iter().zip(&fast).enumerate() {
        assert_eq!(p, f, "sample {i}");
    }
}

#[test]
fn a_depth_stencil_clear_found_once_fills_as_the_per_texel_clear_on_random_texels() {
    // Seeded xorshift: the texels a clear finds are whatever was drawn.
    let mut seed = 0x1799_2026_u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as u8
    };
    for fmt in [format::D24_UNORM_S8_UINT, format::R24G8_TYPELESS, format::D32_FLOAT, format::R32_TYPELESS, format::D16_UNORM] {
        let size = format::size(fmt).unwrap() as usize;
        for flags in [1, 2, 3] {
            for (depth, stencil) in [(1.0f32, 0u8), (0.0, 0xFF), (0.375, 0x5A)] {
                let clear = |chunk: &mut [u8]| {
                    if flags & 1 != 0 {
                        format::write_depth(fmt, depth, chunk);
                    }
                    if flags & 2 != 0 {
                        format::write_stencil(fmt, stencil, chunk);
                    }
                };
                let fill = depth_stencil_fill(size, &clear).expect("every byte written or kept");
                let original: Vec<u8> = (0..size * 257).map(|_| next()).collect();
                let mut expected = original.clone();
                expected.chunks_exact_mut(size).for_each(clear);
                let mut got = original;
                fill.apply(&mut got);
                assert_eq!(got, expected, "format {fmt}, flags {flags}, depth {depth}, stencil {stencil}");
            }
        }
    }
}
