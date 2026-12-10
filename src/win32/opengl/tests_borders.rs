//! Texture borders (OpenGL 2.1 sections 3.8.1, 3.8.7, 3.8.8, #279):
//! texture coordinates address the inner image, and border texels are
//! read only where a filter reaches past it.
//!
//! The images here are inner texels red and border texels green, the
//! border colour blue: a sample's red is the weight it gave the image,
//! its green the weight of border texels, its blue the border colour's.

use super::context::{Cmd, Context, Texture, GL_INVALID_VALUE};
use super::textures::{binding_target, TexUpload, GL_TEXTURE_1D, GL_TEXTURE_2D, GL_TEXTURE_3D, GL_TEXTURE_CUBE_MAP, GL_TEXTURE_CUBE_MAP_POSITIVE_X};
use crate::win32::GuestMemory;

/// Inner texels: red. Border texels: green. GL_TEXTURE_BORDER_COLOR: blue.
const I: u32 = 0xFFFF_0000;
const B: u32 = 0xFF00_FF00;
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

const GL_NEAREST: u32 = 0x2600;
const GL_LINEAR: u32 = 0x2601;
const GL_LINEAR_MIPMAP_NEAREST: u32 = 0x2701;
const GL_REPEAT: u32 = 0x2901;
const GL_CLAMP: u32 = 0x2900;
const GL_CLAMP_TO_EDGE: u32 = 0x812F;
const GL_CLAMP_TO_BORDER: u32 = 0x812D;
const GL_MIRRORED_REPEAT: u32 = 0x8370;

/// A `w` x `h` x `d` image given border in: `inner` inside, B on the
/// border of each bordered axis.
fn image(size: [u32; 3], axes: [bool; 3], inner: &dyn Fn(u32, u32, u32) -> u32) -> Vec<u32> {
    let [w, h, d] = size;
    let b = axes.map(u32::from);
    let mut out = Vec::new();
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                let edge = |v: u32, n: u32, b: u32| b > 0 && (v == 0 || v == n - 1);
                out.push(if edge(x, w, b[0]) || edge(y, h, b[1]) || edge(z, d, b[2]) { B } else { inner(x - b[0], y - b[1], z - b[2]) });
            }
        }
    }
    out
}

fn texture(target: u32, size: [u32; 3], texels: Vec<u32>, border: u32) -> Texture {
    let mut t = Texture { target: binding_target(target), border: BLUE, ..Texture::default() };
    let up = TexUpload { target, level: 0, internal: 0x8058, size, offset: None, texels, floats: None, border, stencil: None };
    assert!(t.upload(up));
    t
}

fn set(t: &mut Texture, wrap: u32, filter: u32) {
    (t.wrap_s, t.wrap_t, t.wrap_r) = (wrap, wrap, wrap);
    (t.min_filter, t.mag_filter) = (filter, filter);
}

fn sample(t: &mut Texture, wrap: u32, filter: u32, coord: [f32; 3]) -> [f32; 4] {
    set(t, wrap, filter);
    t.sample([coord[0], coord[1], coord[2], 0.0], None, None, [0; 3])
}

#[track_caller]
fn close(got: [f32; 4], want: [f32; 3]) {
    let want = [want[0], want[1], want[2], 1.0];
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-4), "got {got:?}, want {want:?}");
}

/// A 2 x 2 image with a border of 1: 4 x 4 texels given.
fn square() -> Texture {
    texture(GL_TEXTURE_2D, [4, 4, 1], image([4, 4, 1], [true, true, false], &|_, _, _| I), 1)
}

#[test]
fn a_bordered_image_keeps_its_inner_texels_as_the_level() {
    let t = square();
    assert_eq!((t.width, t.height, t.layers), (2, 2, 1));
    assert_eq!(t.texels, vec![I; 4]);
    assert_eq!(t.border_of(0), 1);
    // glGetTexImage's image: the whole one given, border in.
    let (size, texels) = t.image_with_border(0, None);
    assert_eq!(size, [4, 4, 1]);
    assert_eq!(texels.iter().map(|&c| crate::win32::raster::pack_argb(c)).collect::<Vec<_>>(), image([4, 4, 1], [true, true, false], &|_, _, _| I));
}

