//! Proxy texture targets (OpenGL 2.1 section 3.8.1, #273).

use super::context::*;
use super::proxy::*;
use crate::win32::GuestMemory;

const OUT: u32 = 0x0060_1000;
const GL_COMPILE: u64 = 0x1300;
const GL_COMPILE_AND_EXECUTE: u64 = 0x1301;
const GL_RGBA8: u64 = 0x8058;
const GL_RGBA: u64 = 0x1908;
const GL_UNSIGNED_BYTE: u64 = 0x1401;
const GL_TEXTURE_2D: u64 = 0x0DE1;

const GL_TEXTURE_WIDTH: u32 = 0x1000;
const GL_TEXTURE_HEIGHT: u32 = 0x1001;
const GL_TEXTURE_DEPTH: u32 = 0x8071;
const GL_TEXTURE_INTERNAL_FORMAT: u32 = 0x1003;
const GL_TEXTURE_BORDER: u32 = 0x1005;
const GL_TEXTURE_RED_SIZE: u32 = 0x805C;
const GL_TEXTURE_SAMPLES: u32 = 0x9106;

struct Gl {
    ctx: crate::win32::ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
}

impl Gl {
    fn new() -> Gl {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        super::api::make_current(&ctx, thread, Context::new(8, 8));
        Gl { ctx, memory }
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

    fn tex_image_2d(&mut self, target: u32, level: i32, width: i32, height: i32, border: i32) {
        let args = [u64::from(target), level as u32 as u64, GL_RGBA8, width as u32 as u64, height as u32 as u64, border as u32 as u64, GL_RGBA, GL_UNSIGNED_BYTE, 0];
        self.call("glTexImage2D", &args);
    }

    fn level(&mut self, target: u32, level: u32, pname: u32) -> u32 {
        self.memory.write_u32(OUT, 0xDEAD_BEEF).unwrap();
        self.call("glGetTexLevelParameteriv", &[u64::from(target), u64::from(level), u64::from(pname), u64::from(OUT)]);
        self.memory.read_u32(OUT).unwrap()
    }

    fn level_f(&mut self, target: u32, level: u32, pname: u32) -> f32 {
        self.call("glGetTexLevelParameterfv", &[u64::from(target), u64::from(level), u64::from(pname), u64::from(OUT)]);
        f32::from_bits(self.memory.read_u32(OUT).unwrap())
    }

    /// Width, height, depth and internal format of a proxy's level.
    fn state(&mut self, target: u32, level: u32) -> [u32; 4] {
        [GL_TEXTURE_WIDTH, GL_TEXTURE_HEIGHT, GL_TEXTURE_DEPTH, GL_TEXTURE_INTERNAL_FORMAT].map(|p| self.level(target, level, p))
    }
}

#[test]
fn a_proxy_2d_image_that_fits_records_its_level_state() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, 256, 128, 0);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.state(GL_PROXY_TEXTURE_2D, 0), [256, 128, 1, GL_RGBA8 as u32]);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_BORDER), 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_RED_SIZE), 8);
    assert_eq!(gl.level_f(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_WIDTH), 256.0);
    // The largest size there is fits, at each level its half.
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, MAX_TEXTURE_SIZE as i32, MAX_TEXTURE_SIZE as i32, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_WIDTH), MAX_TEXTURE_SIZE);
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 3, (MAX_TEXTURE_SIZE >> 3) as i32 + 2, 3, 1);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 3, GL_TEXTURE_WIDTH), (MAX_TEXTURE_SIZE >> 3) + 2);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 3, GL_TEXTURE_BORDER), 1);
    assert_eq!(gl.error(), 0);
}

#[test]
fn a_proxy_image_past_the_largest_size_zeroes_its_state_without_an_error() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, 64, 64, 0);
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, MAX_TEXTURE_SIZE as i32 + 1, 64, 0);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.state(GL_PROXY_TEXTURE_2D, 0), [0; 4]);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_RED_SIZE), 0);
    // A level holds half as much as the one above it.
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 1, (MAX_TEXTURE_SIZE / 2) as i32 + 1, 1, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 1, GL_TEXTURE_WIDTH), 0);
    assert_eq!(gl.error(), 0);
}

#[test]
fn a_proxy_level_never_asked_about_has_the_initial_state() {
    let mut gl = Gl::new();
    assert_eq!(gl.state(GL_PROXY_TEXTURE_2D, 2), [0, 0, 0, 1]);
    assert_eq!(gl.error(), 0);
}

