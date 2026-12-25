//! The largest sizes the software OpenGL reports and supports: 8192, what
//! wgpu requires of GL_MAX_TEXTURE_SIZE (#2051). No test makes an
//! 8192 x 8192 texture; the extremes are 8192 x 1 and 1 x 8192.

use super::context::*;
use super::proxy::*;
use crate::win32::GuestMemory;

const OUT: u32 = 0x0060_1000;
const PIXEL: u32 = 0x0060_1800;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_RGBA: u32 = 0x1908;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_RGBA8: u32 = 0x8058;
const GL_RENDERBUFFER: u32 = 0x8D41;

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

    fn error(&mut self) -> u32 {
        self.call("glGetError", &[]) as u32
    }

    fn image(&mut self, level: u32, width: u32, height: u32) {
        let args = [GL_TEXTURE_2D, level, GL_RGBA8, width, height, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0].map(u64::from);
        self.call("glTexImage2D", &args);
    }

    /// The integers glGetIntegerv writes for `pname`.
    fn integers(&mut self, pname: u32) -> [u32; 2] {
        self.memory.write_u32(OUT, 0).unwrap();
        self.memory.write_u32(OUT + 4, 0).unwrap();
        self.call("glGetIntegerv", &[u64::from(pname), u64::from(OUT)]);
        [self.memory.read_u32(OUT).unwrap(), self.memory.read_u32(OUT + 4).unwrap()]
    }

    fn with<R>(&self, f: impl FnOnce(&Context) -> R) -> R {
        let thread = self.memory.current_thread();
        super::api::with_current(&self.ctx, thread, |c, _| f(c)).unwrap()
    }
}

#[test]
fn every_getter_reports_8192_for_the_largest_size() {
    let mut gl = Gl::new();
    // GL_MAX_TEXTURE_SIZE, GL_MAX_RENDERBUFFER_SIZE, GL_MAX_CUBE_MAP_TEXTURE_SIZE,
    // GL_MAX_RECTANGLE_TEXTURE_SIZE.
    for pname in [0x0D33, 0x84E8, 0x851C, 0x84F8] {
        assert_eq!(gl.integers(pname)[0], 8192, "glGetIntegerv {pname:#x}");
        gl.call("glGetInteger64v", &[u64::from(pname), u64::from(OUT)]);
        assert_eq!(gl.memory.read_u64(OUT).unwrap(), 8192, "glGetInteger64v {pname:#x}");
        gl.call("glGetFloatv", &[u64::from(pname), u64::from(OUT)]);
        assert_eq!(f32::from_bits(gl.memory.read_u32(OUT).unwrap()), 8192.0, "glGetFloatv {pname:#x}");
        gl.call("glGetDoublev", &[u64::from(pname), u64::from(OUT)]);
        assert_eq!(f64::from_bits(gl.memory.read_u64(OUT).unwrap()), 8192.0, "glGetDoublev {pname:#x}");
    }
    // GL_MAX_VIEWPORT_DIMS: both.
    assert_eq!(gl.integers(0x0D3A), [8192, 8192]);
    // The 3D size has a limit of its own, and the layers too.
    assert_eq!(gl.integers(0x8073)[0], MAX_3D_TEXTURE_SIZE);
    assert_eq!(gl.integers(0x88FF)[0], MAX_ARRAY_TEXTURE_LAYERS);
    assert_eq!((MAX_TEXTURE_SIZE, MAX_RENDERBUFFER_SIZE, MAX_CUBE_MAP_TEXTURE_SIZE), (8192, 8192, 8192));
    assert_eq!(gl.error(), 0);
}

#[test]
fn a_texture_8192_wide_or_high_takes_its_last_texel() {
    for (width, height) in [(8192, 1), (1, 8192)] {
        let mut gl = Gl::new();
        gl.image(0, width, height);
        assert_eq!(gl.error(), 0, "{width} x {height}");
        // The last texel, written through glTexSubImage2D.
        gl.memory.write_bytes(PIXEL, &[10, 20, 30, 255]).unwrap();
        let args = [GL_TEXTURE_2D, 0, width - 1, height - 1, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, PIXEL].map(u64::from);
        // (x and y of the last texel: one of them is 0.)
        gl.call("glTexSubImage2D", &args);
        assert_eq!(gl.error(), 0);
        let (texel, size) = gl.with(|c| {
            let t = &c.textures[&1];
            (t.levels.first().map(|l| l.2[l.2.len() - 1]).unwrap_or(t.texels[t.texels.len() - 1]), (t.width, t.height))
        });
        assert_eq!(size, (width, height));
        assert_eq!(texel, 0xFF0A_141E, "{width} x {height}");
        // Sampled at the middle of that last texel.
        let coord = [(width as f32 - 0.5) / width as f32, (height as f32 - 0.5) / height as f32, 0.0, 0.0];
        let got = gl.with(|c| c.textures[&1].sample(coord, Some(0.0), None, [0; 3]));
        assert_eq!(got.map(|v| (v * 255.0).round() as u32), [10, 20, 30, 255], "{width} x {height}");
        // A texel before it is still the white of an image with no data.
        assert_eq!(gl.with(|c| c.textures[&1].texels[0]), 0xFFFF_FFFF);
    }
}