#[test]
fn coordinates_address_the_inner_image_not_the_border() {
    // Inner texels red, green, blue, white (bottom row first).
    let inner = [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FFFF];
    let border = 0xFF80_8080;
    let mut given = vec![border; 16];
    for (i, &c) in inner.iter().enumerate() {
        let (x, y) = (i % 2 + 1, i / 2 + 1);
        given[y * 4 + x] = c;
    }
    let mut t = texture(GL_TEXTURE_2D, [4, 4, 1], given, 1);
    // s = 0.1 is u = 0.2 of the 2-texel image: texel 0. Read as one 4 x
    // 4 image it would be texel 0 of the given one, the border.
    close(sample(&mut t, GL_REPEAT, GL_NEAREST, [0.1, 0.1, 0.0]), [1.0, 0.0, 0.0]);
    close(sample(&mut t, GL_REPEAT, GL_NEAREST, [0.9, 0.1, 0.0]), [0.0, 1.0, 0.0]);
    close(sample(&mut t, GL_REPEAT, GL_NEAREST, [0.1, 0.9, 0.0]), [0.0, 0.0, 1.0]);
    close(sample(&mut t, GL_REPEAT, GL_NEAREST, [0.9, 0.9, 0.0]), [1.0, 1.0, 1.0]);
    // Linear at the centre: the four inner texels a quarter each.
    close(sample(&mut t, GL_REPEAT, GL_LINEAR, [0.5, 0.5, 0.0]), [0.5, 0.5, 0.5]);
}

#[test]
fn gl_repeat_wraps_within_the_image_and_never_reads_the_border() {
    let mut t = square();
    // u = -0.5: texels -1 and 0, which repeat makes 1 and 0.
    close(sample(&mut t, GL_REPEAT, GL_LINEAR, [0.0, 0.5, 0.0]), [1.0, 0.0, 0.0]);
    close(sample(&mut t, GL_REPEAT, GL_LINEAR, [0.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
    close(sample(&mut t, GL_REPEAT, GL_NEAREST, [-0.1, 1.1, 0.0]), [1.0, 0.0, 0.0]);
}

#[test]
fn gl_clamp_with_linear_filtering_blends_the_border_texels_at_the_edge() {
    let mut t = square();
    // s = 0: texels -1 (border) and 0, half each; t = 0.5 inside.
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.0, 0.5, 0.0]), [0.5, 0.5, 0.0]);
    // Clamped to [0, 1] first: far outside is the edge.
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [-3.0, 0.5, 0.0]), [0.5, 0.5, 0.0]);
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [1.0, 0.5, 0.0]), [0.5, 0.5, 0.0]);
    // The corner: one inner texel of four.
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.0, 0.0, 0.0]), [0.25, 0.75, 0.0]);
    // A quarter texel in: u - 1/2 = -0.25 + ... (s = 0.125, u = 0.25).
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.125, 0.5, 0.0]), [0.75, 0.25, 0.0]);
}

