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
    c.command(Cmd::TexUpload(Box::new(TexUpload { target, level: 0, internal, size, offset: None, texels, floats })));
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
    let texels = decode_floats(&bytes, 2, 1, 8, 0x8D94, 0x1404, true);
    assert_eq!(texels[0][0].to_bits(), 7);
    assert_eq!(texels[1][0].to_bits() as i32, -2);
    // GL_RGBA of GL_HALF_FLOAT: 2.0 = 0x4000.
    let bytes: Vec<u8> = [0x4000u16, 0x3C00, 0, 0x3C00].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(decode_floats(&bytes, 1, 1, 8, 0x1908, 0x140B, false), vec![[2.0, 1.0, 0.0, 1.0]]);
    // GL_RG of GL_FLOAT.
    let bytes: Vec<u8> = [0.25f32, 3.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(decode_floats(&bytes, 1, 1, 8, 0x8227, 0x1406, false), vec![[0.25, 3.0, 0.0, 1.0]]);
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
    let up = TexUpload { target: 0x806F, level: 0, internal: 0, size: [1, 1, 1], offset: Some([1, 0, 1]), texels: vec![GREEN], floats: None };
    c.command(Cmd::TexUpload(Box::new(up)));
    assert_eq!(c.textures[&4].texels, vec![0, 0, 0, GREEN]);
    // Out of range: GL_INVALID_VALUE.
    let up = TexUpload { target: 0x806F, level: 0, internal: 0, size: [1, 1, 1], offset: Some([0, 0, 2]), texels: vec![GREEN], floats: None };
    c.command(Cmd::TexUpload(Box::new(up)));
    assert_eq!(c.error, GL_INVALID_VALUE);
}
