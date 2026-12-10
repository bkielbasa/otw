//! Packing pixels into client memory (OpenGL 2.1 sections 3.6.4, 4.3.2
//! and 6.1.4, #286): glReadPixels and glGetTexImage of every format and
//! type, under each GL_PACK_* mode, with the bytes computed by hand.

use super::context::{Context, GL_INVALID_ENUM, GL_INVALID_OPERATION, GL_INVALID_VALUE};
use super::packing::*;
use crate::win32::GuestMemory;

// The pure tables and conversions.

#[test]
fn packed_types_place_their_first_component_high_or_with_rev_low() {
    let p = |kind| packed(kind).unwrap();
    // Table 3.9: 3_3_2 is RRRGGGBB, 2_3_3_REV BBGGGRRR.
    assert_eq!(p(GL_UNSIGNED_BYTE_3_3_2).pack(&[1.0, 0.0, 1.0]), 0xE3);
    assert_eq!(p(GL_UNSIGNED_BYTE_2_3_3_REV).pack(&[1.0, 0.0, 1.0]), 0xC7);
    // Table 3.10.
    assert_eq!(p(GL_UNSIGNED_SHORT_5_6_5).pack(&[1.0, 0.0, 0.0]), 0xF800);
    assert_eq!(p(GL_UNSIGNED_SHORT_5_6_5_REV).pack(&[1.0, 0.0, 0.0]), 0x001F);
    assert_eq!(p(GL_UNSIGNED_SHORT_5_6_5).pack(&[0.0, 1.0, 0.0]), 0x07E0);
    assert_eq!(p(GL_UNSIGNED_SHORT_4_4_4_4).pack(&[0.2, 0.4, 0.0, 0.6]), 0x3609);
    assert_eq!(p(GL_UNSIGNED_SHORT_4_4_4_4_REV).pack(&[0.2, 0.4, 0.0, 0.6]), 0x9063);
    assert_eq!(p(GL_UNSIGNED_SHORT_5_5_5_1).pack(&[1.0, 0.0, 0.0, 1.0]), 0xF801);
    assert_eq!(p(GL_UNSIGNED_SHORT_1_5_5_5_REV).pack(&[1.0, 0.0, 0.0, 1.0]), 0x801F);
    // Table 3.11.
    let bytes = [0x11, 0x22, 0x33, 0x44].map(|b: u8| f32::from(b) / 255.0);
    assert_eq!(p(GL_UNSIGNED_INT_8_8_8_8).pack(&bytes), 0x1122_3344);
    assert_eq!(p(GL_UNSIGNED_INT_8_8_8_8_REV).pack(&bytes), 0x4433_2211);
    assert_eq!(p(GL_UNSIGNED_INT_10_10_10_2).pack(&[1.0, 0.0, 0.0, 1.0]), 0xFFC0_0003);
    assert_eq!(p(GL_UNSIGNED_INT_2_10_10_10_REV).pack(&[1.0, 0.0, 0.0, 1.0]), 0xC000_03FF);
    // Unpacking reads the same fields back.
    assert_eq!(p(GL_UNSIGNED_SHORT_5_6_5).unpack(0x07E0), [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(p(GL_UNSIGNED_INT_8_8_8_8).unpack(0x1122_3344), [bytes[0], bytes[1], bytes[2], bytes[3]]);
    assert_eq!(p(GL_UNSIGNED_INT_2_10_10_10_REV).unpack(0xC000_03FF), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn formats_and_types_that_do_not_go_together_are_errors() {
    assert_eq!(check(GL_RGBA, GL_UNSIGNED_BYTE), Ok(()));
    assert_eq!(check(GL_BGRA, GL_UNSIGNED_INT_8_8_8_8_REV), Ok(()));
    assert_eq!(check(GL_RGB, GL_UNSIGNED_SHORT_5_6_5), Ok(()));
    assert_eq!(check(GL_STENCIL_INDEX, GL_BITMAP), Ok(()));
    assert_eq!(check(0x8D99, GL_UNSIGNED_INT_10_10_10_2), Ok(())); // GL_RGBA_INTEGER
    // Table 3.8: a packed type's components are the format's.
    assert_eq!(check(GL_RGB, GL_UNSIGNED_SHORT_4_4_4_4), Err(GL_INVALID_OPERATION));
    assert_eq!(check(GL_RGBA, GL_UNSIGNED_SHORT_5_6_5), Err(GL_INVALID_OPERATION));
    assert_eq!(check(GL_BGR, GL_UNSIGNED_BYTE_3_3_2), Err(GL_INVALID_OPERATION));
    assert_eq!(check(GL_LUMINANCE, GL_UNSIGNED_INT_8_8_8_8), Err(GL_INVALID_OPERATION));
    assert_eq!(check(GL_DEPTH_COMPONENT, GL_UNSIGNED_INT_8_8_8_8), Err(GL_INVALID_OPERATION));
    // GL_BITMAP is for indices; names that are neither.
    assert_eq!(check(GL_RGBA, GL_BITMAP), Err(GL_INVALID_ENUM));
    assert_eq!(check(0x1234, GL_UNSIGNED_BYTE), Err(GL_INVALID_ENUM));
    assert_eq!(check(GL_RGBA, 0x1234), Err(GL_INVALID_ENUM));
}

#[test]
fn rows_are_padded_to_the_alignment_and_the_skips_move_the_start() {
    let store = |f: &dyn Fn(&mut PixelStore)| {
        let mut s = PixelStore::default();
        f(&mut s);
        s
    };
    // 3 RGB bytes a pixel, 3 pixels a row: 9 bytes, padded to 12 (4), 16 (8), none (1).
    assert_eq!(layout(&store(&|_| {}), [3, 2, 1], GL_RGB, GL_UNSIGNED_BYTE, false).row, 12);
    assert_eq!(layout(&store(&|s| s.alignment = 8), [3, 2, 1], GL_RGB, GL_UNSIGNED_BYTE, false).row, 16);
    assert_eq!(layout(&store(&|s| s.alignment = 1), [3, 2, 1], GL_RGB, GL_UNSIGNED_BYTE, false).row, 9);
    // 2-byte elements: 3 x 3 x 2 = 18 bytes, 20 at 4.
    assert_eq!(layout(&store(&|_| {}), [3, 1, 1], GL_RGB, GL_SHORT, false).row, 20);
    // GL_PACK_ROW_LENGTH 5 of RGB bytes: 15, padded to 16; SKIP_PIXELS 2
    // and SKIP_ROWS 1 start at 2 x 3 + 16.
    let l = layout(&store(&|s| (s.row_length, s.skip_pixels, s.skip_rows) = (5, 2, 1)), [3, 2, 1], GL_RGB, GL_UNSIGNED_BYTE, false);
    assert_eq!((l.row, l.start), (16, 22));
    assert_eq!(l.offset(1, 1, 0), 22 + 16 + 3);
    assert_eq!(l.span([3, 2, 1]), 22 + 16 + 9);
    // 3D: images of GL_PACK_IMAGE_HEIGHT rows, GL_PACK_SKIP_IMAGES of them skipped.
    let s3 = store(&|s| (s.image_height, s.skip_images) = (3, 1));
    let l = layout(&s3, [1, 2, 2], GL_RGBA, GL_UNSIGNED_BYTE, true);
    assert_eq!((l.row, l.image, l.start), (4, 12, 12));
    assert_eq!(l.offset(0, 1, 1), 12 + 12 + 4);
    // Not 3D: the image modes do nothing.
    assert_eq!(layout(&s3, [1, 2, 1], GL_RGBA, GL_UNSIGNED_BYTE, false).start, 0);
    // A packed pixel is one element: 2 bytes of 5_6_5, 3 pixels 6, padded to 8.
    assert_eq!(layout(&store(&|_| {}), [3, 1, 1], GL_RGB, GL_UNSIGNED_SHORT_5_6_5, false).row, 8);
    // GL_BITMAP: 10 bits a row is 2 bytes, padded to 4; skips in bits.
    let l = layout(&store(&|s| (s.skip_pixels, s.skip_rows) = (3, 1)), [10, 2, 1], GL_STENCIL_INDEX, GL_BITMAP, false);
    assert_eq!((l.row, l.start), (4, 3 + 32));
}

#[test]
fn components_convert_as_table_4_7_says() {
    assert_eq!(element(GL_UNSIGNED_BYTE, Value::Norm(0.5), true), [128]);
    assert_eq!(element(GL_UNSIGNED_BYTE, Value::Norm(1.5), true), [255]);
    assert_eq!(element(GL_BYTE, Value::Norm(1.0), true), [127]);
    assert_eq!(element(GL_BYTE, Value::Norm(-1.0), true), [0], "clamped to [0, 1] first");
    assert_eq!(element(GL_BYTE, Value::Norm(-1.0), false), [0x81], "-127 from a float texture");
    assert_eq!(element(GL_UNSIGNED_SHORT, Value::Norm(1.0), true), [0xFF, 0xFF]);
    assert_eq!(element(GL_SHORT, Value::Norm(1.0), true), [0xFF, 0x7F]);
    assert_eq!(element(GL_UNSIGNED_INT, Value::Norm(1.0), true), [0xFF; 4]);
    assert_eq!(element(GL_INT, Value::Norm(1.0), true), [0xFF, 0xFF, 0xFF, 0x7F]);
    assert_eq!(element(GL_FLOAT, Value::Norm(2.0), true), 1.0f32.to_le_bytes());
    assert_eq!(element(GL_FLOAT, Value::Norm(2.0), false), 2.0f32.to_le_bytes());
    assert_eq!(element(GL_HALF_FLOAT, Value::Norm(1.0), true), [0x00, 0x3C]);
    // An integer format's integers, clamped to the type.
    assert_eq!(element(GL_UNSIGNED_BYTE, Value::Int(300), true), [255]);
    assert_eq!(element(GL_SHORT, Value::Int(-5), true), (-5i16).to_le_bytes());
    assert_eq!(element(GL_FLOAT, Value::Int(7), true), 7.0f32.to_le_bytes());
}

#[test]
fn half_floats_round_to_nearest() {
    assert_eq!(to_half(1.0), 0x3C00);
    assert_eq!(to_half(0.5), 0x3800);
    assert_eq!(to_half(-2.0), 0xC000);
    assert_eq!(to_half(65504.0), 0x7BFF);
    assert_eq!(to_half(1e6), 0x7C00, "too large: infinity");
    assert_eq!(to_half(2f32.powi(-24)), 0x0001, "the smallest subnormal");
    assert_eq!(to_half(0.0), 0);
    // 1 + 2^-11 is halfway between 1 and 1 + 2^-10: to the even one.
    assert_eq!(to_half(1.0 + 2f32.powi(-11)), 0x3C00);
    assert_eq!(to_half(1.0 + 3.0 * 2f32.powi(-11)), 0x3C02);
    for h in [0x3C00u16, 0x3555, 0x0001, 0x03FF, 0x7BFF, 0xC000] {
        assert_eq!(to_half(super::objects::half(h)), h);
    }
}

#[test]
fn table_6_1_reads_luminance_and_intensity_as_red() {
    let t = [0.5, 0.5, 0.5, 0.25];
    assert_eq!(texture_rgba(0x8040, t, 1.0), [0.5, 0.0, 0.0, 1.0]); // GL_LUMINANCE8
    assert_eq!(texture_rgba(0x8045, t, 1.0), [0.5, 0.0, 0.0, 0.25]); // GL_LUMINANCE8_ALPHA8
    assert_eq!(texture_rgba(0x804B, t, 1.0), [0.5, 0.0, 0.0, 1.0]); // GL_INTENSITY8
    assert_eq!(texture_rgba(0x803C, t, 1.0), [0.0, 0.0, 0.0, 0.25]); // GL_ALPHA8
    assert_eq!(texture_rgba(0x8051, t, 1.0), [0.5, 0.5, 0.5, 1.0]); // GL_RGB8
    assert_eq!(texture_rgba(0x8229, t, 1.0), [0.5, 0.0, 0.0, 1.0]); // GL_R8
    assert_eq!(texture_rgba(0x8058, t, 1.0), t); // GL_RGBA8
}

// Through opengl32's call path.

pub(super) const OUT: u32 = 0x0060_8000;
pub(super) const PIXELS: u32 = 0x0060_2000;
pub(super) const GL_TEXTURE_2D: u32 = 0x0DE1;
pub(super) const GL_TEXTURE_3D: u32 = 0x806F;
pub(super) const GL_RGBA8: u32 = 0x8058;
pub(super) const GL_RGBA32F: u32 = 0x8814;
pub(super) const GL_RGBA32I: u32 = 0x8D82;
pub(super) const GL_RGBA_INTEGER: u32 = 0x8D99;

pub(super) struct Gl {
    pub(super) ctx: crate::win32::ApiContext,
    pub(super) memory: crate::win32::nt6::testing::Sparse,
}

impl Gl {
    pub(super) fn new() -> Gl {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        super::api::make_current(&ctx, thread, Context::new(8, 8));
        let mut gl = Gl { ctx, memory };
        gl.call("glBindTexture", &[u64::from(GL_TEXTURE_2D), 1]);
        gl
    }

    pub(super) fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        super::api::call(&self.ctx, &mut self.memory, name, args, false).map_or(0, |o| u64::from(o.value))
    }

    pub(super) fn error(&mut self) -> u32 {
        self.call("glGetError", &[]) as u32
    }

    pub(super) fn store(&mut self, pname: u32, value: u32) {
        self.call("glPixelStorei", &[u64::from(pname), u64::from(value)]);
        assert_eq!(self.error(), 0, "glPixelStorei({pname:#x}, {value})");
    }

    /// The framebuffer cleared to `rgba`.
    pub(super) fn clear(&mut self, rgba: [f32; 4]) {
        let args = rgba.map(|v| u64::from(v.to_bits()));
        self.call("glClearColor", &args);
        self.call("glClear", &[0x4000]);
    }

    /// glReadPixels of `w` x `h` at (0, 0) into OUT (first filled with
    /// 0xAB): `n` bytes from it.
    pub(super) fn read(&mut self, w: u32, h: u32, format: u32, kind: u32, n: usize) -> Vec<u8> {
        self.memory.write_bytes(OUT, &vec![0xAB; n + 16]).unwrap();
        self.call("glReadPixels", &[0, 0, u64::from(w), u64::from(h), u64::from(format), u64::from(kind), u64::from(OUT)]);
        self.memory.read_bytes(OUT, n).unwrap()
    }

    /// glGetTexImage of `target`'s level 0 into OUT (filled with 0xAB): `n` bytes.
    pub(super) fn get(&mut self, target: u32, format: u32, kind: u32, n: usize) -> Vec<u8> {
        self.memory.write_bytes(OUT, &vec![0xAB; n + 16]).unwrap();
        self.call("glGetTexImage", &[u64::from(target), 0, u64::from(format), u64::from(kind), u64::from(OUT)]);
        self.memory.read_bytes(OUT, n).unwrap()
    }

    /// glTexImage2D of `bytes` at PIXELS.
    pub(super) fn tex_image(&mut self, internal: u32, w: u32, h: u32, format: u32, kind: u32, bytes: &[u8]) {
        self.memory.write_bytes(PIXELS, bytes).unwrap();
        self.call("glTexImage2D", &[GL_TEXTURE_2D, 0, internal, w, h, 0, format, kind, PIXELS].map(u64::from));
        assert_eq!(self.error(), 0);
    }

    pub(super) fn int(&mut self, pname: u32) -> u32 {
        self.call("glGetIntegerv", &[u64::from(pname), u64::from(OUT)]);
        self.memory.read_u32(OUT).unwrap()
    }
}

fn le16(v: u16) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn shorts(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|s| s.to_le_bytes()).collect()
}

/// Red 0.2, green 0.4, blue 0, alpha 0.6: bytes 51, 102, 0, 153.
const COLOUR: [f32; 4] = [0.2, 0.4, 0.0, 0.6];

#[test]
fn gl_read_pixels_writes_each_format_in_its_element_order() {
    let mut gl = Gl::new();
    gl.clear(COLOUR);
    gl.store(GL_PACK_ALIGNMENT, 1);
    let ub = GL_UNSIGNED_BYTE;
    assert_eq!(gl.read(1, 1, GL_RGBA, ub, 5), [51, 102, 0, 153, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_BGRA, ub, 5), [0, 102, 51, 153, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_RGB, ub, 4), [51, 102, 0, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_BGR, ub, 4), [0, 102, 51, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_RED, ub, 2), [51, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_GREEN, ub, 2), [102, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_BLUE, ub, 2), [0, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_ALPHA, ub, 2), [153, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_RG, ub, 3), [51, 102, 0xAB]);
    // Section 4.3.2's "Conversion to L": L = R + G + B, 51 + 102 + 0.
    assert_eq!(gl.read(1, 1, GL_LUMINANCE, ub, 2), [153, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_LUMINANCE_ALPHA, ub, 3), [153, 153, 0xAB]);
    // Clamped to [0, 1] after the sum.
    gl.clear([0.8, 0.8, 0.0, 1.0]);
    assert_eq!(gl.read(1, 1, GL_LUMINANCE, ub, 1), [255]);
    // Two pixels: two groups.
    gl.clear(COLOUR);
    assert_eq!(gl.read(2, 1, GL_BGR, ub, 7), [0, 102, 51, 0, 102, 51, 0xAB]);
}

#[test]
fn gl_read_pixels_converts_to_each_type() {
    let mut gl = Gl::new();
    gl.clear(COLOUR);
    // 0.2, 0.4, 0, 0.6 of 65535 and of 32767 (rounded).
    let want: Vec<u8> = shorts(&[13107, 26214, 0, 39321]);
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_SHORT, 8), want);
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_SHORT, 8), shorts(&[6553, 13107, 0, 19660]));
    assert_eq!(gl.read(1, 1, GL_RED, GL_BYTE, 1), [25], "0.2 x 127 = 25.4");
    let floats: Vec<u8> = [0.2f32, 0.4, 0.0, 0.6].iter().flat_map(|f| f.to_le_bytes()).collect();
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_FLOAT, 16), floats);
    // White and black: the integer types' ends, half floats' 1.
    gl.clear([1.0, 0.0, 1.0, 1.0]);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_INT, 12), [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_INT, 12), [0xFF, 0xFF, 0xFF, 0x7F, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0x7F]);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_BYTE, 3), [127, 0, 127]);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_HALF_FLOAT, 6), shorts(&[0x3C00, 0, 0x3C00]));
}

