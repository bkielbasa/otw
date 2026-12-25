//! A video's frame drawn as VLC's OpenGL output draws it (#161): NV12
//! (a Y plane and an interleaved UV plane) turned into RGB by VLC's own
//! shaders, through the affine path and through the interpreter; which
//! programs take the affine path; and a draw shaded without the process's
//! lock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{ProgramObject, ShaderObject, GL_FRAGMENT_SHADER, GL_VERTEX_SHADER};
use super::shading::ShadedVertex;
use crate::win32::d3d11::dxbc::{affine::Affine, Bindings, Lod};

/// VLC 3.0.24's vertex shader for two planes.
const VLC_VS: &str = "#version 120
varying vec2 TexCoord0;
attribute vec4 MultiTexCoord0;
varying vec2 TexCoord1;
attribute vec4 MultiTexCoord1;
attribute vec3 VertexPosition;
uniform mat4 OrientationMatrix;
uniform mat4 ProjectionMatrix;
uniform mat4 XRotMatrix;
uniform mat4 YRotMatrix;
uniform mat4 ZRotMatrix;
uniform mat4 ZoomMatrix;
void main() {
 TexCoord0 = vec4(OrientationMatrix * MultiTexCoord0).st;
 TexCoord1 = vec4(OrientationMatrix * MultiTexCoord1).st;
 gl_Position = ProjectionMatrix * ZoomMatrix * ZRotMatrix * XRotMatrix * YRotMatrix * vec4(VertexPosition, 1.0);
}";

/// VLC 3.0.24's vertex shader for three planes (I420: the 1080p clip of
/// #161 and #164).
const VLC_VS3: &str = "#version 120
varying vec2 TexCoord0;
attribute vec4 MultiTexCoord0;
varying vec2 TexCoord1;
attribute vec4 MultiTexCoord1;
varying vec2 TexCoord2;
attribute vec4 MultiTexCoord2;
attribute vec3 VertexPosition;
uniform mat4 OrientationMatrix;
uniform mat4 ProjectionMatrix;
uniform mat4 XRotMatrix;
uniform mat4 YRotMatrix;
uniform mat4 ZRotMatrix;
uniform mat4 ZoomMatrix;
void main() {
 TexCoord0 = vec4(OrientationMatrix * MultiTexCoord0).st;
 TexCoord1 = vec4(OrientationMatrix * MultiTexCoord1).st;
 TexCoord2 = vec4(OrientationMatrix * MultiTexCoord2).st;
 gl_Position = ProjectionMatrix * ZoomMatrix * ZRotMatrix * XRotMatrix * YRotMatrix * vec4(VertexPosition, 1.0);
}";

/// VLC 3.0.24's fragment shader for I420: Y, U and V each a luminance
/// texture, U and V at half size.
const VLC_I420_FS: &str = "#version 120
uniform sampler2D Texture0;
varying vec2 TexCoord0;
uniform sampler2D Texture1;
varying vec2 TexCoord1;
uniform sampler2D Texture2;
varying vec2 TexCoord2;
vec4 _main_0_0(vec4 color) {
// pl_shader_color_map
{
}
return color; }
uniform vec4 Coefficients[4];
uniform vec4 FillColor;
void main(void) {
 float val;vec4 colors;
 colors = texture2D(Texture0, TexCoord0);
 val = colors.x;
 vec4 color0 = vec4(val, val, val, 1);
 colors = texture2D(Texture1, TexCoord1);
 val = colors.x;
 vec4 color1 = vec4(val, val, val, 1);
 colors = texture2D(Texture2, TexCoord2);
 val = colors.x;
 vec4 color2 = vec4(val, val, val, 1);
 vec4 result = (color0 * Coefficients[0]) + Coefficients[3];
 result = (color1 * Coefficients[1]) + result;
 result = (color2 * Coefficients[2]) + result;
 result = _main_0_0(result);
 gl_FragColor = result * FillColor;
}";

/// VLC 3.0.24's fragment shader for NV12, as it compiled it on OTW.
const VLC_NV12_FS: &str = "#version 120
uniform sampler2D Texture0;
varying vec2 TexCoord0;
uniform sampler2D Texture1;
varying vec2 TexCoord1;
vec4 _main_0_0(vec4 color) {
// pl_shader_color_map
{
}
return color; }
uniform vec4 Coefficients[4];
uniform vec4 FillColor;
void main(void) {
 float val;vec4 colors;
 colors = texture2D(Texture0, TexCoord0);
 val = colors.x;
 vec4 color0 = vec4(val, val, val, 1);
 colors = texture2D(Texture1, TexCoord1);
 val = colors.x;
 vec4 color1 = vec4(val, val, val, 1);
 val = colors.w;
 vec4 color2 = vec4(val, val, val, 1);
 vec4 result = (color0 * Coefficients[0]) + Coefficients[3];
 result = (color1 * Coefficients[1]) + result;
 result = (color2 * Coefficients[2]) + result;
 result = _main_0_0(result);
 gl_FragColor = result * FillColor;
}";

/// VLC's shader for one RGBA texture.
const VLC_RGBA_FS: &str = "#version 120
uniform sampler2D Texture0;
varying vec2 TexCoord0;
uniform vec4 FillColor;
void main(void) {
 float val;vec4 colors;
 vec4 color0 = texture2D(Texture0, TexCoord0);
 vec4 result = color0;
 gl_FragColor = result * FillColor;
}";

