//! The pipeline with D3D11TRI's shaders (vkd3d-compiled DXBC): vertex
//! fetch through an input layout, constants, texturing, the depth test,
//! blending and indexed drawing, on host resources alone.

use super::*;

const VS: &[u8] = include_bytes!("../dxbc/testdata/tri_vs.dxbc");
const PS: &[u8] = include_bytes!("../dxbc/testdata/tri_ps.dxbc");

const W: u32 = 8;
const H: u32 = 8;

fn buffer(bytes: Vec<u8>) -> Resource {
    Resource { data: Data::Buffer(bytes), dimension: 1, usage: 0, bind: 0, cpu_access: 0, misc: 0, stride: 0, samples: 1 }
}

fn texture(t: Texture) -> Resource {
    Resource { data: Data::Texture(t), dimension: 3, usage: 0, bind: 0, cpu_access: 0, misc: 0, stride: 0, samples: 1 }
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
        layout: Some(Rc::new(vec![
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
    pipeline.vs.shader = Some(Rc::new(Shader::parse(VS).expect("vertex shader")));
    pipeline.vs.constants[0] = Some(ConstantBuffer { resource: 2, first: 0 });
    pipeline.ps.shader = Some(Rc::new(Shader::parse(PS).expect("pixel shader")));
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

const VS_POINT: &[u8] = include_bytes!("../dxbc/testdata/vs_point.dxbc");
const GS_QUAD: &[u8] = include_bytes!("../dxbc/testdata/gs_quad.dxbc");
const PS_MIP: &[u8] = include_bytes!("../dxbc/testdata/ps_mip.dxbc");
const PS_DERIV: &[u8] = include_bytes!("../dxbc/testdata/ps_deriv.dxbc");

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
        layout: Some(Rc::new(vec![element("POSITION", 0), element("SIZE", 8)])),
        render_targets: [Some(View { resource: 4, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() }), None, None, None, None, None, None, None],
        viewports: vec![[0.0, 0.0, size as f32, size as f32, 0.0, 1.0]],
        blend_factor: [1.0; 4],
        ..Pipeline::default()
    };
    pipeline.rasterizer.cull = 1;
    pipeline.vertex_buffers[0] = Some(VertexBuffer { resource: 1, stride: 16, offset: 0 });
    pipeline.vs.shader = Some(Rc::new(Shader::parse(VS_POINT).unwrap()));
    pipeline.gs.shader = Some(Rc::new(Shader::parse(GS_QUAD).unwrap()));
    pipeline.ps.shader = Some(Rc::new(Shader::parse(PS_MIP).unwrap()));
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
    pipeline.ps.shader = Some(Rc::new(Shader::parse(PS_DERIV).unwrap()));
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