#[test]
fn gl_read_pixels_packs_the_packed_types() {
    let mut gl = Gl::new();
    gl.clear(COLOUR);
    // Bytes 51, 102, 0, 153 are 0x33, 0x66, 0x00, 0x99.
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_INT_8_8_8_8, 4), 0x3366_0099u32.to_le_bytes());
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_INT_8_8_8_8_REV, 4), [0x33, 0x66, 0x00, 0x99]);
    assert_eq!(gl.read(1, 1, GL_BGRA, GL_UNSIGNED_INT_8_8_8_8_REV, 4), [0x00, 0x66, 0x33, 0x99]);
    assert_eq!(gl.read(1, 1, GL_BGRA, GL_UNSIGNED_INT_8_8_8_8, 4), 0x0066_3399u32.to_le_bytes());
    // 0.2, 0.4, 0, 0.6 of 15: 3, 6, 0, 9.
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4, 2), le16(0x3609));
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4_REV, 2), le16(0x9063));
    assert_eq!(gl.read(1, 1, GL_BGRA, GL_UNSIGNED_SHORT_4_4_4_4, 2), le16(0x0639));
    gl.clear([1.0, 0.0, 1.0, 1.0]);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_SHORT_5_6_5, 2), le16(0xF81F));
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_BYTE_3_3_2, 1), [0xE3]);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_BYTE_2_3_3_REV, 1), [0xC7]);
    gl.clear([1.0, 0.0, 0.0, 1.0]);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_SHORT_5_6_5_REV, 2), le16(0x001F));
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_SHORT_5_5_5_1, 2), le16(0xF801));
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_SHORT_1_5_5_5_REV, 2), le16(0x801F));
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_INT_10_10_10_2, 4), 0xFFC0_0003u32.to_le_bytes());
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_INT_2_10_10_10_REV, 4), 0xC000_03FFu32.to_le_bytes());
    assert_eq!(gl.error(), 0);
}