#[test]
fn gl_clamp_with_nearest_filtering_reads_only_the_image() {
    let mut t = square();
    close(sample(&mut t, GL_CLAMP, GL_NEAREST, [0.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
    // s = 1: the last texel (equation 3.20), not the border.
    close(sample(&mut t, GL_CLAMP, GL_NEAREST, [1.0, 1.0, 0.0]), [1.0, 0.0, 0.0]);
    close(sample(&mut t, GL_CLAMP, GL_NEAREST, [5.0, -5.0, 0.0]), [1.0, 0.0, 0.0]);
}

#[test]
fn gl_clamp_to_edge_never_reads_the_border() {
    let mut t = square();
    for filter in [GL_NEAREST, GL_LINEAR] {
        for s in [-2.0, 0.0, 1.0, 3.0] {
            close(sample(&mut t, GL_CLAMP_TO_EDGE, filter, [s, s, 0.0]), [1.0, 0.0, 0.0]);
        }
    }
}

#[test]
fn gl_clamp_to_border_reads_the_border_texels_not_the_border_colour() {
    let mut t = square();
    // Clamped to [-1/4, 5/4]: u = -0.5 is texel -1, the border.
    close(sample(&mut t, GL_CLAMP_TO_BORDER, GL_NEAREST, [-1.0, 0.5, 0.0]), [0.0, 1.0, 0.0]);
    close(sample(&mut t, GL_CLAMP_TO_BORDER, GL_NEAREST, [2.0, 0.5, 0.0]), [0.0, 1.0, 0.0]);
    close(sample(&mut t, GL_CLAMP_TO_BORDER, GL_LINEAR, [-1.0, 0.5, 0.0]), [0.0, 1.0, 0.0]);
    close(sample(&mut t, GL_CLAMP_TO_BORDER, GL_LINEAR, [0.0, 0.5, 0.0]), [0.5, 0.5, 0.0]);
    close(sample(&mut t, GL_CLAMP_TO_BORDER, GL_LINEAR, [-1.0, -1.0, 0.0]), [0.0, 1.0, 0.0]);
    // The same image without a border: the border colour there.
    let mut plain = texture(GL_TEXTURE_2D, [2, 2, 1], vec![I; 4], 0);
    close(sample(&mut plain, GL_CLAMP_TO_BORDER, GL_NEAREST, [-1.0, 0.5, 0.0]), BLUE[..3].try_into().unwrap());
}

#[test]
fn gl_mirrored_repeat_mirrors_and_reads_the_border_at_the_edge() {
    let mut t = square();
    // s = 1.5 mirrors to 0.5: the middle, inside.
    close(sample(&mut t, GL_MIRRORED_REPEAT, GL_LINEAR, [1.5, 0.5, 0.0]), [1.0, 0.0, 0.0]);
    // s = 0: i0 = -1 is not wrapped (section 3.8.8): the border texel.
    close(sample(&mut t, GL_MIRRORED_REPEAT, GL_LINEAR, [0.0, 0.5, 0.0]), [0.5, 0.5, 0.0]);
    close(sample(&mut t, GL_MIRRORED_REPEAT, GL_NEAREST, [-0.1, 0.5, 0.0]), [1.0, 0.0, 0.0]);
}

#[test]
fn a_1d_image_has_its_border_in_s_only() {
    let given = vec![B, I, I, B];
    let mut t = texture(GL_TEXTURE_1D, [4, 1, 1], given, 1);
    assert_eq!((t.width, t.height), (2, 1));
    assert_eq!(t.texels, vec![I; 2]);
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.0, 0.0, 0.0]), [0.5, 0.5, 0.0]);
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.5, 0.0, 0.0]), [1.0, 0.0, 0.0]);
    close(sample(&mut t, GL_CLAMP_TO_BORDER, GL_NEAREST, [1.2, 0.0, 0.0]), [0.0, 1.0, 0.0]);
    assert_eq!(t.image_with_border(0, None).0, [4, 1, 1]);
}

#[test]
fn a_3d_image_has_its_border_in_r_too() {
    let axes = [true, true, true];
    let mut t = texture(GL_TEXTURE_3D, [4, 4, 4], image([4, 4, 4], axes, &|_, _, _| I), 1);
    assert_eq!((t.width, t.height, t.layers_of(0)), (2, 2, 2));
    assert_eq!(t.texels, vec![I; 8]);
    close(sample(&mut t, GL_CLAMP, GL_NEAREST, [0.1, 0.1, 0.1]), [1.0, 0.0, 0.0]);
    // r = 0: slices -1 (border) and 0, half each.
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.5, 0.5, 0.0]), [0.5, 0.5, 0.0]);
    // A corner of the cube: one texel of eight inside.
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.0, 0.0, 0.0]), [0.125, 0.875, 0.0]);
    close(sample(&mut t, GL_CLAMP_TO_EDGE, GL_LINEAR, [0.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
    let (size, texels) = t.image_with_border(0, None);
    assert_eq!(size, [4, 4, 4]);
    assert_eq!(texels.len(), 64);
}

#[test]
fn a_cube_map_face_has_its_own_border() {
    let mut t = Texture { target: GL_TEXTURE_CUBE_MAP, border: BLUE, ..Texture::default() };
    for face in 0..6 {
        let up = TexUpload {
            target: GL_TEXTURE_CUBE_MAP_POSITIVE_X + face,
            level: 0,
            internal: 0x8058,
            size: [4, 4, 1],
            offset: None,
            texels: image([4, 4, 1], [true, true, false], &|_, _, _| I),
            floats: None,
            border: 1,
            stencil: None,
        };
        assert!(t.upload(up));
    }
    assert_eq!((t.width, t.height, t.layers_of(0)), (2, 2, 6));
    // +X, at its face's s = 0 (direction (1, 0, 1)): its border texel half.
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [1.0, 0.0, 1.0]), [0.5, 0.5, 0.0]);
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
    let (size, texels) = t.image_with_border(0, Some(3));
    assert_eq!((size, texels.len()), ([4, 4, 1], 16));
}