fn program(vs: &str, fs: &str) -> ProgramObject {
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
    p
}

const IDENTITY_M: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// BT.709 limited range to RGB, as VLC's Coefficients (columns of Y, U, V
/// and the offset).
const BT709: [[f32; 4]; 4] = [
    [1.164_383_6, 1.164_383_6, 1.164_383_6, 0.0],
    [0.0, -0.213_237_6, 2.112_401_8, 0.0],
    [1.792_741_1, -0.532_909_3, 0.0, 0.0],
    [-0.972_945_1, 0.301_482_7, -1.133_402_3, 1.0],
];

/// A `w` x `h` window showing a `w` x `h` NV12 frame with VLC's shaders,
/// through the interpreter when `interpret`.
fn nv12_context(w: u32, h: u32, interpret: bool) -> Context {
    yuv_context(w, h, interpret, false)
}

/// The same with an I420 frame (three planes).
pub(super) fn i420_context(w: u32, h: u32, interpret: bool) -> Context {
    yuv_context(w, h, interpret, true)
}

fn yuv_context(w: u32, h: u32, interpret: bool, i420: bool) -> Context {
    let mut c = Context::new(w, h);
    c.interpret = interpret;
    // The Y plane (luminance), and the UV plane at half size (luminance
    // and alpha: U in .x, V in .w), linear, as VLC sets them up; or U and
    // V planes at half size, each luminance.
    let y: Vec<u32> = (0..w * h).map(|i| (16 + (i * 37 % 220)) * 0x01_01_01 | 0xFF00_0000).collect();
    let uv: Vec<u32> = (0..(w / 2) * (h / 2)).map(|i| ((40 + i * 13 % 170) << 24) | (60 + i * 29 % 150) * 0x01_01_01).collect();
    let mut planes = vec![(0, 1, (w, h), y)];
    if i420 {
        let u: Vec<u32> = (0..(w / 2) * (h / 2)).map(|i| (60 + i * 29 % 150) * 0x01_01_01 | 0xFF00_0000).collect();
        let v: Vec<u32> = (0..(w / 2) * (h / 2)).map(|i| (40 + i * 13 % 170) * 0x01_01_01 | 0xFF00_0000).collect();
        planes.push((1, 2, (w / 2, h / 2), u));
        planes.push((2, 3, (w / 2, h / 2), v));
    } else {
        planes.push((1, 2, (w / 2, h / 2), uv));
    }
    for (unit, name, (tw, th), texels) in planes {
        c.command(Cmd::ActiveTexture(0x84C0 + unit));
        c.command(Cmd::BindTexture(name));
        c.command(Cmd::TexParameter(0x2801, [0x2601 as f32, 0.0, 0.0, 0.0])); // LINEAR
        c.command(Cmd::TexParameter(0x2800, [0x2601 as f32, 0.0, 0.0, 0.0]));
        c.command(Cmd::TexImage(0, tw, th, texels));
    }
    c.command(Cmd::ActiveTexture(0x84C0));
    let mut p = if i420 { program(VLC_VS3, VLC_I420_FS) } else { program(VLC_VS, VLC_NV12_FS) };
    for m in ["OrientationMatrix", "ProjectionMatrix", "XRotMatrix", "YRotMatrix", "ZRotMatrix", "ZoomMatrix"] {
        let at = p.uniform_location(m);
        assert!(p.set_matrix(at, 4, 4, 1, false, &IDENTITY_M), "{m}");
    }
    let at = p.uniform_location("Coefficients");
    let bits: Vec<u32> = BT709.iter().flatten().map(|v| v.to_bits()).collect();
    assert!(p.set_uniform(at, 4, 'f', 4, &bits));
    let at = p.uniform_location("FillColor");
    assert!(p.set_uniform(at, 4, 'f', 1, &[1.0f32.to_bits(); 4]));
    for (sampler, unit) in [("Texture0", 0), ("Texture1", 1), ("Texture2", 2)].into_iter().take(if i420 { 3 } else { 2 }) {
        let at = p.uniform_location(sampler);
        assert!(p.set_uniform(at, 1, 'i', 1, &[unit]));
    }
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
    c
}

/// VLC's quad: a strip over the window, texture coordinates 0..1.
pub(super) fn vlc_quad(c: &Context) -> Vec<ShadedVertex> {
    let p = c.objects.programs.get(&c.program).unwrap();
    let location = |name: &str| p.attrib_location(name) as usize;
    let (pos, t0, t1) = (location("VertexPosition"), location("MultiTexCoord0"), location("MultiTexCoord1"));
    // The third plane's (I420), when the program has one.
    let t2 = (p.attrib_location("MultiTexCoord2") >= 0).then(|| location("MultiTexCoord2"));
    [(-1.0f32, -1.0f32, 0.0f32, 0.0f32), (1.0, -1.0, 1.0, 0.0), (-1.0, 1.0, 0.0, 1.0), (1.0, 1.0, 1.0, 1.0)]
        .into_iter()
        .map(|(x, y, s, t)| {
            let mut generic = c.generic;
            generic[pos] = [x, y, 0.0, 1.0].map(f32::to_bits);
            generic[t0] = [s, t, 0.0, 1.0].map(f32::to_bits);
            generic[t1] = [s, t, 0.0, 1.0].map(f32::to_bits);
            if let Some(t2) = t2 {
                generic[t2] = [s, t, 0.0, 1.0].map(f32::to_bits);
            }
            ShadedVertex { fixed: c.current, generic, id: 0, instance: 0 }
        })
        .collect()
}