#[test]
fn an_image_one_past_8192_is_invalid_value_and_8192_is_taken() {
    let mut gl = Gl::new();
    for (width, height) in [(8193, 1), (1, 8193), (8193, 8193)] {
        gl.image(0, width, height);
        assert_eq!(gl.error(), GL_INVALID_VALUE, "{width} x {height}");
    }
    gl.image(0, 8192, 1);
    assert_eq!(gl.error(), 0);
    // The copy and 1D routes agree.
    gl.call("glTexImage1D", &[0x0DE0, 0, u64::from(GL_RGBA8), 8193, 0, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_BYTE), 0]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    gl.call("glCopyTexImage2D", &[u64::from(GL_TEXTURE_2D), 0, u64::from(GL_RGBA8), 0, 0, 8193, 1, 0]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    // Proxies say the same.
    let proxy = |gl: &mut Gl, width: u32| {
        let args = [u64::from(GL_PROXY_TEXTURE_2D), 0, u64::from(GL_RGBA8), u64::from(width), 1, 0, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_BYTE), 0];
        gl.call("glTexImage2D", &args);
        gl.call("glGetTexLevelParameteriv", &[u64::from(GL_PROXY_TEXTURE_2D), 0, 0x1000, u64::from(OUT)]);
        gl.memory.read_u32(OUT).unwrap()
    };
    assert_eq!(proxy(&mut gl, 8192), 8192);
    assert_eq!(proxy(&mut gl, 8193), 0);
    assert_eq!(gl.error(), 0);
}

#[test]
fn a_texture_has_14_levels_and_the_15th_is_invalid_value() {
    let mut gl = Gl::new();
    assert_eq!(MAX_TEXTURE_SIZE.ilog2() + 1, 14);
    // Level 13 is 1 x 1 of an 8192 one; each level before it has half
    // the size of the one before.
    gl.image(0, 8192, 1);
    for level in 1..=13 {
        gl.image(level, 8192 >> level, 1);
        assert_eq!(gl.error(), 0, "level {level}");
    }
    gl.image(14, 1, 1);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    // Level 1 may not be as wide as level 0 may.
    gl.image(1, 8192, 1);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    // glGenerateMipmap of an 8192 x 1 image makes 13 more.
    gl.image(0, 8192, 1);
    gl.call("glGenerateMipmap", &[u64::from(GL_TEXTURE_2D)]);
    assert_eq!(gl.error(), 0);
    let widths: Vec<u32> = gl.with(|c| c.textures[&1].levels.iter().map(|l| l.0).collect());
    assert_eq!(widths, (1..=13).map(|l| 8192u32 >> l).collect::<Vec<_>>());
}

#[test]
fn a_renderbuffer_up_to_8192_is_taken_and_past_it_is_invalid_value() {
    let mut gl = Gl::new();
    gl.call("glBindRenderbuffer", &[u64::from(GL_RENDERBUFFER), 1]);
    gl.call("glRenderbufferStorage", &[u64::from(GL_RENDERBUFFER), 0x8058, 8192, 1]);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.with(|c| c.objects.renderbuffers[&1].width), 8192);
    gl.call("glRenderbufferStorage", &[u64::from(GL_RENDERBUFFER), 0x8058, 8193, 1]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    assert_eq!(gl.with(|c| c.objects.renderbuffers[&1].width), 8192);
}

#[test]
fn memory_that_cannot_be_had_is_out_of_memory_and_not_a_panic() {
    assert!(super::api::texels_available(1 << 20));
    assert!(!super::api::texels_available(usize::MAX / 2));
    // The count of the largest image is computed in usize.
    assert_eq!(super::api::TEXELS_LARGEST, 8192 * 8192);
    assert!(!super::api::too_many_texels([8192, 8192, 1]));
    assert!(super::api::too_many_texels([8192, 8192, 2]));
}