#[test]
fn gl_read_pixels_obeys_the_alignment_row_length_and_skips() {
    let mut gl = Gl::new();
    gl.clear([1.0, 0.0, 0.0, 1.0]);
    // Pixel (1, 0) green, (0, 1) blue.
    gl.call("glEnable", &[0x0C11]); // GL_SCISSOR_TEST
    gl.call("glScissor", &[1, 0, 1, 1]);
    gl.clear([0.0, 1.0, 0.0, 1.0]);
    gl.call("glScissor", &[0, 1, 1, 1]);
    gl.clear([0.0, 0.0, 1.0, 1.0]);
    gl.call("glDisable", &[0x0C11]);
    let (r, g, b, x) = ([255u8, 0, 0], [0u8, 255, 0], [0u8, 0, 255], 0xABu8);
    // RGB of 3 x 2: rows of 9 bytes. GL_PACK_ALIGNMENT 4 (the default):
    // rows 12 apart, the padding left as it was.
    let got = gl.read(3, 2, GL_RGB, GL_UNSIGNED_BYTE, 24);
    let row0 = [r, g, r].concat();
    let row1 = [b, r, r].concat();
    assert_eq!(got, [&row0[..], &[x; 3], &row1[..], &[x; 3]].concat());
    gl.store(GL_PACK_ALIGNMENT, 1);
    assert_eq!(gl.read(3, 2, GL_RGB, GL_UNSIGNED_BYTE, 19), [&row0[..], &row1[..], &[x]].concat());
    gl.store(GL_PACK_ALIGNMENT, 8);
    assert_eq!(gl.read(3, 2, GL_RGB, GL_UNSIGNED_BYTE, 26), [&row0[..], &[x; 7], &row1[..], &[x]].concat(), "rows 16 apart");
    // GL_PACK_ROW_LENGTH 4, SKIP_PIXELS 1, SKIP_ROWS 1 of RGBA 2 x 2:
    // rows 16 bytes apart, the first group at 16 + 4.
    gl.store(GL_PACK_ALIGNMENT, 4);
    gl.store(GL_PACK_ROW_LENGTH, 4);
    gl.store(GL_PACK_SKIP_PIXELS, 1);
    gl.store(GL_PACK_SKIP_ROWS, 1);
    let got = gl.read(2, 2, GL_RGBA, GL_UNSIGNED_BYTE, 48);
    let mut want = vec![x; 48];
    want[20..28].copy_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255]);
    want[36..44].copy_from_slice(&[0, 0, 255, 255, 255, 0, 0, 255]);
    assert_eq!(got, want);
    // GL_PACK_SKIP_IMAGES and IMAGE_HEIGHT are for 3D images only.
    gl.store(GL_PACK_ROW_LENGTH, 0);
    gl.store(GL_PACK_SKIP_PIXELS, 0);
    gl.store(GL_PACK_SKIP_ROWS, 0);
    gl.store(GL_PACK_SKIP_IMAGES, 5);
    gl.store(GL_PACK_IMAGE_HEIGHT, 9);
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_BYTE, 4), [255, 0, 0, 255]);
}