#[test]
fn each_mip_level_has_its_own_border() {
    let mut t = texture(GL_TEXTURE_2D, [6, 6, 1], image([6, 6, 1], [true, true, false], &|_, _, _| I), 1);
    // Level 1: 2 x 2 inside, its border yellow.
    let yellow = 0xFFFF_FF00;
    let level1: Vec<u32> = image([4, 4, 1], [true, true, false], &|_, _, _| I).into_iter().map(|c| if c == B { yellow } else { c }).collect();
    assert!(t.upload(TexUpload { target: GL_TEXTURE_2D, level: 1, internal: 0x8058, size: [4, 4, 1], offset: None, texels: level1, floats: None, border: 1, stencil: None }));
    // Level 2: 1 x 1, no border.
    assert!(t.upload(TexUpload { target: GL_TEXTURE_2D, level: 2, internal: 0x8058, size: [1, 1, 1], offset: None, texels: vec![I], floats: None, border: 0, stencil: None }));
    assert_eq!(t.level(1).0, 2);
    assert_eq!((t.border_of(0), t.border_of(1), t.border_of(2)), (1, 1, 0));
    set(&mut t, GL_CLAMP, GL_LINEAR_MIPMAP_NEAREST);
    // Level of detail 0 magnifies: GL_TEXTURE_MAG_FILTER's filter.
    t.mag_filter = GL_LINEAR;
    let at = |t: &Texture, lod: f32, s: f32| t.sample([s, 0.5, 0.0, 0.0], Some(lod), None, [0; 3]);
    // Level 0 (4 texels): s = 0 is half its border.
    close(at(&t, 0.0, 0.0), [0.5, 0.5, 0.0]);
    // Level 1: half its own (yellow) border.
    close(at(&t, 1.0, 0.0), [1.0, 0.5, 0.0]);
    // Level 2 has none: GL_CLAMP of a border-less level clamps to its
    // edge texel (as drivers do, #287), no border texel nor colour.
    close(at(&t, 2.0, 0.0), [1.0, 0.0, 0.0]);
}

#[test]
fn generated_mip_levels_keep_the_border() {
    let mut t = square();
    t.generate_mipmaps();
    assert_eq!(t.level(1).0, 1);
    assert_eq!(t.border_of(1), 1);
    set(&mut t, GL_CLAMP, GL_LINEAR_MIPMAP_NEAREST);
    // Level 1: one red texel inside a green border.
    close(t.sample([0.0, 0.5, 0.0, 0.0], Some(1.0), None, [0; 3]), [0.5, 0.5, 0.0]);
    let (size, texels) = t.image_with_border(1, None);
    assert_eq!(size, [3, 3, 1]);
    assert_eq!(texels.iter().filter(|c| **c == [0.0, 1.0, 0.0, 1.0]).count(), 8);
}

#[test]
fn a_sub_image_counts_its_offset_from_the_border() {
    let mut t = square();
    let white = 0xFFFF_FFFF;
    // The border's corner texel (-1, -1).
    let up = TexUpload { target: GL_TEXTURE_2D, level: 0, internal: 0, size: [1, 1, 1], offset: Some([-1, -1, 0]), texels: vec![white], floats: None, border: 0, stencil: None };
    assert!(t.upload(up));
    assert_eq!(t.texels, vec![I; 4]);
    // The corner: a quarter inner, a half green border, a quarter white.
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.0, 0.0, 0.0]), [0.5, 0.75, 0.25]);
    // The whole image again, border in: from (-1, -1), 4 x 4.
    let blue = 0xFF00_00FF;
    let up = TexUpload { target: GL_TEXTURE_2D, level: 0, internal: 0, size: [4, 4, 1], offset: Some([-1, -1, 0]), texels: vec![blue; 16], floats: None, border: 0, stencil: None };
    assert!(t.upload(up));
    assert_eq!(t.texels, vec![blue; 4]);
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.0, 0.0, 0.0]), [0.0, 0.0, 1.0]);
    // Past the border: GL_INVALID_VALUE, nothing written.
    let up = TexUpload { target: GL_TEXTURE_2D, level: 0, internal: 0, size: [1, 1, 1], offset: Some([-2, 0, 0]), texels: vec![white], floats: None, border: 0, stencil: None };
    assert!(!t.upload(up));
    let up = TexUpload { target: GL_TEXTURE_2D, level: 0, internal: 0, size: [2, 1, 1], offset: Some([2, 0, 0]), texels: vec![white; 2], floats: None, border: 0, stencil: None };
    assert!(!t.upload(up));
}

