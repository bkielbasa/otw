//! glGetTexLevelParameter of real texture targets, and glTexImage past
//! the largest size there is (OpenGL 2.1 sections 3.8.1 and 6.1.3, #275).

use super::context::*;
use super::proxy::*;
use crate::win32::GuestMemory;

const OUT: u32 = 0x0060_1000;
const GL_COMPILE: u64 = 0x1300;
const GL_TEXTURE_1D: u32 = 0x0DE0;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_TEXTURE_3D: u32 = 0x806F;
const GL_TEXTURE_CUBE_MAP: u32 = 0x8513;
const GL_TEXTURE_CUBE_MAP_POSITIVE_X: u32 = 0x8515;
const GL_RGBA: u32 = 0x1908;
const GL_UNSIGNED_BYTE: u32 = 0x1401;

const GL_RGB8: u32 = 0x8051;
const GL_RGBA8: u32 = 0x8058;
const GL_RGB5_A1: u32 = 0x8057;
const GL_LUMINANCE: u32 = 0x1909;
const GL_LUMINANCE8: u32 = 0x8040;
const GL_LUMINANCE_ALPHA: u32 = 0x190A;
const GL_INTENSITY: u32 = 0x8049;
const GL_ALPHA8: u32 = 0x803C;
const GL_DEPTH_COMPONENT24: u32 = 0x81A6;
const GL_RGBA32F: u32 = 0x8814;

const GL_TEXTURE_WIDTH: u32 = 0x1000;
const GL_TEXTURE_HEIGHT: u32 = 0x1001;
const GL_TEXTURE_DEPTH: u32 = 0x8071;
const GL_TEXTURE_INTERNAL_FORMAT: u32 = 0x1003;
const GL_TEXTURE_BORDER: u32 = 0x1005;
const GL_TEXTURE_RED_SIZE: u32 = 0x805C;
const GL_TEXTURE_GREEN_SIZE: u32 = 0x805D;
const GL_TEXTURE_BLUE_SIZE: u32 = 0x805E;
const GL_TEXTURE_ALPHA_SIZE: u32 = 0x805F;
const GL_TEXTURE_LUMINANCE_SIZE: u32 = 0x8060;
const GL_TEXTURE_INTENSITY_SIZE: u32 = 0x8061;
const GL_TEXTURE_DEPTH_SIZE: u32 = 0x884A;

const SIZES: [u32; 7] =
    [GL_TEXTURE_RED_SIZE, GL_TEXTURE_GREEN_SIZE, GL_TEXTURE_BLUE_SIZE, GL_TEXTURE_ALPHA_SIZE, GL_TEXTURE_LUMINANCE_SIZE, GL_TEXTURE_INTENSITY_SIZE, GL_TEXTURE_DEPTH_SIZE];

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

    fn tex_image_2d(&mut self, target: u32, level: i32, internal: u32, width: i32, height: i32, border: i32) {
        let args = [target, level as u32, internal, width as u32, height as u32, border as u32, GL_RGBA, GL_UNSIGNED_BYTE, 0].map(u64::from);
        self.call("glTexImage2D", &args);
    }

    fn tex_image_1d(&mut self, level: i32, internal: u32, width: i32, border: i32) {
        let args = [GL_TEXTURE_1D, level as u32, internal, width as u32, border as u32, GL_RGBA, GL_UNSIGNED_BYTE, 0].map(u64::from);
        self.call("glTexImage1D", &args);
    }

    /// glGetTexLevelParameteriv's answer (0xDEADBEEF: none written).
    fn level(&mut self, target: u32, level: i32, pname: u32) -> u32 {
        self.memory.write_u32(OUT, 0xDEAD_BEEF).unwrap();
        self.call("glGetTexLevelParameteriv", &[u64::from(target), u64::from(level as u32), u64::from(pname), u64::from(OUT)]);
        self.memory.read_u32(OUT).unwrap()
    }

    /// Red, green, blue, alpha, luminance, intensity and depth bits of
    /// GL_TEXTURE_2D's level 0.
    fn sizes(&mut self) -> [u32; 7] {
        SIZES.map(|p| self.level(GL_TEXTURE_2D, 0, p))
    }

    /// Width and height of texture 1's level 0 as stored.
    fn stored(&self) -> (u32, u32) {
        self.with(|c| c.textures.get(&1).map_or((0, 0), |t| (t.width, t.height)))
    }
}

