//! Plain 2D textures sampled a quad at a time (`shading::plain`, #2054):
//! the same pictures as each sample going through `Texture::sample` (a
//! fragment at a time), for each filter, wrap mode, a border colour, a
//! sampler object, texel offsets, coordinates far out, infinite and NaN,
//! a shadow sampler on a colour texture, and textures that do not take
//! the short way (float texels, mip levels).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::objects::{ProgramObject, ShaderObject, GL_FRAGMENT_SHADER};
use super::shading::{FRAGMENT_AT_A_TIME, NO_PLAIN, QUADS};

/// Fragment programs sampling texture unit 0 in several ways; none takes
/// derivatives of its own.
const PROGRAMS: &[&str] = &[
    "uniform sampler2D s;
     void main() { gl_FragColor = texture(s, gl_TexCoord[0].st * 3.0 - 1.0) * gl_Color; }",
    "uniform sampler2D s;
     void main() { gl_FragColor = textureOffset(s, gl_TexCoord[0].st, ivec2(3, -2)) + texture(s, gl_TexCoord[0].ts * 1.5); }",
    // Far out, infinite and NaN coordinates.
    "uniform sampler2D s;
     void main() { vec2 t = gl_TexCoord[0].st; vec2 far = t * 1.0e6 - 3.0e5; vec2 odd = t / (t - vec2(0.5));
       gl_FragColor = texture(s, t.x > 0.6 ? far : odd) * 0.5 + texture(s, vec2(log(t.x - 0.3), t.y)) * 0.5; }",
    // A shadow sampler on a colour texture (compared only when the
    // texture's compare mode says so).
    "uniform sampler2DShadow s;
     void main() { float d = shadow2D(s, vec3(gl_TexCoord[0].st, gl_TexCoord[0].s * gl_TexCoord[0].t)).r; gl_FragColor = vec4(d, gl_Color.g, 0.5, 1.0); }",
];

fn context(w: u32, h: u32) -> Context {
    let mut c = Context::new(w, h);
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, w as f64, 0.0, h as f64, -1.0, 1.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c
}

fn use_program(c: &mut Context, fs: &str) {
    let mut s = ShaderObject { kind: GL_FRAGMENT_SHADER, source: fs.to_string(), ..ShaderObject::default() };
    s.compile();
    assert!(s.status, "{}", s.log);
    let mut p = ProgramObject::default();
    p.link(&[(s.stage(), s.compiled.clone())]);
    assert!(p.status, "{}", p.log);
    c.objects.next_shader += 1;
    let name = c.objects.next_shader;
    c.objects.programs.insert(name, p);
    c.program = name;
}

/// How texture 1 on unit 0 is made.
#[derive(Clone, Copy, Debug)]
enum Setup {
    /// Its own filter (minification and magnification) and wrap mode.
    Own(u32, u32),
    /// A sampler object's, its own left as made.
    Sampler(u32, u32),
    /// Clamped to a border of this colour.
    Border(u32),
    /// GL_TEXTURE_COMPARE_MODE set (a colour texture).
    Compare,
    /// Mip levels, filtered between (by derivatives: the long way).
    Mipmapped,
}

fn texture(c: &mut Context, setup: Setup) {
    let (w, h) = (13u32, 9u32);
    let texels: Vec<u32> = (0..w * h).map(|i| i.wrapping_mul(2_654_435_761) ^ 0x5A5A_5A5A).collect();
    c.command(Cmd::BindTexture(1));
    c.command(Cmd::TexImage(0, w, h, texels));
    let parameter = |c: &mut Context, pname: u32, v: u32| c.command(Cmd::TexParameter(pname, [v as f32, 0.0, 0.0, 0.0]));
    let own = |c: &mut Context, filter: u32, wrap: u32| {
        for (pname, v) in [(0x2801, filter), (0x2800, filter), (0x2802, wrap), (0x2803, wrap)] {
            parameter(c, pname, v);
        }
    };
    match setup {
        Setup::Own(filter, wrap) => own(c, filter, wrap),
        Setup::Sampler(filter, wrap) => {
            own(c, 0x2600, 0x2901);
            let p = super::textures::SamplerParams { min_filter: filter, mag_filter: filter, wrap: [wrap; 3], ..Default::default() };
            c.objects.samplers.insert(3, p);
            c.unit_samplers[0] = 3;
        }
        Setup::Border(color) => {
            own(c, 0x2601, 0x812D);
            c.command(Cmd::TexParameter(GL_TEXTURE_BORDER_COLOR, raster::unpack_argb(color)));
        }
        Setup::Compare => {
            own(c, 0x2601, 0x2901);
            parameter(c, 0x884C, 0x884E); // GL_COMPARE_REF_TO_TEXTURE
        }
        Setup::Mipmapped => {
            parameter(c, 0x2801, 0x2703);
            parameter(c, 0x2800, 0x2601);
            c.command(Cmd::TexImage(1, 6, 4, (0..24).map(|i| 0xFF00_0000 | i * 0x0A_0B_0C).collect()));
            c.command(Cmd::TexImage(2, 3, 2, vec![0xFF40_8020; 6]));
            c.command(Cmd::TexImage(3, 1, 1, vec![0xFF10_2030]));
        }
    }
}

use crate::win32::raster;