#[test]
fn an_image_without_a_border_forgets_the_level_s_border() {
    let mut t = square();
    assert!(t.upload(TexUpload { target: GL_TEXTURE_2D, level: 0, internal: 0x8058, size: [2, 2, 1], offset: None, texels: vec![I; 4], floats: None, border: 0, stencil: None }));
    assert_eq!(t.border_of(0), 0);
    // GL_CLAMP of a border-less image: the edge texel (as drivers do).
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.0, 0.5, 0.0]), [1.0, 0.0, 0.0]);
    // An image smaller than its two borders: refused.
    assert!(!t.upload(TexUpload { target: GL_TEXTURE_2D, level: 0, internal: 0x8058, size: [1, 1, 1], offset: None, texels: vec![I], floats: None, border: 1, stencil: None }));
}

#[test]
fn a_float_texture_keeps_its_border_texels_unclamped() {
    let floats: Vec<[f32; 4]> = image([4, 4, 1], [true, true, false], &|_, _, _| I).iter().map(|&c| if c == B { [0.0, 4.0, 0.0, 1.0] } else { [2.0, 0.0, 0.0, 1.0] }).collect();
    let texels = floats.iter().map(|&c| crate::win32::raster::pack_argb(c)).collect();
    let mut t = Texture { target: GL_TEXTURE_2D, border: BLUE, ..Texture::default() };
    assert!(t.upload(TexUpload { target: GL_TEXTURE_2D, level: 0, internal: 0x8814, size: [4, 4, 1], offset: None, texels, floats: Some(floats), border: 1, stencil: None }));
    assert_eq!(t.floats.as_deref(), Some(&[[2.0, 0.0, 0.0, 1.0]; 4][..]));
    close(sample(&mut t, GL_CLAMP, GL_LINEAR, [0.0, 0.5, 0.0]), [1.0, 2.0, 0.0]);
}

// Through opengl32's call path.

const PIXELS: u32 = 0x0060_2000;
const OUT: u32 = 0x0060_8000;
const GL_RGBA8: u64 = 0x8058;
const GL_RGBA: u64 = 0x1908;
const GL_UNSIGNED_BYTE: u64 = 0x1401;

struct Gl {
    ctx: crate::win32::ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
}

impl Gl {
    fn new() -> Gl {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        super::api::make_current(&ctx, thread, Context::new(8, 8));
        let mut gl = Gl { ctx, memory };
        gl.call("glBindTexture", &[u64::from(GL_TEXTURE_2D), 1]);
        gl
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        super::api::call(&self.ctx, &mut self.memory, name, args, false).map_or(0, |o| u64::from(o.value))
    }

    fn with<R>(&self, f: impl FnOnce(&Context) -> R) -> R {
        let thread = self.memory.current_thread();
        super::api::with_current(&self.ctx, thread, |c, _| f(c)).unwrap()
    }

    fn error(&mut self) -> u32 {
        self.call("glGetError", &[]) as u32
    }

    /// Texels as RGBA bytes at PIXELS.
    fn put(&mut self, texels: &[u32]) {
        let bytes: Vec<u8> = texels.iter().flat_map(|&c| [(c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8]).collect();
        self.memory.write_bytes(PIXELS, &bytes).unwrap();
    }

    /// glGetTexImage of `target`'s level as ARGB texels (`n` of them).
    fn get(&mut self, target: u32, level: u64, n: usize) -> Vec<u32> {
        self.memory.write_bytes(OUT, &vec![0xAB; n * 4 + 4]).unwrap();
        self.call("glGetTexImage", &[u64::from(target), level, GL_RGBA, GL_UNSIGNED_BYTE, u64::from(OUT)]);
        let bytes = self.memory.read_bytes(OUT, n * 4).unwrap();
        bytes.chunks(4).map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]])).collect()
    }

    /// glGetTexLevelParameteriv of `target`'s `level`.
    fn level(&mut self, target: u32, level: u32, pname: u32) -> u32 {
        self.call("glGetTexLevelParameteriv", &[u64::from(target), u64::from(level), u64::from(pname), u64::from(OUT)]);
        self.memory.read_u32(OUT).unwrap()
    }

    /// GL_TEXTURE_WIDTH, HEIGHT, DEPTH and BORDER of level 0.
    fn sizes(&mut self, target: u32) -> [u32; 4] {
        [0x1000, 0x1001, 0x8071, 0x1005].map(|p| self.level(target, 0, p))
    }

    fn texture(&self) -> Texture {
        self.with(|c| c.textures[&1].clone())
    }
}