#[test]
fn the_border_reads_back_as_glteximage_gave_it() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, 6, 6, 1);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_BORDER), 1);
    // The width counts the border (table 6.20: w_s).
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_WIDTH), 6);
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, 4, 4, 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_BORDER), 0);
    gl.tex_image_1d(0, GL_RGBA8, 10, 1);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.level(GL_TEXTURE_1D, 0, GL_TEXTURE_BORDER), 1);
    assert_eq!(gl.error(), 0);
}

#[test]
fn component_sizes_follow_the_internal_format() {
    let mut gl = Gl::new();
    let cases: [(u32, [u32; 7]); 10] = [
        (GL_RGBA8, [8, 8, 8, 8, 0, 0, 0]),
        (GL_RGB8, [8, 8, 8, 0, 0, 0, 0]),
        (3, [8, 8, 8, 0, 0, 0, 0]),
        (GL_RGB5_A1, [5, 5, 5, 1, 0, 0, 0]),
        (GL_LUMINANCE, [0, 0, 0, 0, 8, 0, 0]),
        (GL_LUMINANCE8, [0, 0, 0, 0, 8, 0, 0]),
        (GL_LUMINANCE_ALPHA, [0, 0, 0, 8, 8, 0, 0]),
        (GL_INTENSITY, [0, 0, 0, 0, 0, 8, 0]),
        (GL_ALPHA8, [0, 0, 0, 8, 0, 0, 0]),
        (GL_RGBA32F, [32, 32, 32, 32, 0, 0, 0]),
    ];
    for (internal, sizes) in cases {
        gl.tex_image_2d(GL_TEXTURE_2D, 0, internal, 2, 2, 0);
        assert_eq!(gl.sizes(), sizes, "internal format {internal:#x}");
        assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_INTERNAL_FORMAT), internal);
        assert_eq!(gl.error(), 0);
    }
    assert_eq!(component_size(GL_DEPTH_COMPONENT24, GL_TEXTURE_DEPTH_SIZE), Some(24));
    assert_eq!(component_size(GL_DEPTH_COMPONENT24, GL_TEXTURE_RED_SIZE), Some(0));
    assert_eq!(component_size(GL_RGBA8, GL_TEXTURE_WIDTH), None);
}

#[test]
fn a_level_with_no_image_reads_as_missing_not_as_the_nearest() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGB8, 8, 8, 0);
    gl.tex_image_2d(GL_TEXTURE_2D, 2, GL_RGB8, 2, 2, 0);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 2, GL_TEXTURE_WIDTH), 2);
    for level in [1, 3, 12] {
        assert_eq!(gl.level(GL_TEXTURE_2D, level, GL_TEXTURE_WIDTH), 0, "level {level}");
        assert_eq!(gl.level(GL_TEXTURE_2D, level, GL_TEXTURE_HEIGHT), 0);
        assert_eq!(gl.level(GL_TEXTURE_2D, level, GL_TEXTURE_DEPTH), 0);
        assert_eq!(gl.level(GL_TEXTURE_2D, level, GL_TEXTURE_BORDER), 0);
        // The internal format's initial value (table 6.20).
        assert_eq!(gl.level(GL_TEXTURE_2D, level, GL_TEXTURE_INTERNAL_FORMAT), 1);
        assert_eq!(gl.level(GL_TEXTURE_2D, level, GL_TEXTURE_RED_SIZE), 0);
    }
    assert_eq!(gl.error(), 0);
    // A texture with no image at all, and the default texture.
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_2D), 7]);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_WIDTH), 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_INTERNAL_FORMAT), 1);
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_2D), 0]);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_ALPHA_SIZE), 0);
    assert_eq!(gl.error(), 0);
}

#[test]
fn a_negative_or_too_deep_level_is_invalid_value_and_writes_nothing() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, 4, 4, 0);
    // log2(GL_MAX_TEXTURE_SIZE) is the deepest level; 3D: log2(256).
    for (target, level) in [(GL_TEXTURE_2D, -1), (GL_TEXTURE_2D, 14), (GL_TEXTURE_3D, 9), (GL_PROXY_TEXTURE_2D, 14), (GL_PROXY_TEXTURE_2D, -1)] {
        assert_eq!(gl.level(target, level, GL_TEXTURE_WIDTH), 0xDEAD_BEEF, "{target:#x} level {level}");
        assert_eq!(gl.error(), GL_INVALID_VALUE);
    }
    assert_eq!(gl.level(GL_TEXTURE_2D, 13, GL_TEXTURE_WIDTH), 0);
    assert_eq!(gl.level(GL_TEXTURE_3D, 8, GL_TEXTURE_WIDTH), 0);
    assert_eq!(gl.error(), 0);
}