#[test]
fn gl_pack_swap_bytes_reverses_each_element() {
    let mut gl = Gl::new();
    gl.clear([1.0, 0.0, 1.0, 1.0]);
    gl.store(GL_PACK_SWAP_BYTES, 1);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_SHORT_5_6_5, 2), 0xF81Fu16.to_be_bytes());
    assert_eq!(gl.read(1, 1, GL_RED, GL_HALF_FLOAT, 2), [0x3C, 0x00]);
    assert_eq!(gl.read(1, 1, GL_RED, GL_FLOAT, 4), 1.0f32.to_be_bytes());
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_INT_10_10_10_2, 4), 0xFFC0_0FFFu32.to_be_bytes());
    // Bytes are bytes.
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_BYTE, 3), [255, 0, 255]);
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_BYTE_3_3_2, 1), [0xE3]);
}

#[test]
fn stencil_indices_pack_as_bitmaps_and_masked_integers() {
    let mut gl = Gl::new();
    gl.call("glClearStencil", &[0]);
    gl.call("glClear", &[0x0400]);
    // Stencil 0x1FF at pixels 0 and 2 of the bottom row.
    gl.call("glEnable", &[0x0C11]);
    gl.call("glClearStencil", &[0x1FF]);
    for x in [0, 2] {
        gl.call("glScissor", &[x, 0, 1, 1]);
        gl.call("glClear", &[0x0400]);
    }
    gl.call("glDisable", &[0x0C11]);
    let want = |v: u8| [v, 0, v, 0, 0, 0, 0, 0, 0xAB];
    let s = gl.read(8, 1, GL_STENCIL_INDEX, GL_UNSIGNED_BYTE, 9);
    let v = s[0];
    assert_eq!(v, 0xFF, "0x1FF in 8 stencil bits, or masked to a byte");
    assert_eq!(s, want(v));
    // GL_BYTE masks with 2^7 - 1 (table 4.6).
    assert_eq!(gl.read(1, 1, GL_STENCIL_INDEX, GL_BYTE, 1), [v & 0x7F]);
    // GL_BITMAP: a bit a pixel, the most significant first...
    assert_eq!(gl.read(8, 1, GL_STENCIL_INDEX, GL_BITMAP, 2), [0b1010_0000, 0xAB]);
    // ...or with GL_PACK_LSB_FIRST the least.
    gl.store(GL_PACK_LSB_FIRST, 1);
    assert_eq!(gl.read(8, 1, GL_STENCIL_INDEX, GL_BITMAP, 2), [0b0000_0101, 0xAB]);
    // Bits around the ones written stay: SKIP_PIXELS 4 writes bits 4-7.
    gl.store(GL_PACK_LSB_FIRST, 0);
    gl.store(GL_PACK_SKIP_PIXELS, 4);
    assert_eq!(gl.read(4, 1, GL_STENCIL_INDEX, GL_BITMAP, 1), [0xA0 | 0b1010]);
}