#[test]
fn a_proxy_image_makes_no_texture_and_uploads_nothing() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[GL_TEXTURE_2D, 3]);
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, 32, 32, 0);
    let real = gl.with(|c| c.textures.get(&3).map(|t| (t.width, t.height, t.texels.len())));
    assert!(matches!(real, None | Some((0, 0, 0))), "{real:?}");
}

#[test]
fn a_proxy_image_inside_a_compiled_list_runs_at_once_and_leaves_it_empty() {
    let mut gl = Gl::new();
    gl.call("glNewList", &[1, GL_COMPILE]);
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, 16, 8, 0);
    assert_eq!(gl.with(|c| c.recording.as_ref().map_or(0, |(_, cmds, _)| cmds.len())), 0);
    gl.call("glEndList", &[]);
    assert_eq!(gl.with(|c| c.lists.get(&1).map(Vec::len)), Some(0));
    assert_eq!(gl.state(GL_PROXY_TEXTURE_2D, 0), [16, 8, 1, GL_RGBA8 as u32]);
    // Nor under GL_COMPILE_AND_EXECUTE, nor the 1D and 3D calls.
    gl.call("glNewList", &[2, GL_COMPILE_AND_EXECUTE]);
    gl.call("glTexImage1D", &[u64::from(GL_PROXY_TEXTURE_1D), 0, GL_RGBA8, 64, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0]);
    gl.call("glTexImage3D", &[u64::from(GL_PROXY_TEXTURE_3D), 0, GL_RGBA8, 4, 4, 4, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0]);
    gl.call("glEndList", &[]);
    assert_eq!(gl.with(|c| c.lists.get(&2).map(Vec::len)), Some(0));
    assert_eq!(gl.level(GL_PROXY_TEXTURE_1D, 0, GL_TEXTURE_WIDTH), 64);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_3D, 0, GL_TEXTURE_DEPTH), 4);
    assert_eq!(gl.error(), 0);
}

#[test]
fn each_proxy_target_has_its_own_largest_size() {
    let mut gl = Gl::new();
    let image_1d = |gl: &mut Gl, width: u64| gl.call("glTexImage1D", &[u64::from(GL_PROXY_TEXTURE_1D), 0, GL_RGBA8, width, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0]);
    image_1d(&mut gl, u64::from(MAX_TEXTURE_SIZE));
    assert_eq!(gl.state(GL_PROXY_TEXTURE_1D, 0), [MAX_TEXTURE_SIZE, 1, 1, GL_RGBA8 as u32]);
    image_1d(&mut gl, u64::from(MAX_TEXTURE_SIZE) + 1);
    assert_eq!(gl.state(GL_PROXY_TEXTURE_1D, 0), [0; 4]);

    let image_3d = |gl: &mut Gl, target: u32, size: [u32; 3]| {
        let [w, h, d] = size.map(u64::from);
        gl.call("glTexImage3D", &[u64::from(target), 0, GL_RGBA8, w, h, d, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0]);
    };
    let max3 = MAX_3D_TEXTURE_SIZE;
    image_3d(&mut gl, GL_PROXY_TEXTURE_3D, [max3, max3, max3]);
    assert_eq!(gl.state(GL_PROXY_TEXTURE_3D, 0), [max3, max3, max3, GL_RGBA8 as u32]);
    image_3d(&mut gl, GL_PROXY_TEXTURE_3D, [4, 4, max3 + 1]);
    assert_eq!(gl.state(GL_PROXY_TEXTURE_3D, 0), [0; 4]);
    // An array's layers go to GL_MAX_ARRAY_TEXTURE_LAYERS whatever the level.
    image_3d(&mut gl, GL_PROXY_TEXTURE_2D_ARRAY, [512, 512, MAX_ARRAY_TEXTURE_LAYERS]);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D_ARRAY, 0, GL_TEXTURE_DEPTH), MAX_ARRAY_TEXTURE_LAYERS);
    image_3d(&mut gl, GL_PROXY_TEXTURE_2D_ARRAY, [4, 4, MAX_ARRAY_TEXTURE_LAYERS + 1]);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D_ARRAY, 0, GL_TEXTURE_DEPTH), 0);

    gl.tex_image_2d(GL_PROXY_TEXTURE_CUBE_MAP, 0, MAX_CUBE_MAP_TEXTURE_SIZE as i32, MAX_CUBE_MAP_TEXTURE_SIZE as i32, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_CUBE_MAP, 0, GL_TEXTURE_WIDTH), MAX_CUBE_MAP_TEXTURE_SIZE);
    gl.tex_image_2d(GL_PROXY_TEXTURE_CUBE_MAP, 0, MAX_CUBE_MAP_TEXTURE_SIZE as i32 * 2, MAX_CUBE_MAP_TEXTURE_SIZE as i32 * 2, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_CUBE_MAP, 0, GL_TEXTURE_WIDTH), 0);

    gl.tex_image_2d(GL_PROXY_TEXTURE_RECTANGLE, 0, 640, 480, 0);
    assert_eq!(gl.state(GL_PROXY_TEXTURE_RECTANGLE, 0), [640, 480, 1, GL_RGBA8 as u32]);
    assert_eq!(gl.error(), 0);
    // The proxies keep apart from each other.
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_WIDTH), 0);
}

