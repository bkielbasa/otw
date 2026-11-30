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