#[test]
fn bad_arguments_are_errors_and_write_nothing() {
    let mut gl = Gl::new();
    gl.clear(COLOUR);
    let untouched = vec![0xAB; 4];
    assert_eq!(gl.read(1, 1, GL_RGB, GL_UNSIGNED_SHORT_4_4_4_4, 4), untouched);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_BITMAP, 4), untouched);
    assert_eq!(gl.error(), GL_INVALID_ENUM);
    assert_eq!(gl.read(1, 1, GL_RGBA, 0x1234, 4), untouched);
    assert_eq!(gl.error(), GL_INVALID_ENUM);
    // RGBA mode: no colour indices; no integer colour buffer.
    assert_eq!(gl.read(1, 1, GL_COLOR_INDEX, GL_UNSIGNED_BYTE, 4), untouched);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    assert_eq!(gl.read(1, 1, GL_RGBA_INTEGER, GL_UNSIGNED_BYTE, 4), untouched);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    gl.call("glReadPixels", &[0, 0, u64::from(u32::MAX), 1, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_BYTE), u64::from(OUT)]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    // glPixelStore: an alignment that is not 1, 2, 4 or 8, a negative
    // count, a name that is not one.
    gl.call("glPixelStorei", &[u64::from(GL_PACK_ALIGNMENT), 3]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    gl.call("glPixelStorei", &[0x0CF5, 16]); // GL_UNPACK_ALIGNMENT
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    gl.call("glPixelStorei", &[u64::from(GL_PACK_ROW_LENGTH), u64::from(u32::MAX)]);
    assert_eq!(gl.error(), GL_INVALID_VALUE);
    gl.call("glPixelStorei", &[0x1234, 1]);
    assert_eq!(gl.error(), GL_INVALID_ENUM);
    assert_eq!(gl.int(GL_PACK_ALIGNMENT), 4);
    assert_eq!(gl.int(GL_PACK_ROW_LENGTH), 0);

    // glGetTexImage: no indices; a depth format of a colour texture; an
    // integer format of a texture that is not one; a target that is not one.
    gl.tex_image(GL_RGBA8, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, &[1, 2, 3, 4]);
    for (format, kind, error) in [
        (GL_STENCIL_INDEX, GL_UNSIGNED_BYTE, GL_INVALID_ENUM),
        (GL_COLOR_INDEX, GL_UNSIGNED_BYTE, GL_INVALID_ENUM),
        (GL_DEPTH_COMPONENT, GL_UNSIGNED_INT, GL_INVALID_OPERATION),
        (GL_RGBA_INTEGER, GL_UNSIGNED_BYTE, GL_INVALID_OPERATION),
        (GL_RGB, GL_UNSIGNED_INT_8_8_8_8, GL_INVALID_OPERATION),
    ] {
        assert_eq!(gl.get(GL_TEXTURE_2D, format, kind, 4), untouched, "{format:#x} {kind:#x}");
        assert_eq!(gl.error(), error, "{format:#x} {kind:#x}");
    }
    assert_eq!(gl.get(0x8513, GL_RGBA, GL_UNSIGNED_BYTE, 4), untouched); // GL_TEXTURE_CUBE_MAP
    assert_eq!(gl.error(), GL_INVALID_ENUM);
}