#[test]
fn a_proxy_call_with_wrong_arguments_raises_the_error_a_real_one_would() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, 64, 64, 0);
    // A negative size, a border of 2, a level past log2 of the largest
    // size, a cube map that isn't square, a rectangle with mip levels:
    // GL_INVALID_VALUE, and the proxy's state stays as it was.
    for (target, level, w, h, border) in [
        (GL_PROXY_TEXTURE_2D, 0, -1, 4, 0),
        (GL_PROXY_TEXTURE_2D, 0, 4, 4, 2),
        (GL_PROXY_TEXTURE_2D, 0, 1, 1, 1),
        (GL_PROXY_TEXTURE_2D, -1, 4, 4, 0),
        (GL_PROXY_TEXTURE_2D, MAX_TEXTURE_SIZE.ilog2() as i32 + 1, 1, 1, 0),
        (GL_PROXY_TEXTURE_CUBE_MAP, 0, 8, 4, 0),
        (GL_PROXY_TEXTURE_RECTANGLE, 1, 4, 4, 0),
    ] {
        gl.tex_image_2d(target, level, w, h, border);
        assert_eq!(gl.error(), GL_INVALID_VALUE, "{target:#x} level {level} {w} x {h} border {border}");
    }
    assert_eq!(gl.state(GL_PROXY_TEXTURE_2D, 0), [64, 64, 1, GL_RGBA8 as u32]);
    // A query of a name a level doesn't have.
    gl.level(GL_PROXY_TEXTURE_2D, 0, 0x1234);
    assert_eq!(gl.error(), GL_INVALID_ENUM);
}

#[test]
fn a_multisample_proxy_records_its_samples() {
    let mut gl = Gl::new();
    let ms = |gl: &mut Gl, samples: u64, width: u64| gl.call("glTexImage2DMultisample", &[u64::from(GL_PROXY_TEXTURE_2D_MULTISAMPLE), samples, GL_RGBA8, width, 64, 1]);
    ms(&mut gl, 4, 128);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.state(GL_PROXY_TEXTURE_2D_MULTISAMPLE, 0), [128, 64, 1, GL_RGBA8 as u32]);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D_MULTISAMPLE, 0, GL_TEXTURE_SAMPLES), 4);
    ms(&mut gl, 4, u64::from(MAX_TEXTURE_SIZE) + 1);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.state(GL_PROXY_TEXTURE_2D_MULTISAMPLE, 0), [0; 4]);
    // More samples than there are: an error, as for a real target.
    ms(&mut gl, u64::from(super::textures::MAX_SAMPLES) + 1, 16);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
}

#[test]
fn the_real_targets_report_the_largest_sizes_the_proxies_check() {
    let mut gl = Gl::new();
    for (pname, want) in [(0x0D33, MAX_TEXTURE_SIZE), (0x8073, MAX_3D_TEXTURE_SIZE), (0x851C, MAX_CUBE_MAP_TEXTURE_SIZE), (0x84F8, MAX_TEXTURE_SIZE), (0x88FF, MAX_ARRAY_TEXTURE_LAYERS)] {
        gl.call("glGetIntegerv", &[pname, u64::from(OUT)]);
        assert_eq!(gl.memory.read_u32(OUT).unwrap(), want, "{pname:#x}");
    }
}
