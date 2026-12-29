//! Textures past 2D bytes and drawing into more than one buffer (#155):
//! cube maps, 3D textures, arrays, float and integer texels, compressed
//! uploads, mip levels chosen by the level of detail, sampler objects,
//! multiple render targets and queries.

use super::context::*;
use super::objects::{Attachment, ProgramObject, Query, ShaderObject, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER};
use super::textures::{decode_compressed, decode_floats, SamplerParams, TexUpload};

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_FF00;
const BLUE: u32 = 0xFF00_00FF;
const WHITE: [f32; 4] = [1.0; 4];

fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -1.0, 1.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

fn quad(c: &mut Context, x0: f32, y0: f32, x1: f32, y1: f32) {
    c.command(Cmd::Color(WHITE));
    c.command(Cmd::Begin(GL_QUADS));
    for (i, (x, y)) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].into_iter().enumerate() {
        let (s, t) = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)][i];
        c.command(Cmd::TexCoord([s, t, 0.0, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
}

fn rgb(c: &Context, x: i32, y: i32) -> [u8; 3] {
    let p = c.read(x, y).unwrap();
    [p[0], p[1], p[2]].map(|v| (v * 255.0 + 0.5) as u8)
}

fn use_program(c: &mut Context, vs: &str, fs: &str) {
    let mut units = Vec::new();
    for (kind, source) in [(GL_VERTEX_SHADER, vs), (GL_FRAGMENT_SHADER, fs)] {
        if source.is_empty() {
            continue;
        }
        let mut s = ShaderObject { kind, source: source.to_string(), ..ShaderObject::default() };
        s.compile();
        assert!(s.status, "{}", s.log);
        units.push((s.stage(), s.compiled.clone()));
    }
    let mut p = ProgramObject::default();
    p.link(&units);
    assert!(p.status, "{}", p.log);
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
}

fn upload(c: &mut Context, target: u32, internal: u32, size: [u32; 3], texels: Vec<u32>, floats: Option<Vec<[f32; 4]>>) {
    c.command(Cmd::TexUpload(Box::new(TexUpload { target, level: 0, internal, size, offset: None, texels, floats, border: 0, stencil: None })));
}

fn nearest(c: &mut Context, target: u32) {
    c.command(Cmd::TexParameterOf(target, 0x2801, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameterOf(target, 0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
}

#[test]
fn a_cube_map_is_sampled_by_direction() {
    let mut c = context(2, 2);
    c.command(Cmd::BindTextureTo(0x8513, 3));
    let colours = [RED, GREEN, BLUE, 0xFFFF_FF00, 0xFF00_FFFF, 0xFFFF_00FF];
    for (face, colour) in colours.iter().enumerate() {
        upload(&mut c, 0x8515 + face as u32, 0x1908, [1, 1, 1], vec![*colour], None);
    }
    assert_eq!(c.textures[&3].layers_of(0), 6);
    use_program(&mut c, "", "uniform samplerCube s; uniform vec3 d; void main() { gl_FragColor = textureCube(s, d); }");
    let look = |c: &mut Context, d: [f32; 3]| {
        let p = c.objects.programs.get_mut(&c.program).unwrap();
        let at = p.uniform_location("d");
        assert!(p.set_uniform(at, 3, 'f', 1, &d.map(f32::to_bits)));
        quad(c, 0.0, 0.0, 2.0, 2.0);
        rgb(c, 0, 0)
    };
    assert_eq!(look(&mut c, [1.0, 0.1, 0.1]), [255, 0, 0]);
    assert_eq!(look(&mut c, [0.0, 1.0, 0.0]), [0, 0, 255]);
    assert_eq!(look(&mut c, [0.1, 0.0, -1.0]), [255, 0, 255]);
}

#[test]
fn a_3d_texture_samples_its_slices_and_reports_its_depth() {
    let mut c = context(2, 2);
    c.command(Cmd::BindTextureTo(0x806F, 4));
    upload(&mut c, 0x806F, 0x8058, [1, 1, 2], vec![RED, BLUE], None);
    nearest(&mut c, 0x806F);
    use_program(&mut c, "", "uniform sampler3D s; void main() { gl_FragColor = texture3D(s, vec3(0.5, 0.5, 0.75)); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255]);
    use_program(&mut c, "", "uniform sampler3D s; void main() { gl_FragColor = vec4(vec3(textureSize(s, 0)) / 4.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [64, 64, 128]);
}

#[test]
fn a_2d_array_reads_the_layer_its_last_coordinate_names() {
    let mut c = context(2, 2);
    c.command(Cmd::BindTextureTo(0x8C1A, 5));
    upload(&mut c, 0x8C1A, 0x8058, [1, 1, 3], vec![RED, GREEN, BLUE], None);
    nearest(&mut c, 0x8C1A);
    use_program(&mut c, "", "#version 330\nuniform sampler2DArray s; out vec4 o; void main() { o = texture(s, vec3(0.5, 0.5, 1.2)); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [0, 255, 0]);
    // texelFetch: x, y and the layer.
    use_program(&mut c, "", "#version 330\nuniform sampler2DArray s; out vec4 o; void main() { o = texelFetch(s, ivec3(0, 0, 2), 0); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255]);
}

#[test]
fn float_textures_keep_values_past_one() {
    let mut c = context(2, 2);
    upload(&mut c, GL_TEXTURE_2D, 0x8814, [1, 1, 1], vec![0xFFFF_FFFF], Some(vec![[2.0, 1.0, 0.5, 1.0]])); // RGBA32F
    nearest(&mut c, GL_TEXTURE_2D);
    use_program(&mut c, "", "uniform sampler2D s; void main() { gl_FragColor = texture2D(s, vec2(0.5)) * 0.25; }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [128, 64, 32]);
}

#[test]
fn integer_textures_are_fetched_as_integers() {
    let mut c = context(2, 2);
    let seven = f32::from_bits(7);
    upload(&mut c, GL_TEXTURE_2D, 0x8235, [1, 1, 1], vec![0xFF07_0000], Some(vec![[seven, 0.0, 0.0, f32::from_bits(1)]])); // R32I
    use_program(&mut c, "", "#version 330\nuniform isampler2D s; out vec4 o; void main() { ivec4 v = texelFetch(s, ivec2(0, 0), 0); o = vec4(float(v.r) / 10.0, 0.0, 0.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [179, 0, 0]);
}

#[test]
fn uploads_decode_float_and_integer_pixel_data() {
    // GL_RED_INTEGER of GL_INT 7, -2.
    let bytes: Vec<u8> = [7i32, -2].iter().flat_map(|v| v.to_le_bytes()).collect();
    let texels = decode_floats(&bytes, &tight([2, 1, 1], 0x8D94, 0x1404), [2, 1, 1], 0x8D94, 0x1404, true);
    assert_eq!(texels[0][0].to_bits(), 7);
    assert_eq!(texels[1][0].to_bits() as i32, -2);
    // GL_RGBA of GL_HALF_FLOAT: 2.0 = 0x4000.
    let bytes: Vec<u8> = [0x4000u16, 0x3C00, 0, 0x3C00].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(decode_floats(&bytes, &tight([1, 1, 1], 0x1908, 0x140B), [1, 1, 1], 0x1908, 0x140B, false), vec![[2.0, 1.0, 0.0, 1.0]]);
    // GL_RG of GL_FLOAT.
    let bytes: Vec<u8> = [0.25f32, 3.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(decode_floats(&bytes, &tight([1, 1, 1], 0x8227, 0x1406), [1, 1, 1], 0x8227, 0x1406, false), vec![[0.25, 3.0, 0.0, 1.0]]);
}

#[test]
fn compressed_uploads_decode_their_blocks() {
    // A DXT1 block: colour 0 red (565), every index 0.
    let block = [0x00, 0xF8, 0x1F, 0x00, 0, 0, 0, 0];
    let texels = decode_compressed(0x83F1, &block, 4, 4, 1).unwrap();
    assert_eq!(texels.len(), 16);
    assert!(texels.iter().all(|t| *t == [1.0, 0.0, 0.0, 1.0]));
    // RGTC1: one channel, as red.
    let texels = decode_compressed(0x8DBB, &[255, 0, 0, 0, 0, 0, 0, 0], 4, 4, 1).unwrap();
    assert_eq!(texels[0], [1.0, 0.0, 0.0, 1.0]);
    assert!(decode_compressed(0x1908, &block, 4, 4, 1).is_none());
    // Drawn by the fixed function.
    let mut c = context(2, 2);
    let texels: Vec<u32> = decode_compressed(0x83F1, &block, 4, 4, 1).unwrap().iter().map(|t| crate::win32::raster::pack_argb(*t)).collect();
    upload(&mut c, GL_TEXTURE_2D, 0x83F1, [4, 4, 1], texels, None);
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [255, 0, 0]);
}

/// A 4x4 texture whose levels are red, green and blue, mipmapped by
/// GL_NEAREST_MIPMAP_NEAREST.
fn mipmapped(c: &mut Context, name: u32, min_filter: u32) {
    c.command(Cmd::BindTexture(name));
    c.command(Cmd::TexParameter(0x2801, [min_filter as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameter(0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexImage(0, 4, 4, vec![RED; 16]));
    c.command(Cmd::TexImage(1, 2, 2, vec![GREEN; 4]));
    c.command(Cmd::TexImage(2, 1, 1, vec![BLUE]));
}

#[test]
fn the_fixed_function_picks_mip_levels_by_screen_size() {
    let mut c = context(4, 4);
    mipmapped(&mut c, 1, 0x2700);
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [GL_REPLACE as f32, 0.0, 0.0, 0.0]));
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 1, 1), [255, 0, 0], "a texel a pixel: level 0");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [0, 255, 0], "two texels a pixel: level 1");
    quad(&mut c, 0.0, 0.0, 1.0, 1.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255], "four: level 2");
}

#[test]
fn shaders_pick_mip_levels_by_derivatives_and_by_texture_lod() {
    let mut c = context(4, 4);
    mipmapped(&mut c, 1, 0x2700);
    use_program(&mut c, "", "uniform sampler2D s; void main() { gl_FragColor = texture2D(s, gl_TexCoord[0].xy); }");
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 1, 1), [255, 0, 0]);
    quad(&mut c, 0.0, 0.0, 1.0, 1.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255]);
    use_program(&mut c, "", "uniform sampler2D s; void main() { gl_FragColor = texture2DLod(s, gl_TexCoord[0].xy, 1.0); }");
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 1, 1), [0, 255, 0]);
}

#[test]
fn derivatives_follow_the_screen_axes() {
    let mut c = context(4, 4);
    // gl_FragCoord grows by one a pixel in x and in y (upwards).
    use_program(&mut c, "", "void main() { gl_FragColor = vec4(dFdx(gl_FragCoord.x) * 0.5, dFdy(gl_FragCoord.y) * 0.25, fwidth(gl_FragCoord.xy).x * 0.125 + fwidth(gl_FragCoord.y) * 0.25, 1.0); }");
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 1, 2), [128, 64, 96]);
    // And a varying's: s grows by a quarter a pixel, t falls by one.
    use_program(&mut c, "", "void main() { gl_FragColor = vec4(dFdx(gl_TexCoord[0].s) * 2.0, -dFdy(gl_TexCoord[0].t) * 0.5, 0.0, 1.0); }");
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y, s, t) in [(0.0, 0.0, 0.0, 4.0), (4.0, 0.0, 1.0, 4.0), (4.0, 4.0, 1.0, 0.0), (0.0, 4.0, 0.0, 0.0)] {
        c.command(Cmd::TexCoord([s, t, 0.0, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    assert_eq!(rgb(&c, 2, 1), [128, 128, 0]);
}

#[test]
fn a_sampler_object_overrides_the_textures_own_filters() {
    let mut c = context(4, 4);
    mipmapped(&mut c, 1, 0x2600); // GL_NEAREST: the base level only
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [GL_REPLACE as f32, 0.0, 0.0, 0.0]));
    quad(&mut c, 0.0, 0.0, 1.0, 1.0);
    assert_eq!(rgb(&c, 0, 0), [255, 0, 0]);
    let mut params = SamplerParams::default();
    assert!(params.set(0x2801, [0x2700 as f32, 0.0, 0.0, 0.0]));
    assert!(params.set(0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.objects.samplers.insert(9, params);
    c.unit_samplers[0] = 9;
    quad(&mut c, 0.0, 0.0, 1.0, 1.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255]);
    // The texture's own parameters are left as they were.
    assert_eq!(c.textures[&1].min_filter, 0x2600);
    assert!(c.textures[&1].sampler_object.is_none());
    // In a shader too: the sampler's mipmapped filter makes it take
    // derivatives though the texture's own filter has no levels.
    use_program(&mut c, "", "uniform sampler2D s; void main() { gl_FragColor = texture2D(s, gl_TexCoord[0].xy); }");
    quad(&mut c, 0.0, 0.0, 1.0, 1.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255]);
    c.unit_samplers[0] = 0;
    quad(&mut c, 0.0, 0.0, 1.0, 1.0);
    assert_eq!(rgb(&c, 0, 0), [255, 0, 0]);
}

/// Framebuffer 1 with 2x2 textures 5 and 6 as colour attachments 0 and 1.
fn two_targets(c: &mut Context) {
    for name in [5, 6] {
        c.command(Cmd::BindTexture(name));
        c.command(Cmd::TexImage(0, 2, 2, vec![0; 4]));
    }
    c.attach(1, 0x8CE0, Attachment::Texture(5, 0));
    c.attach(1, 0x8CE1, Attachment::Texture(6, 0));
    c.bind_draw_framebuffer(1);
    c.command(Cmd::DrawBuffers(vec![0x8CE0, 0x8CE1]));
}

#[test]
fn fragment_outputs_go_to_their_draw_buffers() {
    let mut c = context(2, 2);
    two_targets(&mut c);
    use_program(&mut c, "", "#version 330\nlayout(location = 0) out vec4 a;\nlayout(location = 1) out vec4 b;\nvoid main() { a = vec4(1.0, 0.0, 0.0, 1.0); b = vec4(0.0, 1.0, 0.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    c.bind_draw_framebuffer(0);
    assert!(c.textures[&5].texels.iter().all(|&t| t == RED));
    assert!(c.textures[&6].texels.iter().all(|&t| t == GREEN));
}

#[test]
fn gl_frag_data_writes_each_buffer_and_gl_frag_color_all() {
    let mut c = context(2, 2);
    two_targets(&mut c);
    use_program(&mut c, "", "void main() { gl_FragData[0] = vec4(0.0, 0.0, 1.0, 1.0); gl_FragData[1] = vec4(1.0, 0.0, 0.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    use_program(&mut c, "", "void main() { gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 1.0, 1.0);
    c.bind_draw_framebuffer(0);
    // Texture rows are bottom first: texel 0 is the quad's corner.
    assert_eq!(c.textures[&5].texels, vec![GREEN, BLUE, BLUE, BLUE]);
    assert_eq!(c.textures[&6].texels, vec![GREEN, RED, RED, RED]);
    // A clear clears every draw buffer.
    c.bind_draw_framebuffer(1);
    c.command(Cmd::ClearColor(WHITE));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.bind_draw_framebuffer(0);
    assert!(c.textures[&6].texels.iter().all(|&t| t == 0xFFFF_FFFF));
}

#[test]
fn a_draw_buffer_can_route_an_output_elsewhere_or_nowhere() {
    let mut c = context(2, 2);
    two_targets(&mut c);
    c.command(Cmd::DrawBuffers(vec![0, 0x8CE0])); // output 1 into attachment 0
    use_program(&mut c, "", "#version 330\nlayout(location = 0) out vec4 a;\nlayout(location = 1) out vec4 b;\nvoid main() { a = vec4(1.0, 0.0, 0.0, 1.0); b = vec4(0.0, 0.0, 1.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    c.bind_draw_framebuffer(0);
    assert!(c.textures[&5].texels.iter().all(|&t| t == BLUE));
    assert!(c.textures[&6].texels.iter().all(|&t| t == 0));
}

#[test]
fn drawing_into_a_cube_face_and_a_float_texture() {
    let mut c = context(2, 2);
    c.command(Cmd::BindTextureTo(0x8513, 3));
    for face in 0..6 {
        upload(&mut c, 0x8515 + face, 0x8058, [2, 2, 1], vec![0; 4], None);
    }
    c.command(Cmd::BindTexture(7));
    upload(&mut c, GL_TEXTURE_2D, 0x881A, [2, 2, 1], vec![0; 4], Some(vec![[0.0; 4]; 4])); // RGBA16F
    c.attach(1, 0x8CE0, Attachment::Layer(3, 0, 4)); // +Z
    c.attach(1, 0x8CE1, Attachment::Texture(7, 0));
    c.bind_draw_framebuffer(1);
    c.command(Cmd::DrawBuffers(vec![0x8CE0, 0x8CE1]));
    use_program(&mut c, "", "void main() { gl_FragData[0] = vec4(1.0, 0.0, 0.0, 1.0); gl_FragData[1] = vec4(4.0, 0.5, -1.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    c.bind_draw_framebuffer(0);
    let cube = &c.textures[&3];
    assert_eq!(cube.slice(0, 4).2, &[RED; 4]);
    assert_eq!(cube.slice(0, 0).2, &[0; 4]);
    assert_eq!(c.textures[&7].floats.as_ref().unwrap()[0], [4.0, 0.5, -1.0, 1.0]);
}

#[test]
fn occlusion_queries_count_samples_and_conditional_render_skips() {
    let mut c = context(4, 4);
    c.objects.queries.insert(1, Query::default());
    c.active_queries.insert(0x8914, 1); // GL_SAMPLES_PASSED
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    c.active_queries.clear();
    assert_eq!(c.objects.queries[&1].result, 4);
    // A query that passed nothing: draws under it are skipped.
    c.objects.queries.insert(2, Query::default());
    c.conditional = Some(2);
    c.command(Cmd::Color([1.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Begin(GL_QUADS));
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    assert_eq!(rgb(&c, 3, 3), [0, 0, 0]);
    c.conditional = Some(1);
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 3, 3), [255, 255, 255]);
}

#[test]
fn generated_mipmaps_keep_layers_apart() {
    let mut c = context(2, 2);
    c.command(Cmd::BindTextureTo(0x8C1A, 5));
    upload(&mut c, 0x8C1A, 0x8058, [2, 2, 2], [vec![RED; 4], vec![BLUE; 4]].concat(), None);
    c.generate_mipmap_of(5);
    let t = &c.textures[&5];
    assert_eq!(t.level_count(), 2);
    assert_eq!(t.slice(1, 0).2, &[RED]);
    assert_eq!(t.slice(1, 1).2, &[BLUE]);
}

#[test]
fn sub_images_land_in_layers_and_faces() {
    let mut c = context(2, 2);
    c.command(Cmd::BindTextureTo(0x806F, 4));
    upload(&mut c, 0x806F, 0x8058, [2, 1, 2], vec![0; 4], None);
    let up = TexUpload { target: 0x806F, level: 0, internal: 0, size: [1, 1, 1], offset: Some([1, 0, 1]), texels: vec![GREEN], floats: None, border: 0, stencil: None };
    c.command(Cmd::TexUpload(Box::new(up)));
    assert_eq!(c.textures[&4].texels, vec![0, 0, 0, GREEN]);
    // Out of range: GL_INVALID_VALUE.
    let up = TexUpload { target: 0x806F, level: 0, internal: 0, size: [1, 1, 1], offset: Some([0, 0, 2]), texels: vec![GREEN], floats: None, border: 0, stencil: None };
    c.command(Cmd::TexUpload(Box::new(up)));
    assert_eq!(c.error, GL_INVALID_VALUE);
}

// glPixelMap's colour and stencil maps, glCopyTexSubImage3D and
// multisample textures (#175).

use super::pixels::{PixelMaps, GL_MAP_COLOR, GL_MAP_STENCIL, GL_PIXEL_MAP_I_TO_I, GL_PIXEL_MAP_R_TO_R, GL_PIXEL_MAP_S_TO_S};

const GL_PIXEL_MAP_I_TO_R: u32 = 0x0C72;
const GL_PIXEL_MAP_I_TO_A: u32 = 0x0C75;
const GL_PIXEL_MAP_B_TO_B: u32 = 0x0C78;

/// A map of `n` entries from `first` to `last`.
fn ramp(n: usize, first: f32, last: f32) -> Vec<f32> {
    (0..n).map(|i| first + (last - first) * i as f32 / (n - 1).max(1) as f32).collect()
}

#[test]
fn draw_pixels_goes_through_the_colour_maps_when_map_color_is_on() {
    let mut c = context(4, 4);
    // Red inverted, blue all one.
    c.command(Cmd::PixelMap(GL_PIXEL_MAP_R_TO_R, ramp(256, 1.0, 0.0)));
    c.command(Cmd::PixelMap(GL_PIXEL_MAP_B_TO_B, vec![1.0]));
    c.command(Cmd::WindowPos([0.0, 0.0, 0.0]));
    c.command(Cmd::DrawPixels(1, 1, vec![0xFF40_8000]));
    assert_eq!(rgb(&c, 0, 0), [0x40, 0x80, 0], "the maps wait for GL_MAP_COLOR");
    c.command(Cmd::PixelTransfer(GL_MAP_COLOR, 1.0));
    c.command(Cmd::WindowPos([1.0, 0.0, 0.0]));
    c.command(Cmd::DrawPixels(1, 1, vec![0xFF40_8000]));
    // Green's map is the default one entry of 0.
    assert_eq!(rgb(&c, 1, 0), [0xBF, 0, 0xFF]);
}

#[test]
fn colour_maps_come_after_scale_and_bias() {
    let mut c = context(4, 4);
    c.command(Cmd::PixelMap(GL_PIXEL_MAP_R_TO_R, vec![0.0, 0.25, 0.5, 1.0]));
    for map in [0x0C77, 0x0C78, 0x0C79] {
        c.command(Cmd::PixelMap(map, vec![0.0, 1.0]));
    }
    c.command(Cmd::PixelTransfer(GL_MAP_COLOR, 1.0));
    // Red 0.4 scaled to 0.8: entry round(0.8 * 3) = 2, a half.
    c.command(Cmd::PixelTransfer(0x0D14, 2.0));
    c.command(Cmd::WindowPos([0.0, 0.0, 0.0]));
    c.command(Cmd::DrawPixels(1, 1, vec![0xFF66_FF00]));
    assert_eq!(rgb(&c, 0, 0), [128, 255, 0]);
    // glCopyPixels goes through them too.
    c.command(Cmd::PixelTransfer(0x0D14, 1.0));
    c.command(Cmd::WindowPos([2.0, 2.0, 0.0]));
    c.command(Cmd::CopyPixels(0, 0, 1, 1, 0x1800));
    // Red 0.5 is entry round(1.5) = 2: a half again.
    assert_eq!(rgb(&c, 2, 2), [128, 255, 0]);
}

#[test]
fn colour_indices_draw_through_the_index_to_rgba_maps() {
    let mut c = context(4, 4);
    c.command(Cmd::PixelMap(GL_PIXEL_MAP_I_TO_R, vec![0.0, 1.0, 0.0, 0.5]));
    c.command(Cmd::PixelMap(0x0C73, vec![0.0, 0.0, 1.0, 0.5]));
    c.command(Cmd::PixelMap(0x0C74, vec![1.0, 0.0, 0.0, 0.5]));
    c.command(Cmd::PixelMap(GL_PIXEL_MAP_I_TO_A, vec![1.0; 4]));
    c.command(Cmd::WindowPos([0.0, 0.0, 0.0]));
    // Indices past the map wrap (5 is 1).
    c.command(Cmd::DrawIndices(false, 3, 1, vec![0, 5, 2]));
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255]);
    assert_eq!(rgb(&c, 1, 0), [255, 0, 0]);
    assert_eq!(rgb(&c, 2, 0), [0, 255, 0]);
    // The shift and offset come first: 1 shifted is 2, offset 3.
    c.command(Cmd::PixelTransfer(0x0D12, 1.0)); // GL_INDEX_SHIFT
    c.command(Cmd::PixelTransfer(0x0D13, 1.0)); // GL_INDEX_OFFSET
    c.command(Cmd::WindowPos([0.0, 1.0, 0.0]));
    c.command(Cmd::DrawIndices(false, 1, 1, vec![1]));
    assert_eq!(rgb(&c, 0, 1), [128, 128, 128]);
}

#[test]
fn stencil_indices_go_through_s_to_s_when_map_stencil_is_on() {
    let mut c = context(4, 4);
    c.ensure_stencil();
    let stencil = |c: &Context, x: u32, y: u32| c.stencil[((3 - y) * 4 + x) as usize];
    c.command(Cmd::PixelMap(GL_PIXEL_MAP_S_TO_S, vec![7.0, 6.0, 5.0, 4.0]));
    c.command(Cmd::WindowPos([0.0, 0.0, 0.0]));
    c.command(Cmd::DrawIndices(true, 2, 1, vec![1, 2]));
    assert_eq!([stencil(&c, 0, 0), stencil(&c, 1, 0)], [1, 2]);
    c.command(Cmd::PixelTransfer(GL_MAP_STENCIL, 1.0));
    c.command(Cmd::WindowPos([0.0, 1.0, 0.0]));
    c.command(Cmd::DrawIndices(true, 2, 1, vec![1, 2]));
    assert_eq!([stencil(&c, 0, 1), stencil(&c, 1, 1)], [6, 5]);
    // glCopyPixels of the stencil: 6 is entry 6 & 3 = 2, so 5.
    c.command(Cmd::WindowPos([3.0, 3.0, 0.0]));
    c.command(Cmd::CopyPixels(0, 1, 1, 1, 0x1802));
    assert_eq!(stencil(&c, 3, 3), 5);
    // The stencil write mask holds.
    c.command(Cmd::StencilMask(0x0408, 0x1));
    c.command(Cmd::PixelTransfer(GL_MAP_STENCIL, 0.0));
    c.command(Cmd::WindowPos([2.0, 0.0, 0.0]));
    c.command(Cmd::DrawIndices(true, 1, 1, vec![0xFF]));
    assert_eq!(stencil(&c, 2, 0), 1);
}

#[test]
fn pixel_maps_check_their_sizes_and_clamp_colours() {
    let mut m = PixelMaps::default();
    assert_eq!(m.get(GL_PIXEL_MAP_I_TO_I), Some(&[0.0][..]));
    // Index maps a power of two long; colour maps any length.
    assert_eq!(m.set(GL_PIXEL_MAP_I_TO_I, &[1.0, 2.0, 3.0]), Err(GL_INVALID_VALUE));
    assert_eq!(m.set(GL_PIXEL_MAP_R_TO_R, &[0.0, 0.5, 1.0]), Ok(()));
    assert_eq!(m.set(GL_PIXEL_MAP_R_TO_R, &[]), Err(GL_INVALID_VALUE));
    assert_eq!(m.set(GL_PIXEL_MAP_R_TO_R, &[0.5; 257]), Err(GL_INVALID_VALUE));
    assert_eq!(m.set(0x0C7A, &[0.5]), Err(GL_INVALID_ENUM));
    assert_eq!(m.set(GL_PIXEL_MAP_I_TO_R, &[2.0, -1.0]), Ok(()));
    assert_eq!(m.get(GL_PIXEL_MAP_I_TO_R), Some(&[1.0, 0.0][..]));
    // Index maps keep their values.
    assert_eq!(m.set(GL_PIXEL_MAP_S_TO_S, &[300.0, 2.0]), Ok(()));
    assert_eq!(m.get(GL_PIXEL_MAP_S_TO_S), Some(&[300.0, 2.0][..]));
    // A three-entry colour map: 0.3 is entry round(0.6) = 1.
    assert_eq!(m.color(0, 0.3), 0.5);
}

#[test]
fn pixel_maps_are_set_read_and_applied_through_the_api() {
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let thread = memory.current_thread();
    let mut c = context(4, 4);
    c.command(Cmd::ClearColor([0.25, 0.5, 1.0, 1.0]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    super::api::make_current(&ctx, thread, c);
    let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]| {
        super::api::call(&ctx, memory, name, args, true);
    };
    let at = 0x0060_0000u32;
    // glPixelMapuiv: colours as fractions of 2^32 - 1.
    let words: Vec<u8> = [0u32, u32::MAX].iter().flat_map(|w| w.to_le_bytes()).collect();
    memory.write_bytes(at, &words).unwrap();
    call(&mut memory, "glPixelMapuiv", &[0x0C77, 2, at as u64]); // G_TO_G
    // glPixelMapusv: R_TO_R inverted.
    let shorts: Vec<u8> = [65535u16, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    memory.write_bytes(at, &shorts).unwrap();
    call(&mut memory, "glPixelMapusv", &[0x0C76, 2, at as u64]);
    call(&mut memory, "glGetPixelMapfv", &[0x0C77, at as u64]);
    let want: Vec<u8> = [0.0f32, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(memory.read_bytes(at, 8).unwrap(), want);
    call(&mut memory, "glGetPixelMapuiv", &[0x0C76, at as u64]);
    assert_eq!(memory.read_u32(at), Some(u32::MAX));
    // GL_PIXEL_MAP_R_TO_R_SIZE.
    call(&mut memory, "glGetIntegerv", &[0x0CB6, at as u64]);
    assert_eq!(memory.read_u32(at), Some(2));
    // glReadPixels goes through the maps once GL_MAP_COLOR is on: red
    // 0.25 is entry 0 (one), green 0.5 entry 1 (one), blue's map is the
    // default (zero).
    call(&mut memory, "glPixelTransferi", &[u64::from(GL_MAP_COLOR), 1]);
    call(&mut memory, "glReadPixels", &[0, 0, 1, 1, 0x1908, 0x1401, at as u64]);
    assert_eq!(memory.read_bytes(at, 3).unwrap(), [255, 255, 0]);
    // A stencil read through S_TO_S.
    let maps: Vec<u8> = [9u32, 8].iter().flat_map(|w| w.to_le_bytes()).collect();
    memory.write_bytes(at, &maps).unwrap();
    call(&mut memory, "glPixelMapuiv", &[u64::from(GL_PIXEL_MAP_S_TO_S), 2, at as u64]);
    call(&mut memory, "glPixelTransferi", &[u64::from(GL_MAP_STENCIL), 1]);
    call(&mut memory, "glReadPixels", &[0, 0, 1, 1, 0x1901, 0x1401, at as u64]);
    assert_eq!(memory.read_bytes(at, 1).unwrap(), [9]);
    // glDrawPixels of GL_STENCIL_INDEX bytes: 1 is entry 1, 8.
    call(&mut memory, "glWindowPos2i", &[0, 0]);
    memory.write_bytes(at, &[1]).unwrap();
    call(&mut memory, "glDrawPixels", &[1, 1, 0x1901, 0x1401, at as u64]);
    let s = super::api::with_current(&ctx, thread, |c, _| c.stencil[12]).unwrap();
    assert_eq!(s, 8);
}

/// A texture of `target` bound as `name`, `w` x `h` x `layers`, blue.
fn layered(c: &mut Context, target: u32, name: u32, w: u32, h: u32, layers: u32) {
    c.command(Cmd::BindTextureTo(target, name));
    upload(c, target, 0x8058, [w, h, layers], vec![BLUE; (w * h * layers) as usize], None);
}

#[test]
fn copy_tex_sub_image_3d_copies_into_a_slice_or_a_layer() {
    let mut c = context(4, 4);
    c.command(Cmd::ClearColor([1.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    // A 3D texture's slice 1, at texel (1, 0), 2 x 1 of the window.
    layered(&mut c, 0x806F, 4, 4, 2, 3);
    c.copy_to_target(0x806F, 0, None, Some([1, 0, 1]), 0, 0, 2, 1, 0);
    let t = &c.textures[&4];
    let slice = |layer: usize| t.texels[layer * 8..layer * 8 + 8].to_vec();
    assert_eq!(slice(0), vec![BLUE; 8]);
    assert_eq!(slice(1), vec![BLUE, RED, RED, BLUE, BLUE, BLUE, BLUE, BLUE]);
    assert_eq!(slice(2), vec![BLUE; 8]);
    // A 2D array's layer 2.
    layered(&mut c, 0x8C1A, 5, 2, 2, 3);
    c.copy_to_target(0x8C1A, 0, None, Some([0, 0, 2]), 0, 0, 2, 2, 0);
    assert_eq!(c.textures[&5].texels[8..], [RED; 4]);
    assert_eq!(c.textures[&5].texels[..8], [BLUE; 8]);
    // Past its layers: GL_INVALID_VALUE.
    c.copy_to_target(0x8C1A, 0, None, Some([0, 0, 3]), 0, 0, 2, 2, 0);
    assert_eq!(c.take_error(), GL_INVALID_VALUE);
    // No texture bound: GL_INVALID_OPERATION.
    c.command(Cmd::BindTextureTo(0x806F, 0));
    c.copy_to_target(0x806F, 0, None, Some([0, 0, 0]), 0, 0, 1, 1, 0);
    assert_eq!(c.take_error(), GL_INVALID_OPERATION);
}

#[test]
fn copy_tex_image_2d_fills_a_cube_maps_face() {
    let mut c = context(2, 2);
    c.command(Cmd::ClearColor([0.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.command(Cmd::BindTextureTo(0x8513, 3));
    for face in 0..6 {
        upload(&mut c, 0x8515 + face, 0x1908, [2, 2, 1], vec![BLUE; 4], None);
    }
    // glCopyTexSubImage2D of -Y (face 3), and glCopyTexImage2D of +Z.
    c.copy_to_target(0x8518, 0, None, Some([0, 0, 0]), 0, 0, 2, 2, 0);
    c.copy_to_target(0x8519, 0, Some(0x1908), None, 0, 0, 2, 2, 0);
    let t = &c.textures[&3];
    assert_eq!(t.slice(0, 3).2, [GREEN; 4]);
    assert_eq!(t.slice(0, 4).2, [GREEN; 4]);
    assert_eq!(t.slice(0, 2).2, [BLUE; 4]);
    assert!(c.textures.get(&0).is_none(), "GL_TEXTURE_2D left alone");
}

#[test]
fn multisample_textures_keep_a_sample_and_check_their_counts() {
    use super::textures::{multisample_upload, GL_TEXTURE_2D_MULTISAMPLE, GL_TEXTURE_2D_MULTISAMPLE_ARRAY, MAX_SAMPLES};
    let mut t = Texture::default();
    assert_eq!(multisample_upload(&mut t, GL_TEXTURE_2D_MULTISAMPLE, 4, 0x8058, [3, 2, 1], true), Ok(()));
    assert_eq!((t.width, t.height, t.samples, t.texels.len()), (3, 2, 4, 6));
    assert_eq!(multisample_upload(&mut t, GL_TEXTURE_2D_MULTISAMPLE, MAX_SAMPLES + 1, 0x8058, [3, 2, 1], true), Err(GL_INVALID_OPERATION));
    assert_eq!(multisample_upload(&mut t, GL_TEXTURE_2D_MULTISAMPLE, 0, 0x8058, [3, 2, 1], true), Err(GL_INVALID_VALUE));
    let mut a = Texture { target: GL_TEXTURE_2D_MULTISAMPLE_ARRAY, ..Texture::default() };
    assert_eq!(multisample_upload(&mut a, GL_TEXTURE_2D_MULTISAMPLE_ARRAY, 2, 0x8814, [2, 2, 3], false), Ok(()));
    assert_eq!((a.layers_of(0), a.samples, a.fixed_samples, a.floats.as_ref().map(Vec::len)), (3, 2, false, Some(12)));
    // #351: past the advertised sizes, or more samples than may be made.
    assert_eq!(multisample_upload(&mut t, GL_TEXTURE_2D_MULTISAMPLE, 4, 0x8058, [16384, 16384, 1], true), Err(GL_INVALID_VALUE));
    assert_eq!(multisample_upload(&mut a, GL_TEXTURE_2D_MULTISAMPLE_ARRAY, 4, 0x8058, [4096, 4096, 2048], true), Err(GL_INVALID_VALUE));
    assert_eq!(multisample_upload(&mut a, GL_TEXTURE_2D_MULTISAMPLE_ARRAY, 4, 0x8058, [4096, 4096, 256], true), Err(GL_OUT_OF_MEMORY));
}

#[test]
fn a_multisample_texture_is_drawn_into_fetched_by_sample_and_resolved() {
    use super::textures::{multisample_upload, GL_TEXTURE_2D_MULTISAMPLE};
    let mut c = context(2, 2);
    c.command(Cmd::BindTextureTo(GL_TEXTURE_2D_MULTISAMPLE, 5));
    let t = c.textures.get_mut(&5).unwrap();
    multisample_upload(t, GL_TEXTURE_2D_MULTISAMPLE, 4, 0x8058, [2, 2, 1], true).unwrap();
    // Drawn into through a framebuffer object.
    c.attach(1, 0x8CE0, Attachment::Texture(5, 0));
    c.bind_draw_framebuffer(1);
    use_program(&mut c, "", "#version 330\nout vec4 o; void main() { o = vec4(0.0, 1.0, 0.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 1.0, 2.0);
    c.bind_draw_framebuffer(0);
    assert_eq!(c.textures[&5].texels, vec![GREEN, 0, GREEN, 0]);
    // texelFetch of any sample reads it; textureSize has no level.
    let fs = "#version 330\nuniform sampler2DMS s; out vec4 o;\nvoid main() { ivec2 n = textureSize(s); o = texelFetch(s, ivec2(0, 1), 3) * float(n.x * n.y) / 4.0; }";
    use_program(&mut c, "", fs);
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 1, 1), [0, 255, 0]);
    // Resolved by a blit into the window.
    c.command(Cmd::ClearColor([0.0; 4]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    c.read_framebuffer = 1;
    c.blit([0, 0, 2, 2], [0, 0, 2, 2], GL_COLOR_BUFFER_BIT);
    assert_eq!(rgb(&c, 0, 0), [0, 255, 0]);
    assert_eq!(rgb(&c, 1, 0), [0, 0, 0]);
}

/// GL_TEXTURE_BASE_LEVEL and GL_TEXTURE_MAX_LEVEL (#241).
fn levels_from(c: &mut Context, base: u32, max: Option<u32>) {
    c.command(Cmd::TexParameter(0x813C, [base as f32, 0.0, 0.0, 0.0]));
    if let Some(max) = max {
        c.command(Cmd::TexParameter(0x813D, [max as f32, 0.0, 0.0, 0.0]));
    }
}

#[test]
fn the_base_level_is_where_sampling_starts() {
    for (min_filter, what) in [(0x2700, "mipmapped"), (0x2600, "no mipmaps")] {
        let mut c = context(4, 4);
        mipmapped(&mut c, 1, min_filter);
        levels_from(&mut c, 1, None);
        c.command(Cmd::Enable(GL_TEXTURE_2D, true));
        c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [GL_REPLACE as f32, 0.0, 0.0, 0.0]));
        // Level 1 (2x2) magnified, then a texel a pixel: green.
        quad(&mut c, 0.0, 0.0, 4.0, 4.0);
        assert_eq!(rgb(&c, 1, 1), [0, 255, 0], "{what}: magnified");
        quad(&mut c, 0.0, 0.0, 2.0, 2.0);
        assert_eq!(rgb(&c, 0, 0), [0, 255, 0], "{what}: a texel a pixel of the base level");
        // Two texels of the base level a pixel: its next level, blue
        // (mipmapped), else the base level still.
        quad(&mut c, 0.0, 0.0, 1.0, 1.0);
        let expected = if min_filter == 0x2700 { [0, 0, 255] } else { [0, 255, 0] };
        assert_eq!(rgb(&c, 0, 0), expected, "{what}: minified");
    }
}

#[test]
fn the_max_level_bounds_the_levels_past_the_base() {
    let mut c = context(4, 4);
    mipmapped(&mut c, 1, 0x2700);
    levels_from(&mut c, 1, Some(1));
    assert_eq!(c.textures[&1].level_count(), 1);
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [GL_REPLACE as f32, 0.0, 0.0, 0.0]));
    quad(&mut c, 0.0, 0.0, 1.0, 1.0);
    assert_eq!(rgb(&c, 0, 0), [0, 255, 0]);
}

#[test]
fn a_base_level_with_no_image_samples_black() {
    let mut c = context(2, 2);
    mipmapped(&mut c, 1, 0x2700);
    levels_from(&mut c, 5, None);
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    c.command(Cmd::TexEnv(GL_TEXTURE_ENV_MODE, [GL_REPLACE as f32, 0.0, 0.0, 0.0]));
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 0]);
}

#[test]
fn shaders_fetch_size_and_lod_from_the_base_level() {
    let mut c = context(4, 4);
    mipmapped(&mut c, 1, 0x2700);
    levels_from(&mut c, 1, None);
    use_program(&mut c, "", "#version 130\nuniform sampler2D s; void main() { gl_FragColor = texelFetch(s, ivec2(1, 1), 0); }");
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 1, 1), [0, 255, 0], "texelFetch of level 0 is the base level");
    use_program(&mut c, "", "#version 130\nuniform sampler2D s; void main() { gl_FragColor = texelFetch(s, ivec2(0, 0), 1); }");
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 1, 1), [0, 0, 255], "and level 1 the one past it");
    // The base level's size, and the levels from it (two).
    use_program(&mut c, "", "#version 130\nuniform sampler2D s; void main() { gl_FragColor = vec4(float(textureSize(s, 0).x) / 4.0, float(textureSize(s, 1).x) / 4.0, 0.0, 1.0); }");
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 1, 1), [128, 64, 0]);
    assert_eq!(c.textures[&1].size_of(0)[3], 2.0);
    use_program(&mut c, "", "uniform sampler2D s; void main() { gl_FragColor = texture2DLod(s, gl_TexCoord[0].xy, 1.0); }");
    quad(&mut c, 0.0, 0.0, 4.0, 4.0);
    assert_eq!(rgb(&c, 1, 1), [0, 0, 255], "textureLod 1: a level past the base");
}

#[test]
fn generated_mipmaps_start_at_the_base_level() {
    let mut c = context(2, 2);
    c.command(Cmd::BindTexture(1));
    c.command(Cmd::TexImage(0, 4, 4, vec![RED; 16]));
    c.command(Cmd::TexImage(1, 2, 2, vec![GREEN; 4]));
    levels_from(&mut c, 1, None);
    c.generate_mipmap();
    let t = &c.textures[&1];
    assert_eq!(t.level(0), (4, 4, &[RED; 16][..]), "below the base: kept");
    assert_eq!(t.level(1), (2, 2, &[GREEN; 4][..]));
    assert_eq!(t.level(2), (1, 1, &[GREEN][..]), "from the base level's green");
    assert_eq!(t.level_count(), 2);
}

/// Where the groups of a `size` block of `format` and `kind` lie under
/// the default unpack modes.
fn tight(size: [u32; 3], format: u32, kind: u32) -> super::packing::Layout {
    super::packing::layout(&super::packing::PixelStore::default(), size, format, kind, false)
}

#[test]
fn texture_grad_picks_mip_levels_by_its_gradients_not_the_screens() {
    // 4x4 red, 2x2 green, 1x1 blue, GL_NEAREST_MIPMAP_NEAREST.
    // Drawn 4x4 (screen derivatives pick level 0, red), explicit gradients
    // of (0.5, 0) span 2 texels -> level 1 (green); (0, 1.0) -> level 2 (blue).
    for by_fragment in [false, true] {
        super::shading::FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
        let mut c = context(4, 4);
        mipmapped(&mut c, 1, 0x2700);
        use_program(&mut c, "", "#version 130\nuniform sampler2D s; void main() { gl_FragColor = textureGrad(s, gl_TexCoord[0].xy, vec2(0.5, 0.0), vec2(0.0, 0.25)); }");
        quad(&mut c, 0.0, 0.0, 4.0, 4.0);
        assert_eq!(rgb(&c, 1, 1), [0, 255, 0], "by_fragment={by_fragment}: textureGrad level 1");
        use_program(&mut c, "", "uniform sampler2D s; void main() { gl_FragColor = texture2DGradARB(s, gl_TexCoord[0].xy, vec2(0.0, 0.0), vec2(0.0, 1.0)); }");
        quad(&mut c, 0.0, 0.0, 4.0, 4.0);
        assert_eq!(rgb(&c, 1, 1), [0, 0, 255], "by_fragment={by_fragment}: texture2DGradARB level 2");
        // Drawn 1x1 (screen derivatives would pick level 2, blue), zero
        // explicit gradients pick level 0 (red).
        use_program(&mut c, "", "#version 130\nuniform sampler2D s; void main() { gl_FragColor = textureGrad(s, gl_TexCoord[0].xy, vec2(0.0), vec2(0.0)); }");
        quad(&mut c, 0.0, 0.0, 1.0, 1.0);
        assert_eq!(rgb(&c, 0, 0), [255, 0, 0], "by_fragment={by_fragment}: zero gradients level 0");
        // And in a vertex shader (four vertices at a time and one by one),
        // where screen derivatives are 0.
        use_program(
            &mut c,
            "#version 130\nuniform sampler2D s; out vec4 v; void main() { v = textureGrad(s, vec2(0.5), vec2(0.5, 0.0), vec2(0.0)); gl_Position = ftransform(); }",
            "#version 130\nin vec4 v; void main() { gl_FragColor = v; }",
        );
        quad(&mut c, 0.0, 0.0, 4.0, 4.0);
        assert_eq!(rgb(&c, 2, 2), [0, 255, 0], "by_fragment={by_fragment}: vertex shader textureGrad");
        super::shading::FRAGMENT_AT_A_TIME.with(|f| f.set(false));
    }

    // 3D, cube, 2D array and shadow textures with explicit gradients.
    let mut c = context(2, 2);
    c.command(Cmd::BindTextureTo(0x806F, 2));
    c.command(Cmd::TexUpload(Box::new(TexUpload { target: 0x806F, level: 0, internal: 0x8058, size: [2, 2, 2], offset: None, texels: vec![RED; 8], floats: None, border: 0, stencil: None })));
    c.command(Cmd::TexUpload(Box::new(TexUpload { target: 0x806F, level: 1, internal: 0x8058, size: [1, 1, 1], offset: None, texels: vec![GREEN], floats: None, border: 0, stencil: None })));
    c.command(Cmd::TexParameterOf(0x806F, 0x2801, [0x2700 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameterOf(0x806F, 0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    use_program(&mut c, "", "uniform sampler3D s; void main() { gl_FragColor = texture3DGradARB(s, vec3(0.5), vec3(0.0, 0.0, 1.0), vec3(0.0)); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [0, 255, 0], "3D gradient along r");

    c.command(Cmd::BindTextureTo(0x8513, 3));
    for face in 0..6 {
        c.command(Cmd::TexUpload(Box::new(TexUpload { target: 0x8515 + face, level: 0, internal: 0x8058, size: [2, 2, 1], offset: None, texels: vec![RED; 4], floats: None, border: 0, stencil: None })));
        c.command(Cmd::TexUpload(Box::new(TexUpload { target: 0x8515 + face, level: 1, internal: 0x8058, size: [1, 1, 1], offset: None, texels: vec![BLUE], floats: None, border: 0, stencil: None })));
    }
    c.command(Cmd::TexParameterOf(0x8513, 0x2801, [0x2700 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameterOf(0x8513, 0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    use_program(&mut c, "", "uniform samplerCube s; void main() { gl_FragColor = textureCubeGradARB(s, vec3(1.0, 0.0, 0.0), vec3(0.0, 2.0, 0.0), vec3(0.0)); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255], "cube map gradient");

    c.command(Cmd::BindTextureTo(0x8C1A, 4));
    c.command(Cmd::TexUpload(Box::new(TexUpload { target: 0x8C1A, level: 0, internal: 0x8058, size: [2, 2, 2], offset: None, texels: [vec![RED; 4], vec![RED; 4]].concat(), floats: None, border: 0, stencil: None })));
    c.command(Cmd::TexUpload(Box::new(TexUpload { target: 0x8C1A, level: 1, internal: 0x8058, size: [1, 1, 2], offset: None, texels: vec![GREEN, BLUE], floats: None, border: 0, stencil: None })));
    c.command(Cmd::TexParameterOf(0x8C1A, 0x2801, [0x2700 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexParameterOf(0x8C1A, 0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    use_program(&mut c, "", "#version 330\nuniform sampler2DArray s; out vec4 o; void main() { o = textureGrad(s, vec3(0.5, 0.5, 1.0), vec2(1.0, 0.0), vec2(0.0)); }");
    quad(&mut c, 0.0, 0.0, 2.0, 2.0);
    assert_eq!(rgb(&c, 0, 0), [0, 0, 255], "2D array layer 1 mip 1");
}

#[test]
fn lod_grad_and_proj_offsets_match_the_same_texels_picked_by_hand() {
    // 8x8 base and 4x4 level 1, each texel holding a distinct colour.
    let level0: Vec<u32> = (0..64).map(|i| 0xFF00_0000 | ((i * 37) & 0xFF) << 16 | ((i * 73) & 0xFF) << 8 | ((i * 19) & 0xFF)).collect();
    let level1: Vec<u32> = (0..16).map(|i| 0xFF00_0000 | ((i * 53 + 11) & 0xFF) << 16 | ((i * 97 + 29) & 0xFF) << 8 | ((i * 41 + 7) & 0xFF)).collect();
    let render = |fs: &str, by_fragment: bool| -> Vec<u32> {
        super::shading::FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
        let mut c = context(16, 16);
        c.command(Cmd::BindTexture(1));
        c.command(Cmd::TexParameter(0x2801, [0x2700 as f32, 0.0, 0.0, 0.0])); // NEAREST_MIPMAP_NEAREST
        c.command(Cmd::TexParameter(0x2800, [0x2600 as f32, 0.0, 0.0, 0.0])); // NEAREST
        c.command(Cmd::TexImage(0, 8, 8, level0.clone()));
        c.command(Cmd::TexImage(1, 4, 4, level1.clone()));
        use_program(&mut c, "", fs);
        quad(&mut c, 0.0, 0.0, 16.0, 16.0);
        super::shading::FRAGMENT_AT_A_TIME.with(|f| f.set(false));
        c.color
    };
    let pairs = [
        (
            "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureLodOffset(s, gl_TexCoord[0].st, 1.0, ivec2(1, -2)); }",
            "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureLod(s, gl_TexCoord[0].st + vec2(1.0 / 4.0, -2.0 / 4.0), 1.0); }",
        ),
        (
            "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureGradOffset(s, gl_TexCoord[0].st, vec2(0.25, 0.0), vec2(0.0, 0.25), ivec2(-1, 2)); }",
            "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureLod(s, gl_TexCoord[0].st + vec2(-1.0 / 4.0, 2.0 / 4.0), 1.0); }",
        ),
        (
            "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureProjOffset(s, vec3(gl_TexCoord[0].st * 2.0, 2.0), ivec2(3, -1)); }",
            "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureLod(s, gl_TexCoord[0].st + vec2(3.0 / 8.0, -1.0 / 8.0), 0.0); }",
        ),
        (
            // On 16x16 pixels an 8x8 base has implicit lod -1; bias 2 lands on level 1 (4x4).
            "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureProjOffset(s, vec4(gl_TexCoord[0].st * 2.0, 0.0, 2.0), ivec2(2, 1), 2.0); }",
            "#version 330\nuniform sampler2D s; out vec4 o; void main() { o = textureLod(s, gl_TexCoord[0].st + vec2(2.0 / 4.0, 1.0 / 4.0), 1.0); }",
        ),
    ];
    for (offset_fs, hand_fs) in pairs {
        let want = render(hand_fs, true);
        assert_eq!(render(offset_fs, true), want, "{offset_fs}");
        assert_eq!(render(offset_fs, false), want, "{offset_fs}: a quad at a time");
    }
}

#[test]
fn texture_gather_returns_the_four_texels_in_opengl_order() {
    // 2x2 texture, bottom row first: (0,0) = 10, (1,0) = 20, (0,1) = 30, (1,1) = 40 in R,
    // plus distinct G (+100) and A (+200). At (0.5, 0.5): (x0,y1)=(0,1), (x1,y1)=(1,1), (x1,y0)=(1,0), (x0,y0)=(0,0).
    let pack = |r: u32, g: u32, b: u32, a: u32| a << 24 | r << 16 | g << 8 | b;
    let texels = vec![pack(10, 110, 0, 210), pack(20, 120, 0, 220), pack(30, 130, 0, 230), pack(40, 140, 0, 240)];
    for by_fragment in [false, true] {
        super::shading::FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
        let mut c = context(2, 2);
        c.command(Cmd::BindTexture(1));
        c.command(Cmd::TexImage(0, 2, 2, texels.clone()));
        use_program(&mut c, "", "#version 400\nuniform sampler2D s; out vec4 o; void main() { o = textureGather(s, vec2(0.5, 0.5)); }");
        quad(&mut c, 0.0, 0.0, 2.0, 2.0);
        assert_eq!(c.color[0], pack(30, 40, 20, 10), "by_fragment={by_fragment}: default red");

        use_program(&mut c, "", "#version 400\nuniform sampler2D s; out vec4 o; void main() { const int K = 1; o = textureGather(s, vec2(0.5, 0.5), K); }");
        quad(&mut c, 0.0, 0.0, 2.0, 2.0);
        assert_eq!(c.color[0], pack(130, 140, 120, 110), "by_fragment={by_fragment}: green via const int");

        use_program(&mut c, "", "#version 400\nuniform sampler2D s; out vec4 o; void main() { o = textureGatherOffset(s, vec2(0.5, 0.5), ivec2(1, 1), 3); }");
        quad(&mut c, 0.0, 0.0, 2.0, 2.0);
        // Repeating 2x2 shifted by (1, 1) swaps both axes: (1,0)=220, (0,0)=210, (0,1)=230, (1,1)=240.
        assert_eq!(c.color[0], pack(220, 210, 230, 240), "by_fragment={by_fragment}: offset alpha");

        // Shadow comparison on the same 2x2 texture (R = 10/255, 20/255, 30/255, 40/255) with GL_LEQUAL against 25/255:
        // (0,1)=30 >= 25 (1), (1,1)=40 >= 25 (1), (1,0)=20 < 25 (0), (0,0)=10 < 25 (0).
        c.command(Cmd::TexParameter(0x884C, [0x884E as f32, 0.0, 0.0, 0.0])); // GL_COMPARE_REF_TO_TEXTURE
        c.command(Cmd::TexParameter(0x884D, [0x0203 as f32, 0.0, 0.0, 0.0])); // GL_LEQUAL
        use_program(&mut c, "", "#version 400\nuniform sampler2DShadow s; out vec4 o; void main() { o = textureGather(s, vec2(0.5, 0.5), 25.0 / 255.0); }");
        quad(&mut c, 0.0, 0.0, 2.0, 2.0);
        assert_eq!(c.color[0], pack(255, 255, 0, 0), "by_fragment={by_fragment}: shadow gather");

        // 2D array and integer textures too.
        c.command(Cmd::BindTextureTo(0x8C1A, 2));
        upload(
            &mut c,
            0x8C1A,
            0x8058,
            [2, 2, 2],
            [vec![0; 4], texels.clone()].concat(),
            None,
        );
        use_program(&mut c, "", "#version 400\nuniform sampler2DArray s; out vec4 o; void main() { o = textureGather(s, vec3(0.5, 0.5, 1.0), 0); }");
        quad(&mut c, 0.0, 0.0, 2.0, 2.0);
        assert_eq!(c.color[0], pack(30, 40, 20, 10), "by_fragment={by_fragment}: 2D array gather");

        c.command(Cmd::BindTexture(3));
        let ints: Vec<[f32; 4]> = [3u32, 5, 7, 11].iter().map(|&v| [f32::from_bits(v), 0.0, 0.0, f32::from_bits(1)]).collect();
        upload(&mut c, GL_TEXTURE_2D, 0x8235, [2, 2, 1], vec![0; 4], Some(ints)); // R32I
        use_program(&mut c, "", "#version 400\nuniform isampler2D s; out vec4 o; void main() { ivec4 g = textureGather(s, vec2(0.5, 0.5)); o = vec4(g) / 255.0; }");
        quad(&mut c, 0.0, 0.0, 2.0, 2.0);
        assert_eq!(c.color[0], pack(7, 11, 5, 3), "by_fragment={by_fragment}: isampler2D gather");
        super::shading::FRAGMENT_AT_A_TIME.with(|f| f.set(false));
    }
}