/// Uneven triangles over a `w` x `h` window, a fragment at a time or a
/// quad at a time: the picture and the quads run.
fn draw(fs: &str, setup: Setup, by_fragment: bool) -> (Vec<u32>, u32) {
    let (w, h) = (45, 37);
    FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
    QUADS.with(|n| n.set((0, 0, 0)));
    let mut c = context(w, h);
    texture(&mut c, setup);
    use_program(&mut c, fs);
    let (wf, hf) = (w as f32, h as f32);
    let corners = [(0.37, 0.61, 0.0, 0.0), (wf * 0.83, 1.29, 1.0, 0.13), (wf * 0.41, hf * 0.93, 0.31, 1.0), (wf * 0.95, hf * 0.11, 0.9, 0.2), (wf * 0.99, hf * 0.97, 0.0, 0.8), (wf * 0.53, hf * 0.71, 0.6, 0.6)];
    c.command(Cmd::Begin(GL_TRIANGLES));
    for (i, &(x, y, s, t)) in corners.iter().enumerate() {
        c.command(Cmd::Color([s, t, (i % 3) as f32 * 0.5, 1.0]));
        c.command(Cmd::TexCoord([s, t, s * t, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    FRAGMENT_AT_A_TIME.with(|f| f.set(false));
    (c.color, QUADS.with(core::cell::Cell::get).0)
}

#[test]
fn plain_textures_sample_the_same_a_quad_at_a_time() {
    let setups = [
        Setup::Own(0x2600, 0x2901),
        Setup::Own(0x2601, 0x2901),
        Setup::Own(0x2601, 0x812F),
        Setup::Own(0x2600, 0x8370),
        Setup::Own(0x2601, 0x8370),
        Setup::Sampler(0x2601, 0x812F),
        Setup::Sampler(0x2600, 0x2901),
        Setup::Border(0x80FF_2040),
        Setup::Compare,
    ];
    for (i, fs) in PROGRAMS.iter().enumerate() {
        for setup in setups {
            let (quads, count) = draw(fs, setup, false);
            let (fragments, _) = draw(fs, setup, true);
            assert!(count > 100, "program {i}, {setup:?}: {count} quads");
            assert!(quads.iter().filter(|&&p| p != 0).count() > 300, "program {i}, {setup:?}: little drawn");
            let differ = quads.iter().zip(&fragments).filter(|(a, b)| a != b).count();
            assert_eq!(differ, 0, "program {i}, {setup:?}: {differ} pixels differ");
            // And quads with every sample the long way.
            NO_PLAIN.with(|n| n.set(true));
            let (long, _) = draw(fs, setup, false);
            NO_PLAIN.with(|n| n.set(false));
            assert_eq!(quads, long, "program {i}, {setup:?}");
        }
    }
}

/// The 13x9 texture over a 26x18 window, two pixels a texel (each pixel
/// centre a quarter texel from a texel's edge), nearest and repeating; a
/// fragment at a time or a quad at a time.
fn whole(fs: &str, by_fragment: bool) -> Vec<u32> {
    let (w, h) = (26, 18);
    FRAGMENT_AT_A_TIME.with(|f| f.set(by_fragment));
    let mut c = context(w, h);
    texture(&mut c, Setup::Own(0x2600, 0x2901));
    use_program(&mut c, fs);
    let (wf, hf) = (w as f32, h as f32);
    c.command(Cmd::Begin(GL_TRIANGLES));
    for (x, y) in [(0.0, 0.0), (wf, 0.0), (wf, hf), (0.0, 0.0), (wf, hf), (0.0, hf)] {
        c.command(Cmd::TexCoord([x / wf, y / hf, 0.0, 1.0]));
        c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
    }
    c.command(Cmd::End);
    FRAGMENT_AT_A_TIME.with(|f| f.set(false));
    c.color
}

#[test]
fn texel_offsets_move_the_sample_by_whole_texels() {
    // Each with the offset, and the same texels found by hand.
    let pairs = [
        (
            "uniform sampler2D s; void main() { gl_FragColor = textureOffset(s, gl_TexCoord[0].st, ivec2(3, -2)); }",
            "uniform sampler2D s; void main() { gl_FragColor = texture(s, gl_TexCoord[0].st + vec2(3.0 / 13.0, -2.0 / 9.0)); }",
        ),
        (
            "uniform sampler2D s; void main() { gl_FragColor = textureOffset(s, gl_TexCoord[0].st, ivec2(-1, 1), 0.0); }",
            "uniform sampler2D s; void main() { gl_FragColor = texture(s, gl_TexCoord[0].st + vec2(-1.0 / 13.0, 1.0 / 9.0)); }",
        ),
        (
            "uniform sampler2D s; void main() { gl_FragColor = texelFetchOffset(s, ivec2(gl_TexCoord[0].st * vec2(9.0, 6.0)), 0, ivec2(2, 1)); }",
            "uniform sampler2D s; void main() { gl_FragColor = texelFetch(s, ivec2(gl_TexCoord[0].st * vec2(9.0, 6.0)) + ivec2(2, 1), 0); }",
        ),
    ];
    for (offset, by_hand) in pairs {
        let moved = whole(offset, true);
        assert_eq!(moved, whole(by_hand, true), "{offset}");
        assert_eq!(moved, whole(offset, false), "{offset}: a quad at a time");
        let unmoved = whole(&offset.replace("Offset", "").replace(", ivec2(3, -2)", "").replace(", ivec2(-1, 1)", "").replace(", ivec2(2, 1)", ""), true);
        assert!(moved.iter().zip(&unmoved).filter(|(a, b)| a != b).count() > 300, "{offset}: not moved");
    }
}

#[test]
fn a_mipmapped_texture_still_samples_by_its_level_of_detail() {
    // Its samples take derivatives (the long way): levels past the base
    // one show, as before.
    let (quads, _) = draw(PROGRAMS[0], Setup::Mipmapped, false);
    let (level0, _) = draw(PROGRAMS[0], Setup::Own(0x2601, 0x2901), false);
    assert!(quads.iter().zip(&level0).filter(|(a, b)| a != b).count() > 100);
}