#[test]
fn the_cube_map_target_itself_has_no_levels_its_faces_do() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_CUBE_MAP), 2]);
    gl.tex_image_2d(GL_TEXTURE_CUBE_MAP_POSITIVE_X, 0, GL_RGBA8, 4, 4, 0);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.level(GL_TEXTURE_CUBE_MAP_POSITIVE_X, 0, GL_TEXTURE_WIDTH), 4);
    assert_eq!(gl.level(GL_TEXTURE_CUBE_MAP_POSITIVE_X, 0, GL_TEXTURE_DEPTH), 1);
    assert_eq!(gl.level(GL_TEXTURE_CUBE_MAP, 0, GL_TEXTURE_WIDTH), 0xDEAD_BEEF);
    assert_eq!(gl.error(), GL_INVALID_ENUM);
    // Nor does glTexImage2D make an image of it; a face is square.
    gl.tex_image_2d(GL_TEXTURE_CUBE_MAP, 0, GL_RGBA8, 4, 4, 0);
    assert_eq!(gl.error(), GL_INVALID_ENUM);
    gl.tex_image_2d(GL_TEXTURE_CUBE_MAP_POSITIVE_X, 0, GL_RGBA8, 4, 2, 0);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
}

#[test]
fn an_image_past_the_largest_size_is_invalid_value_and_nothing_is_uploaded() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, 4, 4, 0);
    // Past GL_MAX_TEXTURE_SIZE, by one and by more than 8192.
    for (width, height) in [(MAX_TEXTURE_SIZE as i32 + 1, 1), (1, MAX_TEXTURE_SIZE as i32 + 1), (9000, 9000)] {
        gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, width, height, 0);
        assert_eq!(gl.error(), GL_INVALID_VALUE, "{width} x {height}");
        assert_eq!(gl.stored(), (4, 4), "{width} x {height} replaced the image");
    }
    // Level 1 takes half; a border's two texels don't count.
    gl.tex_image_2d(GL_TEXTURE_2D, 1, GL_RGBA8, MAX_TEXTURE_SIZE as i32, 1, 0);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, MAX_TEXTURE_SIZE as i32 + 2, 3, 1);
    assert_eq!(gl.error(), 0);
    // The level keeps the inner image, its border apart (#279).
    assert_eq!(gl.stored(), (MAX_TEXTURE_SIZE, 1));
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_WIDTH), MAX_TEXTURE_SIZE + 2);
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, MAX_TEXTURE_SIZE as i32, 1, 0);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.stored(), (MAX_TEXTURE_SIZE, 1));
    // A negative size, level or border, or a border of 2.
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, -1, 4, 0);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    gl.tex_image_2d(GL_TEXTURE_2D, -1, GL_RGBA8, 4, 4, 0);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, 8, 8, 2);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    assert_eq!(gl.stored(), (MAX_TEXTURE_SIZE, 1));
    // glTexImage1D, and glTexImage3D past GL_MAX_3D_TEXTURE_SIZE.
    gl.tex_image_1d(0, GL_RGBA8, MAX_TEXTURE_SIZE as i32 + 1, 0);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_3D), 3]);
    let big = MAX_3D_TEXTURE_SIZE + 1;
    gl.call("glTexImage3D", &[GL_TEXTURE_3D, 0, GL_RGBA8, big, 1, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0].map(u64::from));
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    assert_eq!(gl.level(GL_TEXTURE_3D, 0, GL_TEXTURE_WIDTH), 0);
    gl.call("glTexImage3D", &[GL_TEXTURE_3D, 0, GL_RGBA8, 2, 2, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0].map(u64::from));
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.level(GL_TEXTURE_3D, 0, GL_TEXTURE_DEPTH), 2);
}