/// Draw VLC's quad (through `quad`) both ways, `setup` applied to both
/// contexts: whether the fast one went through the integer rectangle, and
/// how many channels differ (none by more than 2).
fn compare(w: u32, h: u32, setup: impl Fn(&mut Context), quad: impl Fn(&Context) -> Vec<ShadedVertex>) -> (bool, usize, Context) {
    compare_with(nv12_context, w, h, setup, quad)
}

fn compare_with(
    context: fn(u32, u32, bool) -> Context,
    w: u32,
    h: u32,
    setup: impl Fn(&mut Context),
    quad: impl Fn(&Context) -> Vec<ShadedVertex>,
) -> (bool, usize, Context) {
    let mut fast = context(w, h, false);
    let mut slow = context(w, h, true);
    setup(&mut fast);
    setup(&mut slow);
    let q = quad(&fast);
    let before = super::context::RECTS.with(|n| n.get());
    fast.draw_program(GL_TRIANGLE_STRIP, &q);
    let rect = super::context::RECTS.with(|n| n.get()) > before;
    slow.draw_program(GL_TRIANGLE_STRIP, &q);
    let mut differ = 0;
    for (a, b) in fast.color.iter().zip(&slow.color) {
        for shift in [0, 8, 16, 24] {
            let d = ((a >> shift) & 0xFF) as i32 - ((b >> shift) & 0xFF) as i32;
            assert!(d.abs() <= 2, "{a:#x} against {b:#x}");
            differ += usize::from(d != 0);
        }
    }
    (rect, differ, fast)
}

#[test]
fn vlcs_nv12_frame_is_the_same_through_the_integer_rectangle_and_the_interpreter() {
    let (w, h) = (32, 24);
    let (rect, differ, fast) = compare(w, h, |_| {}, vlc_quad);
    assert!(rect, "drawn as a rectangle in integers");
    assert!(differ < (w * h) as usize / 20, "{differ} channels differ");
    // And it is a picture: not one colour.
    assert!(fast.color.iter().any(|&p| p != fast.color[0]));
}

#[test]
fn vlcs_i420_frame_is_the_same_through_the_integer_rectangle_and_the_interpreter() {
    // Three planes, the chroma ones filtered at half size: their first
    // and last pixels of a row read past the texture's edge (clamped),
    // the rest directly; and taller than a band, so it is shaded in
    // several (on several threads where there are).
    let (w, h) = (48, 70);
    let (rect, differ, fast) = compare_with(i420_context, w, h, |_| {}, vlc_quad);
    assert!(rect, "drawn as a rectangle in integers");
    assert!(differ < (w * h) as usize / 20, "{differ} channels differ");
    assert!(fast.color.iter().any(|&p| p != fast.color[0]));
    let (bands, _) = super::shading::rect::LAST_FILL.with(|f| f.get());
    if crate::platform::parallel::threads() > 1 {
        assert!(bands > 1, "{bands} bands");
    }
}