#[test]
fn the_pack_modes_read_back_and_glpopclientattrib_restores_them() {
    let mut gl = Gl::new();
    let modes = [
        (GL_PACK_SWAP_BYTES, 1),
        (GL_PACK_LSB_FIRST, 1),
        (GL_PACK_ROW_LENGTH, 7),
        (GL_PACK_SKIP_ROWS, 2),
        (GL_PACK_SKIP_PIXELS, 3),
        (GL_PACK_ALIGNMENT, 8),
        (GL_PACK_IMAGE_HEIGHT, 5),
        (GL_PACK_SKIP_IMAGES, 6),
    ];
    gl.call("glPushClientAttrib", &[1]); // GL_CLIENT_PIXEL_STORE_BIT
    for (pname, value) in modes {
        gl.store(pname, value);
    }
    for (pname, value) in modes {
        assert_eq!(gl.int(pname), value, "{pname:#x}");
    }
    gl.call("glPopClientAttrib", &[]);
    let defaults = [0, 0, 0, 0, 0, 4, 0, 0];
    for ((pname, _), value) in modes.into_iter().zip(defaults) {
        assert_eq!(gl.int(pname), value, "{pname:#x}");
    }
    // glPixelStoref too.
    gl.call("glPixelStoref", &[u64::from(GL_PACK_ROW_LENGTH), u64::from(3.0f32.to_bits())]);
    assert_eq!(gl.int(GL_PACK_ROW_LENGTH), 3);
}