#[test]
fn a_compiled_glteximage_raises_its_error_when_the_list_runs() {
    let mut gl = Gl::new();
    gl.call("glNewList", &[1, GL_COMPILE]);
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA8, 9000, 1, 0);
    gl.call("glEndList", &[]);
    assert_eq!(gl.error(), 0);
    gl.call("glCallList", &[1]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    // A good image's format is compiled with it.
    gl.call("glNewList", &[2, GL_COMPILE]);
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_LUMINANCE8, 2, 2, 1);
    gl.call("glEndList", &[]);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_WIDTH), 0);
    gl.call("glCallList", &[2]);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_INTERNAL_FORMAT), GL_LUMINANCE8);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_BORDER), 1);
    assert_eq!(gl.error(), 0);
}

#[test]
fn a_new_image_of_another_kind_takes_the_place_of_the_old_format() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_LUMINANCE8, 2, 2, 1);
    // A float image goes another way (a texture upload): its format, no border.
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_RGBA32F, 2, 2, 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_INTERNAL_FORMAT), GL_RGBA32F);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_BORDER), 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_RED_SIZE), 32);
    // A glCopyTexImage2D's format and border.
    let copy = [GL_TEXTURE_2D, 0, GL_RGB8, 0, 0, 4, 4, 0].map(u64::from);
    gl.call("glCopyTexImage2D", &copy);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_INTERNAL_FORMAT), GL_RGB8);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_ALPHA_SIZE), 0);
    let too_big = [GL_TEXTURE_2D, 0, GL_RGB8, 0, 0, 9000, 4, 0].map(u64::from);
    gl.call("glCopyTexImage2D", &too_big);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    assert_eq!(gl.stored(), (4, 4));
}

const GL_TEXTURE_COMPRESSED_IMAGE_SIZE: u32 = 0x86A0;
const GL_TEXTURE_COMPRESSED: u32 = 0x86A1;
const GL_COMPRESSED_RGB_S3TC_DXT1: u32 = 0x83F0;
const GL_COMPRESSED_RGBA_S3TC_DXT5: u32 = 0x83F3;
const GL_COMPRESSED_RGBA: u32 = 0x84EE;

#[test]
fn a_compressed_level_reads_compressed_with_its_size_in_bytes() {
    let mut gl = Gl::new();
    let data = 0x0060_2000u32;
    gl.memory.write_bytes(data, &[0; 64]).unwrap();
    // DXT1 8 x 8: four blocks of 8 bytes.
    gl.call("glCompressedTexImage2D", &[GL_TEXTURE_2D, 0, GL_COMPRESSED_RGB_S3TC_DXT1, 8, 8, 0, 32, data].map(u64::from));
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_INTERNAL_FORMAT), GL_COMPRESSED_RGB_S3TC_DXT1);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED), 1);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED_IMAGE_SIZE), 32);
    // DXT5 5 x 5: a partial block counts whole, 2 x 2 blocks of 16 bytes.
    gl.call("glCompressedTexImage2D", &[GL_TEXTURE_2D, 1, GL_COMPRESSED_RGBA_S3TC_DXT5, 5, 5, 0, 64, data].map(u64::from));
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 1, GL_TEXTURE_COMPRESSED_IMAGE_SIZE), 64);
    // glTexImage2D asking for a specific compressed format compresses.
    gl.tex_image_2d(GL_TEXTURE_2D, 0, GL_COMPRESSED_RGBA_S3TC_DXT5, 12, 4, 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED), 1);
    assert_eq!(gl.level(GL_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED_IMAGE_SIZE), 48);
    assert_eq!(gl.error(), 0);
    assert_eq!(compressed_image_size(GL_COMPRESSED_RGB_S3TC_DXT1, 1, 1, 6), Some(48));
}