#[test]
fn gl_tex_image_2d_with_a_border_through_opengl32() {
    let mut gl = Gl::new();
    let given = image([4, 4, 1], [true, true, false], &|x, y, _| 0xFF00_0000 | (x << 16) | (y << 8) | 0x10);
    gl.put(&given);
    gl.call("glTexImage2D", &[u64::from(GL_TEXTURE_2D), 0, GL_RGBA8, 4, 4, 1, GL_RGBA, GL_UNSIGNED_BYTE, u64::from(PIXELS)]);
    assert_eq!(gl.error(), 0);
    let t = gl.texture();
    assert_eq!((t.width, t.height, t.border_of(0)), (2, 2, 1));
    assert_eq!(t.texels, vec![0xFF00_0010, 0xFF01_0010, 0xFF00_0110, 0xFF01_0110]);
    // Its sizes count the border on both sides (table 6.20).
    assert_eq!(gl.sizes(GL_TEXTURE_2D), [4, 4, 1, 1]);
    // glGetTexImage: the whole image back, border in.
    assert_eq!(gl.get(GL_TEXTURE_2D, 0, 16), given);
    // A sub-image at the border's corner (-1, -1).
    gl.put(&[0xFFFF_FFFF]);
    gl.call("glTexSubImage2D", &[u64::from(GL_TEXTURE_2D), 0, (-1i32) as u32 as u64, (-1i32) as u32 as u64, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, u64::from(PIXELS)]);
    assert_eq!(gl.error(), 0);
    let mut want = given.clone();
    want[0] = 0xFFFF_FFFF;
    assert_eq!(gl.get(GL_TEXTURE_2D, 0, 16), want);
    // Past the border.
    gl.call("glTexSubImage2D", &[u64::from(GL_TEXTURE_2D), 0, (-2i32) as u32 as u64, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, u64::from(PIXELS)]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    // A border-less image again: no border, glGetTexImage its 2 x 2.
    gl.put(&[I; 4]);
    gl.call("glTexImage2D", &[u64::from(GL_TEXTURE_2D), 0, GL_RGBA8, 2, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, u64::from(PIXELS)]);
    assert_eq!(gl.texture().border_of(0), 0);
    assert_eq!(gl.get(GL_TEXTURE_2D, 0, 4), vec![I; 4]);
}

#[test]
fn gl_tex_image_1d_and_3d_with_a_border_through_opengl32() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_1D), 2]);
    gl.put(&[B, I, I, B]);
    gl.call("glTexImage1D", &[u64::from(GL_TEXTURE_1D), 0, GL_RGBA8, 4, 1, GL_RGBA, GL_UNSIGNED_BYTE, u64::from(PIXELS)]);
    let t = gl.with(|c| c.textures[&2].clone());
    assert_eq!((t.width, t.texels.clone(), t.border_of(0)), (2, vec![I; 2], 1));
    assert_eq!(gl.get(GL_TEXTURE_1D, 0, 4), vec![B, I, I, B]);
    assert_eq!(gl.sizes(GL_TEXTURE_1D), [4, 1, 1, 1]);

    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_3D), 3]);
    let given = image([4, 4, 4], [true, true, true], &|_, _, _| I);
    gl.put(&given);
    gl.call("glTexImage3D", &[u64::from(GL_TEXTURE_3D), 0, GL_RGBA8, 4, 4, 4, 1, GL_RGBA, GL_UNSIGNED_BYTE, u64::from(PIXELS)]);
    assert_eq!(gl.error(), 0);
    let t = gl.with(|c| c.textures[&3].clone());
    assert_eq!((t.width, t.height, t.layers_of(0), t.border_of(0)), (2, 2, 2, 1));
    assert_eq!(gl.get(GL_TEXTURE_3D, 0, 64), given);
    assert_eq!(gl.sizes(GL_TEXTURE_3D), [4, 4, 4, 1]);
}