#[test]
fn gl_get_tex_image_reads_luminance_textures_as_table_6_1_says() {
    let mut gl = Gl::new();
    gl.store(GL_PACK_ALIGNMENT, 1);
    // GL_LUMINANCE8 of L 10 and 200.
    gl.tex_image(0x8040, 2, 1, GL_LUMINANCE, GL_UNSIGNED_BYTE, &[10, 200]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 8), [10, 0, 0, 255, 200, 0, 0, 255]);
    // L is R: not R + G + B, which was 3 L before table 6.1 zeroed G and B.
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_LUMINANCE, GL_UNSIGNED_BYTE, 3), [10, 200, 0xAB]);
    // GL_LUMINANCE8_ALPHA8.
    gl.tex_image(0x8045, 1, 1, GL_LUMINANCE_ALPHA, GL_UNSIGNED_BYTE, &[40, 70]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [40, 0, 0, 70]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_LUMINANCE_ALPHA, GL_UNSIGNED_BYTE, 2), [40, 70]);
    // GL_INTENSITY8: I in R, alpha one.
    gl.tex_image(0x804B, 1, 1, GL_LUMINANCE, GL_UNSIGNED_BYTE, &[90]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [90, 0, 0, 255]);
    // GL_ALPHA8: colour zero.
    gl.tex_image(0x803C, 1, 1, GL_ALPHA, GL_UNSIGNED_BYTE, &[77]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [0, 0, 0, 77]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_ALPHA, GL_UNSIGNED_BYTE, 1), [77]);
    // An RGB texture read as luminance: R alone.
    gl.tex_image(0x8051, 1, 1, GL_RGB, GL_UNSIGNED_BYTE, &[30, 40, 50]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_LUMINANCE, GL_UNSIGNED_BYTE, 1), [30]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [30, 40, 50, 255]);
}

#[test]
fn gl_get_tex_image_of_a_3d_texture_uses_the_image_modes() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_3D), 2]);
    // 1 x 1 x 2: slice 0 then slice 1.
    gl.memory.write_bytes(PIXELS, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    gl.call("glTexImage3D", &[GL_TEXTURE_3D, 0, GL_RGBA8, 1, 1, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.get(GL_TEXTURE_3D, GL_RGBA, GL_UNSIGNED_BYTE, 9), [1, 2, 3, 4, 5, 6, 7, 8, 0xAB]);
    // Images of 2 rows (8 bytes), the first one skipped: slices at 8 and 16.
    gl.store(GL_PACK_IMAGE_HEIGHT, 2);
    gl.store(GL_PACK_SKIP_IMAGES, 1);
    let got = gl.get(GL_TEXTURE_3D, GL_RGBA, GL_UNSIGNED_BYTE, 24);
    let mut want = vec![0xAB; 24];
    want[8..12].copy_from_slice(&[1, 2, 3, 4]);
    want[16..20].copy_from_slice(&[5, 6, 7, 8]);
    assert_eq!(got, want);
    // A 2D texture ignores them.
    gl.tex_image(GL_RGBA8, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, &[9, 9, 9, 9]);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [9, 9, 9, 9]);
}