#[test]
fn a_compressed_image_past_the_limits_is_an_error_not_a_decode() {
    // #351: each side was capped at 8192 only, the level not checked.
    let mut gl = Gl::new();
    let data = 0x0060_2000u32;
    gl.memory.write_bytes(data, &[0; 64]).unwrap();
    let image = |gl: &mut Gl, name: &str, args: &[u32]| {
        gl.call(name, &args.iter().map(|&v| u64::from(v)).collect::<Vec<_>>());
        gl.error()
    };
    let dxt1 = GL_COMPRESSED_RGB_S3TC_DXT1;
    assert_eq!(image(&mut gl, "glCompressedTexImage2D", &[GL_TEXTURE_2D, 0, dxt1, 8, 8, 0, 32, data]), 0);
    assert_eq!(image(&mut gl, "glCompressedTexImage2D", &[GL_TEXTURE_2D, 0, dxt1, 8193, 8192, 0, 32, data]), GL_INVALID_VALUE);
    assert_eq!(image(&mut gl, "glCompressedTexImage2D", &[GL_TEXTURE_2D, 0xFFFF_FF00, dxt1, 8, 8, 0, 32, data]), GL_INVALID_VALUE);
    assert_eq!(image(&mut gl, "glCompressedTexImage3D", &[0x8C1A, 0, dxt1, 4096, 4096, 256, 0, 32, data]), GL_OUT_OF_MEMORY);
    // A 2D array at the advertised limits is 16 Gi texels.
    assert_eq!(image(&mut gl, "glTexImage3D", &[0x8C1A, 0, GL_RGBA8, 8192, 8192, 256, 0, 0x1908, 0x1401, 0]), GL_OUT_OF_MEMORY);
    assert!(super::api::too_many_texels([8193, 8192, 1]) && !super::api::too_many_texels([8192, 8192, 1]));
    assert!(super::api::too_many_texels([u32::MAX, u32::MAX, u32::MAX]));
    // glReadPixels of 64 Ki x 64 Ki made every pixel's value first.
    assert_eq!(image(&mut gl, "glReadPixels", &[0, 0, 0x1_0000, 0x1_0000, 0x1908, 0x1401, data]), GL_OUT_OF_MEMORY);
    // An upload of a level no texture has stores nothing.
    let mut t = Texture::default();
    let up = super::textures::TexUpload { target: GL_TEXTURE_2D, level: 0xFFFF_FFF0, internal: GL_RGBA8, size: [1, 1, 1], offset: None, texels: vec![0], floats: None, border: 0, stencil: None };
    assert!(!t.upload(up));
    assert!(t.levels.is_empty());
}

#[test]
fn an_uncompressed_level_reads_not_compressed_and_has_no_compressed_size() {
    let mut gl = Gl::new();
    // A generic compressed format OTW keeps uncompressed, a plain one,
    // and a level with no image.
    for (level, internal) in [(0, GL_COMPRESSED_RGBA), (1, GL_RGBA8)] {
        gl.tex_image_2d(GL_TEXTURE_2D, level, internal, 4, 4, 0);
        assert_eq!(gl.level(GL_TEXTURE_2D, level, GL_TEXTURE_COMPRESSED), 0);
        assert_eq!(gl.level(GL_TEXTURE_2D, level, GL_TEXTURE_COMPRESSED_IMAGE_SIZE), 0xDEAD_BEEF);
        assert_eq!(gl.error(), GL_INVALID_OPERATION);
    }
    assert_eq!(gl.level(GL_TEXTURE_2D, 5, GL_TEXTURE_COMPRESSED), 0);
    assert_eq!(gl.level(GL_TEXTURE_2D, 5, GL_TEXTURE_COMPRESSED_IMAGE_SIZE), 0xDEAD_BEEF);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
}

#[test]
fn a_proxy_reads_compressed_by_its_format_but_never_has_a_compressed_size() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, GL_COMPRESSED_RGBA_S3TC_DXT5, 16, 16, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED), 1);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED_IMAGE_SIZE), 0xDEAD_BEEF);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, GL_RGBA8, 16, 16, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED), 0);
    // An image that doesn't fit is not compressed either.
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, GL_COMPRESSED_RGBA_S3TC_DXT5, 9000, 16, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED), 0);
    assert_eq!(gl.error(), 0);
}

#[test]
fn a_proxy_level_reads_its_component_sizes_by_format_too() {
    let mut gl = Gl::new();
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, GL_LUMINANCE8, 64, 64, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_LUMINANCE_SIZE), 8);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_RED_SIZE), 0);
    // An image that doesn't fit leaves no components.
    gl.tex_image_2d(GL_PROXY_TEXTURE_2D, 0, GL_LUMINANCE8, 9000, 64, 0);
    assert_eq!(gl.level(GL_PROXY_TEXTURE_2D, 0, GL_TEXTURE_LUMINANCE_SIZE), 0);
    assert_eq!(gl.error(), 0);
}