#[test]
fn a_rectangle_with_edges_between_pixels_covers_what_the_triangles_do() {
    // Scaled to 0.7 and moved: edges at fractions of a pixel, the planes
    // scaled; nearest filtering on one texture.
    let (w, h) = (40, 30);
    let (rect, _, _) = compare(
        w,
        h,
        |c| {
            let p = c.objects.programs.get_mut(&c.program).unwrap();
            let m = [0.7, 0.0, 0.0, 0.0, 0.0, 0.6, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.13, -0.21, 0.0, 1.0];
            let at = p.uniform_location("ProjectionMatrix");
            assert!(p.set_matrix(at, 4, 4, 1, false, &m));
            c.command(Cmd::ActiveTexture(0x84C1));
            c.command(Cmd::TexParameter(0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
            c.command(Cmd::TexParameter(0x2801, [0x2600 as f32, 0.0, 0.0, 0.0]));
            c.command(Cmd::ActiveTexture(0x84C0));
        },
        vlc_quad,
    );
    assert!(rect);
}

#[test]
fn a_rectangle_facing_the_viewer_is_drawn_whole_with_back_faces_culled() {
    // VLC enables GL_CULL_FACE (back faces); its quad faces the viewer.
    let (rect, _, fast) = compare(16, 16, |c| c.command(Cmd::Enable(GL_CULL_FACE, true)), vlc_quad);
    assert!(rect, "drawn whole");
    assert!(fast.color.iter().any(|&p| p != 0));
    // Front faces culled: nothing is drawn, by the triangles.
    let (rect, _, fast) = compare(
        16,
        16,
        |c| {
            c.command(Cmd::Enable(GL_CULL_FACE, true));
            c.command(Cmd::CullFace(0x0404));
        },
        vlc_quad,
    );
    assert!(!rect);
    assert!(fast.color.iter().all(|&p| p == fast.color[0]));
}

#[test]
fn what_is_not_a_plain_rectangle_takes_the_triangles() {
    // Blending on, a rotated quad, one triangle: drawn as before.
    let (rect, _, _) = compare(16, 16, |c| c.command(Cmd::Enable(GL_BLEND, true)), vlc_quad);
    assert!(!rect, "blended");
    let rotated = |c: &Context| {
        let mut q = vlc_quad(c);
        let p = c.objects.programs.get(&c.program).unwrap();
        let pos = p.attrib_location("VertexPosition") as usize;
        q[0].generic[pos][0] = (-0.8f32).to_bits();
        q
    };
    let (rect, _, _) = compare(16, 16, |_| {}, rotated);
    assert!(!rect, "not upright");
    let (rect, _, _) = compare(16, 16, |_| {}, |c| vlc_quad(c)[..3].to_vec());
    assert!(!rect, "one triangle");
}

#[test]
fn vlcs_nv12_shader_is_affine_with_two_samples() {
    let c = nv12_context(8, 8, false);
    let p = c.objects.programs.get(&c.program).unwrap();
    let fs = &p.linked.as_ref().unwrap().fragment.as_ref().unwrap().shader;
    let bindings = Constants(p.constants.clone());
    let affine = Affine::analyse(&fs.program, &bindings).expect("VLC's NV12 shader is affine");
    assert_eq!(affine.samples(), 2);
    let rgba = program(VLC_VS, VLC_RGBA_FS);
    let fs = &rgba.linked.as_ref().unwrap().fragment.as_ref().unwrap().shader;
    assert_eq!(Affine::analyse(&fs.program, &Constants(rgba.constants.clone())).map(|a| a.samples()), Some(1));
}

/// Constants alone, for the analysis.
struct Constants(Vec<[u32; 4]>);

impl Bindings for Constants {
    fn constant(&self, _slot: u32, index: u32) -> [u32; 4] {
        self.0.get(index as usize).copied().unwrap_or([0; 4])
    }
    fn sample(&self, _texture: u32, _sampler: u32, coord: [f32; 4], _lod: Lod, _compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        // A texel that says where it was read.
        [coord[0], coord[1], 0.5, 1.0]
    }
    fn load(&self, _texture: u32, _coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        [0; 4]
    }
    fn resinfo(&self, _texture: u32, _mip: u32) -> [f32; 4] {
        [1.0; 4]
    }
}

fn affine(fs: &str) -> Option<Affine> {
    let p = program("", fs);
    let shader = &p.linked.as_ref().unwrap().fragment.as_ref().unwrap().shader;
    Affine::analyse(&shader.program, &Constants(p.constants.clone()))
}

#[test]
fn only_programs_that_mix_texels_by_constants_are_affine() {
    let sampler = "uniform sampler2D t; uniform sampler2D u; uniform vec4 k;";
    // Affine: a copy, a tint, a matrix, a sum of two reads, constants.
    for body in [
        "gl_FragColor = texture2D(t, gl_TexCoord[0].st);",
        "gl_FragColor = texture2D(t, gl_TexCoord[0].st) * k + vec4(0.1);",
        "gl_FragColor = texture2D(t, gl_TexCoord[0].st * 0.5 + 0.25).bgra;",
        "gl_FragColor = vec4(dot(texture2D(t, gl_TexCoord[0].st).rgb, k.rgb)) - texture2D(u, gl_TexCoord[0].st);",
        "gl_FragColor = k;",
    ] {
        assert!(affine(&format!("{sampler} void main() {{ {body} }}")).is_some(), "{body}");
    }
    // Not: a product of two variables, a dependent read, flow, discard,
    // saturation of a variable, a function past the arithmetic.
    for body in [
        "gl_FragColor = texture2D(t, gl_TexCoord[0].st) * gl_Color;",
        "gl_FragColor = texture2D(u, texture2D(t, gl_TexCoord[0].st).rg);",
        "if (gl_TexCoord[0].s > 0.5) gl_FragColor = k; else gl_FragColor = vec4(0.0);",
        "if (k.x > 0.5) discard; gl_FragColor = k;",
        "gl_FragColor = clamp(texture2D(t, gl_TexCoord[0].st), 0.0, 1.0);",
        "gl_FragColor = sqrt(texture2D(t, gl_TexCoord[0].st));",
    ] {
        assert!(affine(&format!("{sampler} void main() {{ {body} }}")).is_none(), "{body}");
    }
}

#[test]
fn affine_forms_give_what_the_program_computes() {
    // out = t(st) * k + t(st * 0.5).bgra, with k = (2, 3, 4, 5): the test
    // texels are (s, t, 0.5, 1).
    let p = program(
        "",
        "uniform sampler2D t; uniform vec4 k; void main() { gl_FragColor = texture2D(t, gl_TexCoord[0].st) * k + texture2D(t, gl_TexCoord[0].st * 0.5).bgra; }",
    );
    let mut constants = p.constants.clone();
    let at = p.locations[p.uniform_location("k") as usize].slot.clone();
    let super::objects::Slot::Register(reg, _) = at else { panic!("k is a register") };
    constants[reg as usize] = [2.0f32, 3.0, 4.0, 5.0].map(f32::to_bits);
    let shader = &p.linked.as_ref().unwrap().fragment.as_ref().unwrap().shader;
    let bindings = Constants(constants);
    let affine = Affine::analyse(&shader.program, &bindings).unwrap();
    let texcoord = shader_input(&p, "gl_TexCoord");
    let mut outputs = vec![[0u32; 4]; 1];
    let mut scratch = Vec::new();
    affine.run(|reg, c| if reg == texcoord { [0.25, 0.75, 0.0, 1.0][c as usize] } else { 0.0 }, &bindings, &mut scratch, &mut outputs);
    let out = outputs[0].map(f32::from_bits);
    // (0.25, 0.75, 0.5, 1) * k + (0.125, 0.375, 0.5, 1).bgra.
    assert_eq!(out, [0.25 * 2.0 + 0.5, 0.75 * 3.0 + 0.375, 0.5 * 4.0 + 0.125, 1.0 * 5.0 + 1.0]);
}

/// The input register of a fragment shader's varying.
fn shader_input(p: &ProgramObject, name: &str) -> u32 {
    let fs = p.linked.as_ref().unwrap().fragment.as_ref().unwrap();
    fs.inputs.iter().find(|i| i.name == name).map(|i| i.reg).unwrap_or_else(|| panic!("no input {name}"))
}

/// A 1920x1080 frame of VLC's NV12 shaders, through the affine path and
/// through the interpreter (`cargo test --release -- --ignored
/// a_1080p_frame --nocapture`): what a frame costs.
#[test]
#[ignore = "a timing, for release builds"]
fn a_1080p_frame_of_vlcs_shaders() {
    for (name, context) in [("NV12", nv12_context as fn(u32, u32, bool) -> Context), ("I420", i420_context)] {
        for interpret in [true, false] {
            let mut c = context(1920, 1080, interpret);
            let quad = vlc_quad(&c);
            let started = std::time::Instant::now();
            for _ in 0..3 {
                c.draw_program(GL_TRIANGLE_STRIP, &quad);
            }
            eprintln!(
                "1920x1080 {name}, {}: {:?} a frame ({} threads)",
                if interpret { "interpreted" } else { "integer rectangle" },
                started.elapsed() / 3,
                crate::platform::parallel::threads()
            );
        }
    }
    // A frame shown again (#542): VLC's glClear and draw of the I420
    // picture as before (nothing named), changed each frame (the clear's
    // colour: named, so its inputs hashed, and shaded), and the same
    // again (found there: not shaded). And what the hash of the draw's
    // inputs costs against the upload of the three planes.
    let mut c = i420_context(1920, 1080, false);
    let quad = vlc_quad(&c);
    let frames = 20u32;
    let time = |c: &mut Context, f: &dyn Fn(&mut Context, u32)| {
        f(c, 0);
        let started = std::time::Instant::now();
        for i in 1..=frames {
            f(c, i);
        }
        started.elapsed() / frames
    };
    let colour = |i: u32| [0.0, 0.0, (i % 2) as f32, 1.0];
    // In turns, the least of five of each (the host's noise).
    let (mut before, mut changed) = (std::time::Duration::MAX, std::time::Duration::MAX);
    for _ in 0..5 {
        before = before.min(time(&mut c, &|c, i| {
            c.command(Cmd::ClearColor(colour(i)));
            c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
            c.draw_program(GL_TRIANGLE_STRIP, &quad);
        }));
        changed = changed.min(time(&mut c, &|c, i| {
            c.command(Cmd::ClearColor(colour(i)));
            assert!(c.replay_clear(GL_COLOR_BUFFER_BIT));
            c.draw_program(GL_TRIANGLE_STRIP, &quad);
        }));
    }
    let skipped = c.replay.skipped;
    let again = time(&mut c, &|c, _| {
        assert!(c.replay_clear(GL_COLOR_BUFFER_BIT));
        c.draw_program(GL_TRIANGLE_STRIP, &quad);
    });
    assert_eq!(c.replay.skipped, skipped + u64::from(frames) + 1, "the same frame is found there");
    let pass = c.begin_program(GL_TRIANGLE_STRIP, &quad).unwrap();
    let started = std::time::Instant::now();
    for _ in 0..frames {
        assert!(pass.frame_key().is_some());
    }
    let key = started.elapsed() / frames;
    pass.finish(&mut c);
    // The upload's conversion of the planes' bytes into texels.
    let (_ctx, mut memory) = crate::win32::nt6::testing::x64();
    let at = 0x0100_0000u32;
    use crate::win32::GuestMemory;
    memory.write_bytes(at, &vec![0x80u8; 1920 * 1080]).unwrap();
    let store = super::packing::PixelStore { alignment: 1, ..Default::default() };
    let started = std::time::Instant::now();
    for _ in 0..frames {
        for (w, h) in [(1920, 1080), (960, 540), (960, 540)] {
            let unpack = super::packing::Unpack { store: &store, size: [w, h, 1], format: 0x1909, kind: 0x1401, three_d: false };
            std::hint::black_box(super::api::read_texels(&mut memory, at, &unpack, 0x1909));
        }
    }
    let upload = started.elapsed() / frames;
    eprintln!(
        "1920x1080 I420 clear and draw: as before {before:?}, changed {changed:?}, the same again {again:?}; the hash of its inputs {key:?}, the planes' upload {upload:?} ({} threads)",
        crate::platform::parallel::threads()
    );
}

#[test]
fn byte_texels_upload_as_they_are() {
    // VLC's planes: luminance (Y) and luminance-alpha (UV), rows padded to
    // the unpack alignment; and RGB, BGRA, RGBA into an opaque format.
    use crate::win32::GuestMemory;
    let (_ctx, mut memory) = crate::win32::nt6::testing::x64();
    let at = 0x0050_0000u32;
    let read = |memory: &mut crate::win32::nt6::testing::Sparse, bytes: &[u8], w, h, format, internal, alignment| {
        memory.write_bytes(at, bytes).unwrap();
        let store = super::packing::PixelStore { alignment, ..Default::default() };
        super::api::read_texels(memory, at, &super::packing::Unpack { store: &store, size: [w, h, 1], format, kind: 0x1401, three_d: false }, internal)
    };
    // 3x2 luminance, rows of 4 bytes (alignment 4).
    let y = read(&mut memory, &[10, 20, 30, 0, 40, 50, 60, 0], 3, 2, 0x1909, 0x1909, 4);
    assert_eq!(y, [0xFF0A_0A0A, 0xFF14_1414, 0xFF1E_1E1E, 0xFF28_2828, 0xFF32_3232, 0xFF3C_3C3C]);
    // Luminance-alpha: U in the colour, V in alpha.
    let uv = read(&mut memory, &[1, 2, 3, 4], 2, 1, 0x190A, 0x190A, 1);
    assert_eq!(uv, [0x0201_0101, 0x0403_0303]);
    assert_eq!(read(&mut memory, &[1, 2, 3], 1, 1, 0x1907, 0x1908, 1), [0xFF01_0203]);
    assert_eq!(read(&mut memory, &[1, 2, 3, 4], 1, 1, 0x80E1, 0x1908, 1), [0x0403_0201]);
    assert_eq!(read(&mut memory, &[1, 2, 3, 4], 1, 1, 0x1908, 0x1907, 1), [0xFF01_0203]);
    // Floats still go the long way.
    let half: Vec<u8> = [0.5f32, 1.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(at, &half).unwrap();
    let store = super::packing::PixelStore::default();
    let unpack = super::packing::Unpack { store: &store, size: [1, 1, 1], format: 0x1908, kind: 0x1406, three_d: false };
    assert_eq!(super::api::read_texels(&mut memory, at, &unpack, 0x1908), [0xFF80_FF00]);
}

#[test]
fn a_draw_is_shaded_without_the_process_lock() {
    // A 1080p frame took a second to shade, and with the process's lock
    // held all that time the desktop (which looks at every program's
    // windows) and VLC's other threads waited for it (#161).
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "glDrawArrays");
    let thread = memory.current_thread();
    let mut c = nv12_context(16, 8, false);
    // VLC's quad from its arrays in the program's memory: position, then
    // the texture coordinates (both planes'), interleaved.
    let base = 0x0040_0000u32;
    let quad = [(-1.0f32, -1.0f32, 0.0f32, 0.0f32), (1.0, -1.0, 1.0, 0.0), (-1.0, 1.0, 0.0, 1.0), (1.0, 1.0, 1.0, 1.0)];
    let bytes: Vec<u8> = quad.iter().flat_map(|&(x, y, s, t)| [x, y, s, t].into_iter().flat_map(f32::to_le_bytes)).collect();
    memory.write_bytes(base, &bytes).unwrap();
    let p = c.objects.programs.get(&c.program).unwrap();
    let locations = ["VertexPosition", "MultiTexCoord0", "MultiTexCoord1"].map(|n| p.attrib_location(n) as usize);
    for (i, location) in locations.into_iter().enumerate() {
        c.default_vao.attribs[location] = super::objects::Attrib {
            enabled: true,
            size: 2,
            kind: 0x1406,
            stride: 16,
            pointer: u64::from(base + if i == 0 { 0 } else { 8 }),
            ..Default::default()
        };
    }
    super::api::make_current(&ctx, thread, c);
    super::modern::draw(&ctx, &mut memory, thread, GL_TRIANGLE_STRIP, super::modern::Indices::Range(0, 4), 1, 0);
    assert_eq!(crate::win32::slow::take_released(), [true], "shaded without the lock");
    assert!(crate::kernel::lock::holding(), "and the lock is back for the rest of the call");
    // The picture is in the context's framebuffer again, drawn.
    let drawn = super::api::with_current(&ctx, thread, |c, _| (c.color.len(), c.color.iter().filter(|&&p| p & 0xFF_FFFF != 0).count())).unwrap();
    assert_eq!(drawn, (16 * 8, 16 * 8));
}

#[test]
fn a_draw_says_about_how_many_pixels_it_covers() {
    // Big draws are shaded beside the process's other threads, small ones
    // in the call (`slow::start_off_cpu`, #168).
    let mut c = nv12_context(64, 32, false);
    let whole = vlc_quad(&c);
    let pass = c.begin_program(GL_TRIANGLE_STRIP, &whole).unwrap();
    assert_eq!(pass.pixels(), 64 * 32);
    pass.finish(&mut c);
    // A quarter of the window: the quad from the centre to a corner.
    let p = c.objects.programs.get(&c.program).unwrap();
    let pos = p.attrib_location("VertexPosition") as usize;
    let mut quarter = vlc_quad(&c);
    for v in &mut quarter {
        for axis in 0..2 {
            let x = f32::from_bits(v.generic[pos][axis]);
            v.generic[pos][axis] = x.max(0.0).to_bits();
        }
    }
    let pass = c.begin_program(GL_TRIANGLE_STRIP, &quarter).unwrap();
    assert_eq!(pass.pixels(), 32 * 16);
    pass.finish(&mut c);
}

/// A program's memory that can be read without the process's lock (as
/// the bare-metal kernel's: `read_bytes_unlocked`), or not (`unlocked`
/// false: the hosted runner's). Notes, for each big read, whether the
/// process's lock was held.
struct Planes {
    memory: crate::win32::nt6::testing::Sparse,
    unlocked: bool,
    big_reads: Vec<(&'static str, bool)>,
}

impl crate::win32::GuestMemory for Planes {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        if len >= 4096 {
            self.big_reads.push(("locked", crate::kernel::lock::holding()));
        }
        self.memory.read_bytes(va, len)
    }
    fn read_bytes_unlocked(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        if !self.unlocked {
            return None;
        }
        self.big_reads.push(("unlocked", crate::kernel::lock::holding()));
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.memory.current_thread()
    }
}

/// glTexSubImage2D of a `w` x `h` luminance plane at (x, y) of a 512x256
/// texture, its texels the bytes 0, 1, ... 250, 0, 1...: what each big
/// read of the program's memory said about the lock, whether the call
/// gave the lock up, and the texture afterwards.
fn upload_plane(unlocked: bool, x: u32, y: u32, w: u32, h: u32) -> (Vec<(&'static str, bool)>, Vec<bool>, Vec<u32>) {
    use crate::win32::GuestMemory;
    let (ctx, memory) = crate::win32::nt6::testing::x64();
    let mut planes = Planes { memory, unlocked, big_reads: Vec::new() };
    let thread = planes.current_thread();
    let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "glTexSubImage2D");
    super::api::make_current(&ctx, thread, Context::new(4, 4));
    let call = |planes: &mut Planes, name: &str, args: &[u64]| {
        super::api::call(&ctx, planes, name, args, true);
    };
    // GL_TEXTURE_2D, level 0, GL_LUMINANCE, 512x256, GL_LUMINANCE,
    // GL_UNSIGNED_BYTE, no texels.
    call(&mut planes, "glTexImage2D", &[0x0DE1, 0, 0x1909, 512, 256, 0, 0x1909, 0x1401, 0]);
    let at = 0x0050_0000u32;
    let bytes: Vec<u8> = (0..w * h).map(|i| (i % 251) as u8).collect();
    planes.memory.write_bytes(at, &bytes).unwrap();
    planes.big_reads.clear();
    crate::win32::slow::take_released();
    call(&mut planes, "glTexSubImage2D", &[0x0DE1, 0, x as u64, y as u64, w as u64, h as u64, 0x1909, 0x1401, at as u64]);
    let released = crate::win32::slow::take_released();
    assert!(crate::kernel::lock::holding(), "the call ends with the lock");
    let texels = super::api::with_current(&ctx, thread, |c, _| c.textures[&c.bound_texture].texels.clone()).unwrap();
    (planes.big_reads, released, texels)
}

#[test]
fn a_video_plane_is_read_and_converted_without_the_process_lock() {
    // Each of VLC's frames is three planes, uploaded with glTexSubImage2D:
    // the Y plane of a 1080p frame is 2 MB read and turned into 8 MB of
    // texels, 1.5 ms of vlc.exe's lock while its decoder threads waited
    // for it (#202). Where the program's memory can be read without the
    // lock, the reading and converting is done without it.
    let (reads, released, texels) = upload_plane(true, 0, 0, 512, 256);
    assert_eq!(reads, [("unlocked", false)], "one read of the plane, without the lock");
    assert_eq!(released, [true]);
    assert_eq!(texels.len(), 512 * 256);
    for i in [0usize, 1, 250, 251, 512 * 255 + 511] {
        let value = (i % 251) as u32;
        assert_eq!(texels[i], 0xFF00_0000 | value * 0x01_01_01, "texel {i}");
    }
}

#[test]
fn a_plane_that_cannot_be_read_without_the_lock_is_read_with_it() {
    // The hosted runner's memory, or a page not brought in yet: read
    // again with the lock, the same texels.
    let (reads, _, texels) = upload_plane(false, 0, 0, 512, 256);
    assert_eq!(reads, [("locked", true)]);
    let (_, _, unlocked) = upload_plane(true, 0, 0, 512, 256);
    assert_eq!(texels, unlocked);
    // A small upload is not worth giving the lock up for.
    let (reads, released, _) = upload_plane(true, 0, 0, 64, 16);
    assert!(reads.is_empty() && released.is_empty(), "{reads:?} {released:?}");
}

#[test]
fn part_of_a_texture_is_replaced_row_by_row() {
    // The whole texture takes the new texels as they are; a part of it
    // is copied in row by row, the rest kept.
    let (_, _, texels) = upload_plane(true, 8, 4, 256, 256 - 4);
    assert_eq!(texels.len(), 512 * 256);
    let untouched = 0xFFFF_FFFF;
    assert_eq!(texels[0], untouched, "below the part");
    assert_eq!(texels[4 * 512 + 7], untouched, "left of it");
    assert_eq!(texels[4 * 512 + 8], 0xFF00_0000, "its first texel: byte 0");
    assert_eq!(texels[5 * 512 + 8], 0xFF00_0000 | (256 % 251) * 0x01_01_01, "its second row");
    assert_eq!(texels[4 * 512 + 8 + 256], untouched, "right of it");
}

#[test]
fn a_clear_fills_whole_rows_inside_the_scissor() {
    // glClear a row at a time (it was a pixel at a time: 1.5 ms of the
    // process's lock for a 1080p frame, #202).
    let mut c = Context::new(8, 4);
    c.command(Cmd::ClearColor([1.0, 0.0, 0.0, 1.0]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
    assert!(c.color.iter().all(|&p| p == 0xFFFF_0000));
    // A scissor: only its rows and columns.
    c.command(Cmd::ClearColor([0.0, 0.0, 1.0, 1.0]));
    c.command(Cmd::Enable(GL_SCISSOR_TEST, true));
    c.command(Cmd::Scissor([2, 1, 3, 2]));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    let blue = c.color.iter().filter(|&&p| p == 0xFF00_00FF).count();
    assert_eq!(blue, 3 * 2);
    assert_eq!(c.color[2 * 8 + 2], 0xFF00_00FF, "the scissor's bottom-left, counted from the top row");
    assert_eq!(c.color[2 * 8 + 5], 0xFFFF_0000, "right of it");
    assert_eq!(c.color[0], 0xFFFF_0000);
}

#[test]
fn a_big_clear_in_bands_clears_what_a_row_at_a_time_does() {
    // A 1080p clear is filled on several processors: the same pixels and
    // depths as a small one, inside the scissor only.
    let (w, h) = (1024usize, 600usize);
    let mut c = Context::new(w as u32, h as u32);
    c.command(Cmd::ClearColor([0.0, 1.0, 0.0, 1.0]));
    c.command(Cmd::Enable(GL_SCISSOR_TEST, true));
    c.command(Cmd::Scissor([10, 20, 1000, 560]));
    c.depth.iter_mut().for_each(|d| *d = 0.25);
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
    let depth = c.clear_depth;
    let top = h - (20 + 560);
    for y in 0..h {
        for x in 0..w {
            let inside = (10..1010).contains(&x) && (top..top + 560).contains(&y);
            assert_eq!(c.color[y * w + x] == 0xFF00_FF00, inside, "({x}, {y})");
            assert_eq!(c.depth[y * w + x], if inside { depth } else { 0.25 }, "depth at ({x}, {y})");
        }
    }
}

/// glCreateShader, glShaderSource and glCompileShader of `source` (a
/// fragment shader) on the current context, with the process's lock
/// held: whether the compile gave the lock up, its status and its log.
fn compile_fragment(ctx: &crate::win32::ApiContext, memory: &mut Planes, source: &str) -> (Vec<bool>, bool, String) {
    use crate::win32::GuestMemory;
    let thread = memory.current_thread();
    let shader = super::api::call(ctx, memory, "glCreateShader", &[0x8B30], true).unwrap().wide.unwrap() as u32;
    let mut text = source.as_bytes().to_vec();
    text.push(0);
    memory.memory.write_bytes(0x0060_0000, &text).unwrap();
    memory.memory.write_bytes(0x005F_0000, &0x0060_0000u64.to_le_bytes()).unwrap();
    super::api::call(ctx, memory, "glShaderSource", &[shader as u64, 1, 0x005F_0000, 0], true);
    crate::win32::slow::take_released();
    super::api::call(ctx, memory, "glCompileShader", &[shader as u64], true);
    let released = crate::win32::slow::take_released();
    let (status, log) = super::api::with_current(ctx, thread, |c, _| {
        let s = &c.objects.shaders[&shader];
        (s.status, s.log.clone())
    })
    .unwrap();
    (released, status, log)
}

#[test]
fn a_shader_compiled_before_is_not_compiled_again() {
    // VLC makes a new context each time it loops a clip, and compiles the
    // same shaders in it: 10 ms each with vlc.exe's lock held (#214). A
    // source compiled before takes that outcome at once; a new one is
    // compiled with the lock given up.
    use crate::win32::GuestMemory;
    let (ctx, memory) = crate::win32::nt6::testing::x64();
    let mut planes = Planes { memory, unlocked: true, big_reads: Vec::new() };
    let thread = planes.current_thread();
    let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "glCompileShader");
    let good = "#version 120\nuniform sampler2D t;\nvoid main() { gl_FragColor = texture2D(t, vec2(0.5)); }\n";
    let bad = "#version 120\nvoid main() { gl_FragColor = nothing; }\n";
    super::api::make_current(&ctx, thread, Context::new(4, 4));
    assert_eq!(compile_fragment(&ctx, &mut planes, good), (vec![true], true, String::new()), "compiled without the lock");
    let (released, status, log) = compile_fragment(&ctx, &mut planes, bad);
    assert_eq!((released, status), (vec![true], false));
    assert!(!log.is_empty());
    // The clip loops: a new context, the same sources.
    super::api::make_current(&ctx, thread, Context::new(4, 4));
    assert_eq!(compile_fragment(&ctx, &mut planes, good), (vec![], true, String::new()), "not compiled again");
    assert_eq!(compile_fragment(&ctx, &mut planes, bad), (vec![], false, log), "nor its error");
    assert!(crate::kernel::lock::holding(), "the call ends with the lock");
}