#[test]
fn gl_copy_tex_image_with_a_border_through_opengl32() {
    let mut gl = Gl::new();
    // The framebuffer red, its pixel (0, 0) green.
    gl.call("glClearColor", &[1.0f32.to_bits().into(), 0, 0, 1.0f32.to_bits().into()]);
    gl.call("glClear", &[0x4000]);
    gl.call("glEnable", &[0x0C11]); // GL_SCISSOR_TEST
    gl.call("glScissor", &[0, 0, 1, 1]);
    gl.call("glClearColor", &[0, 1.0f32.to_bits().into(), 0, 1.0f32.to_bits().into()]);
    gl.call("glClear", &[0x4000]);
    gl.call("glDisable", &[0x0C11]);
    gl.call("glCopyTexImage2D", &[u64::from(GL_TEXTURE_2D), 0, GL_RGBA8, 0, 0, 4, 4, 1]);
    assert_eq!(gl.error(), 0);
    let t = gl.texture();
    assert_eq!((t.width, t.height, t.border_of(0)), (2, 2, 1));
    assert_eq!(gl.sizes(GL_TEXTURE_2D), [4, 4, 1, 1]);
    // The framebuffer's (0, 0) is the border's corner (-1, -1).
    assert_eq!(t.texels, vec![I; 4]);
    let mut want = vec![I; 16];
    want[0] = B;
    assert_eq!(gl.get(GL_TEXTURE_2D, 0, 16), want);
    // glCopyTexSubImage2D into the border: (-1, 0) from the green pixel.
    gl.call("glCopyTexSubImage2D", &[u64::from(GL_TEXTURE_2D), 0, (-1i32) as u32 as u64, 0, 0, 0, 1, 1]);
    assert_eq!(gl.error(), 0);
    want[4] = B;
    assert_eq!(gl.get(GL_TEXTURE_2D, 0, 16), want);

    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_1D), 2]);
    gl.call("glCopyTexImage1D", &[u64::from(GL_TEXTURE_1D), 0, GL_RGBA8, 0, 0, 4, 1]);
    assert_eq!(gl.error(), 0);
    let t = gl.with(|c| c.textures[&2].clone());
    assert_eq!((t.width, t.texels.clone(), t.border_of(0)), (2, vec![I; 2], 1));
    assert_eq!(gl.get(GL_TEXTURE_1D, 0, 4), vec![B, I, I, I]);
    gl.call("glCopyTexSubImage1D", &[u64::from(GL_TEXTURE_1D), 0, 2, 0, 0, 1]);
    assert_eq!(gl.get(GL_TEXTURE_1D, 0, 4), vec![B, I, I, B]);
}

#[test]
fn a_bordered_texture_draws_its_border_at_the_edge_with_gl_clamp() {
    let mut gl = Gl::new();
    gl.put(&image([4, 4, 1], [true, true, false], &|_, _, _| I));
    gl.call("glTexImage2D", &[u64::from(GL_TEXTURE_2D), 0, GL_RGBA8, 4, 4, 1, GL_RGBA, GL_UNSIGNED_BYTE, u64::from(PIXELS)]);
    let thread = gl.memory.current_thread();
    let colour = super::api::with_current(&gl.ctx, thread, |c, _| {
        c.command(Cmd::TexParameter(0x2802, [GL_CLAMP as f32, 0.0, 0.0, 0.0]));
        c.command(Cmd::TexParameter(0x2803, [GL_CLAMP as f32, 0.0, 0.0, 0.0]));
        c.command(Cmd::TexParameter(0x2801, [GL_LINEAR as f32, 0.0, 0.0, 0.0]));
        c.command(Cmd::Enable(GL_TEXTURE_2D, true));
        // The whole viewport at s = 0, t = 0.5.
        c.command(Cmd::Begin(7)); // GL_QUADS
        c.command(Cmd::Color([1.0; 4]));
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            c.command(Cmd::TexCoord([0.0, 0.5, 0.0, 1.0]));
            c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
        }
        c.command(Cmd::End);
        c.read(4, 4).unwrap()
    })
    .unwrap();
    let rgb = [colour[0], colour[1], colour[2]].map(|v| (v * 255.0).round() as u8);
    assert_eq!(rgb, [128, 128, 0], "half the image's red, half its border's green");
}