/// Bytes 0, 37, 74... (a pattern every byte value of a field can take).
fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 37 + 11) as u8).collect()
}

#[test]
fn tex_image_then_get_tex_image_gives_the_same_bytes_back() {
    let mut gl = Gl::new();
    gl.store(GL_PACK_ALIGNMENT, 1);
    gl.call("glPixelStorei", &[0x0CF5, 1]); // GL_UNPACK_ALIGNMENT
    // Types of at most 8 bits a component, through an RGBA8 texture
    // (RGB8 for RGB formats, whose alpha is one).
    let cases = [
        (GL_RGBA, GL_UNSIGNED_BYTE, 4),
        (GL_BGRA, GL_UNSIGNED_BYTE, 4),
        (GL_RGB, GL_UNSIGNED_BYTE, 3),
        (GL_BGR, GL_UNSIGNED_BYTE, 3),
        (GL_RGBA, GL_UNSIGNED_INT_8_8_8_8, 4),
        (GL_RGBA, GL_UNSIGNED_INT_8_8_8_8_REV, 4),
        (GL_BGRA, GL_UNSIGNED_INT_8_8_8_8, 4),
        (GL_BGRA, GL_UNSIGNED_INT_8_8_8_8_REV, 4),
        (GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4, 2),
        (GL_BGRA, GL_UNSIGNED_SHORT_4_4_4_4_REV, 2),
        (GL_RGBA, GL_UNSIGNED_SHORT_5_5_5_1, 2),
        (GL_BGRA, GL_UNSIGNED_SHORT_1_5_5_5_REV, 2),
        (GL_RGB, GL_UNSIGNED_SHORT_5_6_5, 2),
        (GL_RGB, GL_UNSIGNED_SHORT_5_6_5_REV, 2),
        (GL_RGB, GL_UNSIGNED_BYTE_3_3_2, 1),
        (GL_RGB, GL_UNSIGNED_BYTE_2_3_3_REV, 1),
    ];
    for (format, kind, size) in cases {
        let internal = if components(format) == Some(3) { 0x8051 } else { GL_RGBA8 };
        let given = pattern(3 * 2 * size);
        gl.tex_image(internal, 3, 2, format, kind, &given);
        assert_eq!(gl.get(GL_TEXTURE_2D, format, kind, given.len()), given, "{format:#x} {kind:#x}");
    }
    // Wider types through a float texture (GL_RGBA32F), which keeps them.
    let halves = shorts(&[0x3C00, 0x3555, 0xC000, 0x0001, 0x7BFF, 0x8000, 0x2E66, 0x4248]);
    let floats: Vec<u8> = [0.5f32, -3.25, 1e-3, 7.0, 0.0, 1.0, 100.5, -0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    let signed = shorts(&[0, 1, 32767, (-1i16) as u16, (-32767i16) as u16, 1234, (-4321i16) as u16, 99]);
    let words: Vec<u8> = [0xFFC0_0003u32, 0x1234_5678].iter().flat_map(|w| w.to_le_bytes()).collect();
    let cases: [(u32, Vec<u8>); 7] = [
        (GL_UNSIGNED_SHORT, pattern(16)),
        (GL_SHORT, signed),
        (GL_HALF_FLOAT, halves),
        (GL_FLOAT, floats),
        (GL_BYTE, [0u8, 1, 127, 0x81, 0xC0, 64, 3, 0x90].to_vec()),
        (GL_UNSIGNED_INT_10_10_10_2, words.clone()),
        (GL_UNSIGNED_INT_2_10_10_10_REV, words),
    ];
    for (kind, given) in cases {
        let texels = given.len() / if packed(kind).is_some() { 4 } else { 4 * element_size(kind).unwrap() as usize };
        gl.tex_image(GL_RGBA32F, texels as u32, 1, GL_RGBA, kind, &given);
        assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA, kind, given.len()), given, "{kind:#x}");
    }
    // Integers through an integer texture (GL_RGBA32I).
    let ints: Vec<u8> = [-7i32, 0, 1 << 30, i32::MIN].iter().flat_map(|v| v.to_le_bytes()).collect();
    gl.tex_image(GL_RGBA32I, 1, 1, GL_RGBA_INTEGER, GL_INT, &ints);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA_INTEGER, GL_INT, 16), ints);
    // And read as shorts: clamped to the type.
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA_INTEGER, GL_SHORT, 8), shorts(&[(-7i16) as u16, 0, 32767, 0x8000]));
}

#[test]
fn a_float_texture_read_as_bytes_is_clamped() {
    let mut gl = Gl::new();
    let floats: Vec<u8> = [2.0f32, -1.0, 0.5, 1.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    gl.tex_image(GL_RGBA32F, 1, 1, GL_RGBA, GL_FLOAT, &floats);
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [255, 0, 128, 255]);
}
