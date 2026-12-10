//! The unpack side as the mirror of the pack side (#318), pixel buffer
//! objects (#319) and GL_DEPTH_STENCIL data (#320): OpenGL 2.1 sections
//! 3.6.1, 3.6.4, 4.3.2 and 6.1.4, ARB_pixel_buffer_object, and GL 3.0's
//! packed depth and stencil, with the bytes computed by hand.

use super::context::{GL_INVALID_ENUM, GL_INVALID_OPERATION};
use super::packing::*;
use super::tests_packing::{Gl, GL_RGBA32F, GL_RGBA8, GL_TEXTURE_2D, GL_TEXTURE_3D, OUT, PIXELS};
use crate::win32::GuestMemory;

const GL_PIXEL_PACK_BUFFER: u32 = 0x88EB;
const GL_PIXEL_UNPACK_BUFFER: u32 = 0x88EC;
const GL_STREAM_DRAW: u32 = 0x88E0;
const GL_DEPTH_COMPONENT24: u32 = 0x81A6;
const GL_DEPTH24_STENCIL8: u32 = 0x88F0;
const GL_DEPTH32F_STENCIL8: u32 = 0x8CAD;
/// Where a test reads a buffer object's data back to.
const BACK: u32 = 0x0061_0000;

impl Gl {
    /// glGetTexImage of level 0 into OUT under pack alignment 1, `n` bytes.
    fn get1(&mut self, target: u32, format: u32, kind: u32, n: usize) -> Vec<u8> {
        self.store(GL_PACK_ALIGNMENT, 1);
        let got = self.get(target, format, kind, n);
        self.store(GL_PACK_ALIGNMENT, 4);
        got
    }

    /// glTexImage2D of `bytes` at PIXELS, its error.
    fn tex_image_error(&mut self, internal: u32, w: u32, h: u32, format: u32, kind: u32, bytes: &[u8]) -> u32 {
        self.memory.write_bytes(PIXELS, bytes).unwrap();
        self.call("glTexImage2D", &[GL_TEXTURE_2D, 0, internal, w, h, 0, format, kind, PIXELS].map(u64::from));
        self.error()
    }

    /// A new buffer object bound to `target`, `bytes` its data.
    fn buffer(&mut self, target: u32, bytes: &[u8]) -> u32 {
        self.call("glGenBuffers", &[1, u64::from(BACK)]);
        let name = self.memory.read_u32(BACK).unwrap();
        self.call("glBindBuffer", &[u64::from(target), u64::from(name)]);
        self.memory.write_bytes(PIXELS, bytes).unwrap();
        self.call("glBufferData", &[u64::from(target), bytes.len() as u64, u64::from(PIXELS), u64::from(GL_STREAM_DRAW)]);
        assert_eq!(self.error(), 0);
        name
    }

    /// The data of the buffer bound to `target`: `n` bytes.
    fn buffer_data(&mut self, target: u32, n: usize) -> Vec<u8> {
        self.call("glGetBufferSubData", &[u64::from(target), 0, n as u64, u64::from(BACK)]);
        self.memory.read_bytes(BACK, n).unwrap()
    }

    fn unbind(&mut self, target: u32) {
        self.call("glBindBuffer", &[u64::from(target), 0]);
    }

    fn float(&mut self, name: &str, values: &[f32]) {
        let args: Vec<u64> = values.iter().map(|v| u64::from(v.to_bits())).collect();
        self.call(name, &args);
    }
}

// #318: the unpack modes.

#[test]
fn unpack_names_are_the_pack_names_on_the_other_side() {
    assert_eq!(store_mode(GL_UNPACK_SWAP_BYTES), Some((true, GL_PACK_SWAP_BYTES)));
    assert_eq!(store_mode(GL_UNPACK_ALIGNMENT), Some((true, GL_PACK_ALIGNMENT)));
    assert_eq!(store_mode(GL_UNPACK_SKIP_IMAGES), Some((true, GL_PACK_SKIP_IMAGES)));
    assert_eq!(store_mode(GL_UNPACK_IMAGE_HEIGHT), Some((true, GL_PACK_IMAGE_HEIGHT)));
    assert_eq!(store_mode(GL_PACK_LSB_FIRST), Some((false, GL_PACK_LSB_FIRST)));
    assert_eq!(store_mode(0x0D06), None);
}

#[test]
fn the_unpack_modes_read_back_and_glpopclientattrib_restores_them() {
    let mut gl = Gl::new();
    let modes = [
        (GL_UNPACK_SWAP_BYTES, 1),
        (GL_UNPACK_LSB_FIRST, 1),
        (GL_UNPACK_ROW_LENGTH, 7),
        (GL_UNPACK_SKIP_ROWS, 2),
        (GL_UNPACK_SKIP_PIXELS, 3),
        (GL_UNPACK_ALIGNMENT, 2),
        (GL_UNPACK_IMAGE_HEIGHT, 5),
        (GL_UNPACK_SKIP_IMAGES, 6),
    ];
    gl.call("glPushClientAttrib", &[1]); // GL_CLIENT_PIXEL_STORE_BIT
    for (pname, value) in modes {
        gl.store(pname, value);
    }
    for (pname, value) in modes {
        assert_eq!(gl.int(pname), value, "{pname:#x}");
    }
    // The pack side is its own.
    assert_eq!(gl.int(GL_PACK_ROW_LENGTH), 0);
    gl.call("glPopClientAttrib", &[]);
    let defaults = [0, 0, 0, 0, 0, 4, 0, 0];
    for ((pname, _), value) in modes.into_iter().zip(defaults) {
        assert_eq!(gl.int(pname), value, "{pname:#x}");
    }
    gl.call("glPixelStorei", &[u64::from(GL_UNPACK_SKIP_ROWS), u64::from(u32::MAX)]);
    assert_eq!(gl.error(), super::context::GL_INVALID_VALUE);
}

#[test]
fn gl_tex_image_reads_rows_and_skips_as_gl_read_pixels_writes_them() {
    let mut gl = Gl::new();
    // RGBA bytes, 2 x 2, GL_UNPACK_ROW_LENGTH 4, SKIP_PIXELS 1,
    // SKIP_ROWS 1: rows 16 bytes apart, the first group at 16 + 4 (the
    // pack test's layout, read instead of written).
    let mut data = vec![0xEE; 48];
    data[20..28].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    data[36..44].copy_from_slice(&[9, 10, 11, 12, 13, 14, 15, 16]);
    gl.store(GL_UNPACK_ROW_LENGTH, 4);
    gl.store(GL_UNPACK_SKIP_PIXELS, 1);
    gl.store(GL_UNPACK_SKIP_ROWS, 1);
    gl.tex_image(GL_RGBA8, 2, 2, GL_RGBA, GL_UNSIGNED_BYTE, &data);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 16), (1..=16).collect::<Vec<u8>>());
    // The same through a float texture (the other reader).
    gl.tex_image(GL_RGBA32F, 2, 2, GL_RGBA, GL_UNSIGNED_BYTE, &data);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 16), (1..=16).collect::<Vec<u8>>());
    // RGB of 3 x 2 at GL_UNPACK_ALIGNMENT 8: 9 bytes a row, 16 apart.
    gl.store(GL_UNPACK_ROW_LENGTH, 0);
    gl.store(GL_UNPACK_SKIP_PIXELS, 0);
    gl.store(GL_UNPACK_SKIP_ROWS, 0);
    gl.store(GL_UNPACK_ALIGNMENT, 8);
    let mut data = vec![0xEE; 25];
    data[..9].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    data[16..25].copy_from_slice(&[10, 11, 12, 13, 14, 15, 16, 17, 18]);
    gl.tex_image(0x8051, 3, 2, GL_RGB, GL_UNSIGNED_BYTE, &data); // GL_RGB8
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGB, GL_UNSIGNED_BYTE, 18), (1..=18).collect::<Vec<u8>>());
}

#[test]
fn gl_unpack_swap_bytes_reverses_each_element() {
    let mut gl = Gl::new();
    gl.store(GL_UNPACK_SWAP_BYTES, 1);
    // Shorts 0x1234 0x5678 0x9ABC 0xFFFF given big-endian.
    let shorts = [0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xFF, 0xFF];
    gl.tex_image(GL_RGBA32F, 1, 1, GL_RGBA, GL_UNSIGNED_SHORT, &shorts);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_SHORT, 8), [0x34, 0x12, 0x78, 0x56, 0xBC, 0x9A, 0xFF, 0xFF]);
    // A packed type is one element: 5_6_5 red, 0xF800, as F8 00.
    gl.tex_image(0x8051, 1, 1, GL_RGB, GL_UNSIGNED_SHORT_5_6_5, &[0xF8, 0x00]);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGB, GL_UNSIGNED_BYTE, 3), [255, 0, 0]);
    // A float.
    let mut f = 0.5f32.to_be_bytes().to_vec();
    f.extend_from_slice(&[0; 12]);
    gl.tex_image(GL_RGBA32F, 1, 1, GL_RGBA, GL_FLOAT, &f);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RED, GL_FLOAT, 4), 0.5f32.to_le_bytes());
    // Bytes are bytes.
    gl.tex_image(GL_RGBA8, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, &[1, 2, 3, 4]);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [1, 2, 3, 4]);
}

#[test]
fn gl_tex_image_3d_uses_the_unpack_image_modes() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_3D), 2]);
    // 1 x 1 x 2 of RGBA bytes, images of 2 rows (8 bytes), the first
    // skipped: slices at 8 and 16.
    gl.store(GL_UNPACK_IMAGE_HEIGHT, 2);
    gl.store(GL_UNPACK_SKIP_IMAGES, 1);
    let mut data = vec![0xEE; 24];
    data[8..12].copy_from_slice(&[1, 2, 3, 4]);
    data[16..20].copy_from_slice(&[5, 6, 7, 8]);
    gl.memory.write_bytes(PIXELS, &data).unwrap();
    gl.call("glTexImage3D", &[GL_TEXTURE_3D, 0, GL_RGBA8, 1, 1, 2, 0, GL_RGBA, GL_UNSIGNED_BYTE, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.get1(GL_TEXTURE_3D, GL_RGBA, GL_UNSIGNED_BYTE, 8), [1, 2, 3, 4, 5, 6, 7, 8]);
    // A 2D image ignores them.
    gl.tex_image(GL_RGBA8, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, &[9, 9, 9, 9]);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [9, 9, 9, 9]);
}

#[test]
fn int_and_unsigned_int_colours_are_normalized_by_their_own_range() {
    // Table 2.9: c / (2^32 - 1) and c / (2^31 - 1), not c / 255.
    let mut gl = Gl::new();
    let words: Vec<u8> = [0xFFFF_FFFFu32, 0x3333_3333, 0x6666_6666, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    gl.tex_image(GL_RGBA8, 1, 1, GL_RGBA, GL_UNSIGNED_INT, &words);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [255, 51, 102, 0]);
    let ints: Vec<u8> = [0x7FFF_FFFFi32, 0x3333_3333, -5, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    gl.tex_image(GL_RGBA8, 1, 1, GL_RGBA, GL_INT, &ints);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [255, 102, 0, 0]);
}

#[test]
fn unpack_reads_bitmaps_with_lsb_first_and_skips() {
    let store = PixelStore { lsb_first: true, skip_pixels: 3, ..PixelStore::default() };
    let unpack = Unpack { store: &store, size: [8, 1, 1], format: GL_COLOR_INDEX, kind: GL_BITMAP, three_d: false };
    // Bits 3..11 of 0b0000_1000, 0b0000_0101, least significant first:
    // pixel 0 is bit 3 of byte 0, pixels 5 and 7 bits 0 and 2 of byte 1.
    assert_eq!(unpack.indices(&[0b0000_1000, 0b0000_0101]), [1, 0, 0, 0, 0, 1, 0, 1]);
    // As glBitmap keeps it: the leftmost pixel the most significant bit.
    assert_eq!(unpack.bitmap_rows(&[0b0000_1000, 0b0000_0101]), [0b1000_0101]);
    let msb = PixelStore::default();
    let unpack = Unpack { store: &msb, size: [3, 2, 1], format: GL_COLOR_INDEX, kind: GL_BITMAP, three_d: false };
    // Rows of 1 byte padded to 4.
    assert_eq!(unpack.span(), 5);
    assert_eq!(unpack.indices(&[0b1010_0000, 0, 0, 0, 0b0100_0000]), [1, 0, 1, 0, 1, 0]);
    // Index types as they are; SWAP_BYTES done before (`prepare`).
    let swap = PixelStore { swap_bytes: true, alignment: 1, ..PixelStore::default() };
    let unpack = Unpack { store: &swap, size: [2, 1, 1], format: GL_STENCIL_INDEX, kind: GL_SHORT, three_d: false };
    let mut bytes = vec![0xFF, 0xFE, 0x01, 0x00];
    unpack.prepare(&mut bytes);
    assert_eq!(unpack.indices(&bytes), [-2, 256]);
}

#[test]
fn gl_bitmap_and_gl_draw_pixels_follow_the_unpack_modes() {
    let mut gl = Gl::new();
    gl.clear([0.0, 0.0, 0.0, 1.0]);
    gl.float("glRasterPos2f", &[-1.0, -1.0]);
    // One row of 8 bits, 0x01: with GL_UNPACK_LSB_FIRST pixel 0.
    gl.store(GL_UNPACK_LSB_FIRST, 1);
    gl.memory.write_bytes(PIXELS, &[0x01]).unwrap();
    let bitmap = [8u64, 1, 0, 0, 0, 0, u64::from(PIXELS)];
    gl.call("glBitmap", &bitmap);
    assert_eq!(gl.read(8, 1, GL_RED, GL_UNSIGNED_BYTE, 8), [255, 0, 0, 0, 0, 0, 0, 0]);
    // Without it, pixel 7.
    gl.clear([0.0, 0.0, 0.0, 1.0]);
    gl.store(GL_UNPACK_LSB_FIRST, 0);
    gl.call("glBitmap", &bitmap);
    assert_eq!(gl.read(8, 1, GL_RED, GL_UNSIGNED_BYTE, 8), [0, 0, 0, 0, 0, 0, 0, 255]);
    // glDrawPixels skips a pixel and swaps shorts.
    gl.clear([0.0, 0.0, 0.0, 1.0]);
    gl.store(GL_UNPACK_SKIP_PIXELS, 1);
    gl.store(GL_UNPACK_SWAP_BYTES, 1);
    let shorts = [0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x00, 0xFF, 0xFF];
    gl.memory.write_bytes(PIXELS, &shorts).unwrap();
    gl.call("glDrawPixels", &[1, 1, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_SHORT), u64::from(PIXELS)]);
    assert_eq!(gl.read(1, 1, GL_RGBA, GL_UNSIGNED_BYTE, 4), [255, 128, 0, 255]);
}

#[test]
fn the_polygon_stipple_is_unpacked_and_packed_as_a_bitmap() {
    let mut gl = Gl::new();
    // Section 3.5.6: GL_UNPACK_LSB_FIRST counts. Row bytes 0x01 0 0 0:
    // the leftmost pixel, stored as the most significant bit.
    gl.store(GL_UNPACK_LSB_FIRST, 1);
    let mut rows = vec![0u8; 128];
    rows[0] = 0x01;
    gl.memory.write_bytes(PIXELS, &rows).unwrap();
    gl.call("glPolygonStipple", &[u64::from(PIXELS)]);
    gl.memory.write_bytes(OUT, &[0xAB; 128]).unwrap();
    gl.call("glGetPolygonStipple", &[u64::from(OUT)]);
    let got = gl.memory.read_bytes(OUT, 128).unwrap();
    assert_eq!(got[0], 0x80);
    assert!(got[1..].iter().all(|&b| b == 0));
    // Packed with GL_PACK_LSB_FIRST: 0x01 again.
    gl.store(GL_PACK_LSB_FIRST, 1);
    gl.call("glGetPolygonStipple", &[u64::from(OUT)]);
    assert_eq!(gl.memory.read_bytes(OUT, 1).unwrap(), [0x01]);
}

// #319: pixel buffer objects.

#[test]
fn gl_tex_image_reads_from_the_pixel_unpack_buffer_at_an_offset() {
    let mut gl = Gl::new();
    let name = gl.buffer(GL_PIXEL_UNPACK_BUFFER, &[0, 0, 0, 0, 10, 20, 30, 40]);
    assert_eq!(gl.int(0x88EF), name, "GL_PIXEL_UNPACK_BUFFER_BINDING");
    // The pointer is an offset: 4.
    gl.call("glTexImage2D", &[GL_TEXTURE_2D, 0, GL_RGBA8, 1, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, 4].map(u64::from));
    assert_eq!(gl.error(), 0);
    // A null pointer is offset 0, not "no data" (issue 19 of the extension).
    gl.call("glTexSubImage2D", &[GL_TEXTURE_2D, 0, 0, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, 0].map(u64::from));
    gl.unbind(GL_PIXEL_UNPACK_BUFFER);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [0, 0, 0, 0]);
    gl.buffer(GL_PIXEL_UNPACK_BUFFER, &[0, 0, 0, 0, 10, 20, 30, 40]);
    gl.call("glTexImage2D", &[GL_TEXTURE_2D, 0, GL_RGBA8, 1, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, 4].map(u64::from));
    gl.unbind(GL_PIXEL_UNPACK_BUFFER);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [10, 20, 30, 40]);
}

#[test]
fn gl_read_pixels_writes_into_the_pixel_pack_buffer_at_an_offset() {
    let mut gl = Gl::new();
    gl.clear([0.2, 0.4, 0.0, 0.6]);
    let name = gl.buffer(GL_PIXEL_PACK_BUFFER, &[0xAB; 12]);
    assert_eq!(gl.int(0x88ED), name, "GL_PIXEL_PACK_BUFFER_BINDING");
    gl.call("glReadPixels", &[0, 0, 1, 1, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_BYTE), 4]);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 12), [0xAB, 0xAB, 0xAB, 0xAB, 51, 102, 0, 153, 0xAB, 0xAB, 0xAB, 0xAB]);
    // glGetTexImage too.
    gl.unbind(GL_PIXEL_PACK_BUFFER);
    gl.tex_image(GL_RGBA8, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, &[1, 2, 3, 4]);
    gl.call("glBindBuffer", &[u64::from(GL_PIXEL_PACK_BUFFER), u64::from(name)]);
    gl.call("glGetTexImage", &[u64::from(GL_TEXTURE_2D), 0, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_BYTE), 8]);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 12)[8..], [1, 2, 3, 4]);
}

#[test]
fn a_pixel_buffer_round_trip_gives_the_same_pixels_back() {
    // Read the framebuffer into a buffer, upload a texture from the same
    // buffer, read the texture back.
    let mut gl = Gl::new();
    gl.clear([1.0, 0.0, 1.0, 1.0]);
    let name = gl.buffer(GL_PIXEL_PACK_BUFFER, &[0; 32]);
    gl.store(GL_PACK_SWAP_BYTES, 1);
    gl.call("glReadPixels", &[0, 0, 2, 1, u64::from(GL_RGB), u64::from(GL_UNSIGNED_SHORT_5_6_5), 0]);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 4), [0xF8, 0x1F, 0xF8, 0x1F]);
    gl.unbind(GL_PIXEL_PACK_BUFFER);
    gl.call("glBindBuffer", &[u64::from(GL_PIXEL_UNPACK_BUFFER), u64::from(name)]);
    gl.store(GL_UNPACK_SWAP_BYTES, 1);
    gl.call("glTexImage2D", &[GL_TEXTURE_2D, 0, 0x8051, 2, 1, 0, GL_RGB, GL_UNSIGNED_SHORT_5_6_5, 0].map(u64::from));
    assert_eq!(gl.error(), 0);
    gl.unbind(GL_PIXEL_UNPACK_BUFFER);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGB, GL_UNSIGNED_BYTE, 6), [255, 0, 255, 255, 0, 255]);
}

#[test]
fn pixel_buffer_errors_leave_everything_as_it_was() {
    let mut gl = Gl::new();
    gl.clear([1.0, 1.0, 1.0, 1.0]);
    // Too small: 2 pixels of RGBA bytes at offset 4 of 8.
    gl.buffer(GL_PIXEL_PACK_BUFFER, &[0xAB; 8]);
    gl.call("glReadPixels", &[0, 0, 2, 1, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_BYTE), 4]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 8), [0xAB; 8]);
    // An offset that is not a multiple of the type's size.
    gl.call("glReadPixels", &[0, 0, 1, 1, u64::from(GL_RED), u64::from(GL_UNSIGNED_SHORT), 1]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 8), [0xAB; 8]);
    // A packed type's size is its element's: 4 for 8_8_8_8 at offset 2.
    gl.call("glReadPixels", &[0, 0, 1, 1, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_INT_8_8_8_8), 2]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    // Mapped.
    gl.call("glMapBuffer", &[u64::from(GL_PIXEL_PACK_BUFFER), 0x88BA]);
    gl.call("glReadPixels", &[0, 0, 1, 1, u64::from(GL_RGBA), u64::from(GL_UNSIGNED_BYTE), 0]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    gl.call("glUnmapBuffer", &[u64::from(GL_PIXEL_PACK_BUFFER)]);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 8), [0xAB; 8]);
    gl.unbind(GL_PIXEL_PACK_BUFFER);

    // Unpacking: too small, misaligned, mapped; the texture keeps its image.
    gl.tex_image(GL_RGBA8, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, &[1, 2, 3, 4]);
    gl.buffer(GL_PIXEL_UNPACK_BUFFER, &[9; 8]);
    gl.call("glTexSubImage2D", &[GL_TEXTURE_2D, 0, 0, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, 5].map(u64::from));
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    gl.call("glTexImage2D", &[GL_TEXTURE_2D, 0, GL_RGBA8, 1, 1, 0, GL_RGBA, GL_FLOAT, 2].map(u64::from));
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    gl.call("glMapBuffer", &[u64::from(GL_PIXEL_UNPACK_BUFFER), 0x88B8]);
    gl.call("glTexImage2D", &[GL_TEXTURE_2D, 0, GL_RGBA8, 1, 1, 0, GL_RGBA, GL_UNSIGNED_BYTE, 0].map(u64::from));
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    gl.call("glUnmapBuffer", &[u64::from(GL_PIXEL_UNPACK_BUFFER)]);
    gl.unbind(GL_PIXEL_UNPACK_BUFFER);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_RGBA, GL_UNSIGNED_BYTE, 4), [1, 2, 3, 4]);
}

#[test]
fn bitmaps_stipples_and_pixel_maps_come_from_the_pixel_unpack_buffer() {
    let mut gl = Gl::new();
    gl.clear([0.0, 0.0, 0.0, 1.0]);
    gl.float("glRasterPos2f", &[-1.0, -1.0]);
    // glBitmap at offset 3: bitmaps have no alignment rule.
    let mut data = vec![0u8; 3 + 128];
    data[3] = 0x80;
    gl.buffer(GL_PIXEL_UNPACK_BUFFER, &data);
    gl.call("glBitmap", &[8, 1, 0, 0, 0, 0, 3]);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.read(2, 1, GL_RED, GL_UNSIGNED_BYTE, 2), [255, 0]);
    // glPolygonStipple from offset 3: row 0's first byte 0x80.
    gl.call("glPolygonStipple", &[3]);
    assert_eq!(gl.error(), 0);
    // One past the end: an error, the stipple unchanged.
    gl.call("glPolygonStipple", &[4]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    gl.unbind(GL_PIXEL_UNPACK_BUFFER);
    gl.call("glGetPolygonStipple", &[u64::from(OUT)]);
    assert_eq!(gl.memory.read_bytes(OUT, 2).unwrap(), [0x80, 0]);
    // ...and into the pack buffer.
    gl.buffer(GL_PIXEL_PACK_BUFFER, &[0xAB; 130]);
    gl.call("glGetPolygonStipple", &[2]);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 4), [0xAB, 0xAB, 0x80, 0]);
    gl.unbind(GL_PIXEL_PACK_BUFFER);
    // glPixelMapfv of GL_PIXEL_MAP_I_TO_R (2 floats) from offset 4, read
    // back into the pack buffer at offset 8.
    let floats: Vec<u8> = [0.0f32, 0.25, 0.75].iter().flat_map(|f| f.to_le_bytes()).collect();
    gl.buffer(GL_PIXEL_UNPACK_BUFFER, &floats);
    gl.call("glPixelMapfv", &[0x0C72, 2, 4]);
    assert_eq!(gl.error(), 0);
    gl.call("glPixelMapfv", &[0x0C72, 2, 2]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION, "2 is not a multiple of a float");
    gl.unbind(GL_PIXEL_UNPACK_BUFFER);
    gl.buffer(GL_PIXEL_PACK_BUFFER, &[0; 16]);
    gl.call("glGetPixelMapfv", &[0x0C72, 8]);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 16)[8..], floats[4..]);
    gl.call("glGetPixelMapfv", &[0x0C72, 12]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION, "8 bytes at 12 of 16");
}

// #320: GL_DEPTH_STENCIL.

#[test]
fn depth_stencil_groups_are_packed_as_gl_3_0_says() {
    // GL_UNSIGNED_INT_24_8: depth in the high 24 bits, stencil the low 8.
    assert_eq!(depth_stencil_bytes(GL_UNSIGNED_INT_24_8, 1.0, 0x1FF), [0xFF; 4]);
    // 0.25 x (2^24 - 1) = 4194303.75, rounded 0x400000.
    assert_eq!(depth_stencil_bytes(GL_UNSIGNED_INT_24_8, 0.25, 3), 0x4000_0003u32.to_le_bytes());
    assert_eq!(depth_stencil_bytes(GL_UNSIGNED_INT_24_8, 2.0, 0), 0xFFFF_FF00u32.to_le_bytes(), "clamped");
    // GL_FLOAT_32_UNSIGNED_INT_24_8_REV: the float, then the stencil word.
    assert_eq!(depth_stencil_bytes(GL_FLOAT_32_UNSIGNED_INT_24_8_REV, 0.25, 0x105), [0, 0, 0x80, 0x3E, 5, 0, 0, 0]);
    // Read back.
    assert_eq!(depth_stencil_of(GL_UNSIGNED_INT_24_8, &0xFFFF_FF2Au32.to_le_bytes()), (1.0, 0x2A));
    assert_eq!(depth_stencil_of(GL_FLOAT_32_UNSIGNED_INT_24_8_REV, &[0, 0, 0x80, 0x3E, 5, 0xFF, 0, 0]), (0.25, 5));
    // A group is one element: 4 and 8 bytes.
    let store = PixelStore::default();
    assert_eq!(layout(&store, [3, 1, 1], GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, false).row, 12);
    assert_eq!(layout(&store, [3, 1, 1], GL_DEPTH_STENCIL, GL_FLOAT_32_UNSIGNED_INT_24_8_REV, false).row, 24);
    // The format takes only its two types, and they only it.
    assert_eq!(check(GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8), Ok(()));
    assert_eq!(check(GL_DEPTH_STENCIL, GL_FLOAT_32_UNSIGNED_INT_24_8_REV), Ok(()));
    assert_eq!(check(GL_DEPTH_STENCIL, GL_UNSIGNED_INT), Err(GL_INVALID_ENUM));
    assert_eq!(check(GL_DEPTH_COMPONENT, GL_UNSIGNED_INT_24_8), Err(GL_INVALID_OPERATION));
    assert_eq!(check(GL_RGBA, GL_FLOAT_32_UNSIGNED_INT_24_8_REV), Err(GL_INVALID_OPERATION));
}

#[test]
fn gl_read_pixels_reads_depth_and_stencil_together() {
    let mut gl = Gl::new();
    // Depth 0.25 (a double: two 32-bit halves), stencil 0x2A.
    let bits = 0.25f64.to_bits();
    gl.call("glClearDepth", &[bits & 0xFFFF_FFFF, bits >> 32]);
    gl.call("glClearStencil", &[0x2A]);
    gl.call("glClear", &[0x0100 | 0x0400]);
    assert_eq!(gl.read(1, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 5), [0x2A, 0, 0, 0x40, 0xAB]);
    assert_eq!(gl.read(1, 1, GL_DEPTH_STENCIL, GL_FLOAT_32_UNSIGNED_INT_24_8_REV, 9), [0, 0, 0x80, 0x3E, 0x2A, 0, 0, 0, 0xAB]);
    // Two pixels; GL_PACK_SWAP_BYTES swaps each 4-byte part.
    gl.store(GL_PACK_SWAP_BYTES, 1);
    assert_eq!(gl.read(2, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 8), [0x40, 0, 0, 0x2A, 0x40, 0, 0, 0x2A]);
    assert_eq!(gl.read(1, 1, GL_DEPTH_STENCIL, GL_FLOAT_32_UNSIGNED_INT_24_8_REV, 8), [0x3E, 0x80, 0, 0, 0, 0, 0, 0x2A]);
    gl.store(GL_PACK_SWAP_BYTES, 0);
    // Through a pixel pack buffer.
    gl.buffer(GL_PIXEL_PACK_BUFFER, &[0; 8]);
    gl.call("glReadPixels", &[0, 0, 1, 1, u64::from(GL_DEPTH_STENCIL), u64::from(GL_UNSIGNED_INT_24_8), 4]);
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.buffer_data(GL_PIXEL_PACK_BUFFER, 8), [0, 0, 0, 0, 0x2A, 0, 0, 0x40]);
    gl.call("glReadPixels", &[0, 0, 1, 1, u64::from(GL_DEPTH_STENCIL), u64::from(GL_FLOAT_32_UNSIGNED_INT_24_8_REV), 4]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION, "8 bytes at 4 of 8");
    gl.unbind(GL_PIXEL_PACK_BUFFER);
    // A wrong type: nothing written.
    assert_eq!(gl.read(1, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT, 4), [0xAB; 4]);
    assert_eq!(gl.error(), GL_INVALID_ENUM);
}

#[test]
fn depth_stencil_textures_give_their_words_back() {
    let mut gl = Gl::new();
    // Each word's depth and stencil exactly: 24 bits of depth fit a float.
    let words: Vec<u8> = [0xFFFF_FF2Au32, 0x0000_0001, 0x1234_5678, 0x8000_00FF].iter().flat_map(|w| w.to_le_bytes()).collect();
    gl.tex_image(GL_DEPTH24_STENCIL8, 2, 2, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, &words);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 16), words);
    // Depth alone: 1.0 is 0xFFFFFFFF as an unsigned int.
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_DEPTH_COMPONENT, GL_UNSIGNED_INT, 4), [0xFF; 4]);
    // A sub-image changes one texel's depth and stencil.
    gl.memory.write_bytes(PIXELS, &0x0000_0177u32.to_le_bytes()).unwrap();
    gl.call("glTexSubImage2D", &[GL_TEXTURE_2D, 0, 1, 1, 1, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    let got = gl.get1(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 16);
    assert_eq!(got[..12], words[..12]);
    assert_eq!(got[12..], 0x0000_0177u32.to_le_bytes());
    // GL_FLOAT_32_UNSIGNED_INT_24_8_REV into GL_DEPTH32F_STENCIL8: the
    // float as it is, the word's other 24 bits zero when read back.
    let given = [0.75f32.to_le_bytes(), [9, 0xEE, 0xEE, 0xEE]].concat();
    gl.tex_image(GL_DEPTH32F_STENCIL8, 1, 1, GL_DEPTH_STENCIL, GL_FLOAT_32_UNSIGNED_INT_24_8_REV, &given);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_FLOAT_32_UNSIGNED_INT_24_8_REV, 8), [0.75f32.to_le_bytes(), [9, 0, 0, 0]].concat());
    // 0.75 x (2^24 - 1) = 12582911.25: 0xBFFFFF.
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 4), [9, 0xFF, 0xFF, 0xBF]);
    // From a pixel unpack buffer.
    gl.buffer(GL_PIXEL_UNPACK_BUFFER, &words);
    gl.call("glTexImage2D", &[GL_TEXTURE_2D, 0, GL_DEPTH24_STENCIL8, 1, 1, 0, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 8].map(u64::from));
    assert_eq!(gl.error(), 0);
    gl.unbind(GL_PIXEL_UNPACK_BUFFER);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 4), words[8..12]);
}

#[test]
fn depth_stencil_data_and_textures_go_only_together() {
    let mut gl = Gl::new();
    let word = 0xFFFF_FF01u32.to_le_bytes();
    // GL 3.0 section 3.8.1: depth data for a colour texture, colour data
    // for a depth one.
    assert_eq!(gl.tex_image_error(GL_RGBA8, 1, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, &word), GL_INVALID_OPERATION);
    assert_eq!(gl.tex_image_error(GL_DEPTH24_STENCIL8, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, &word), GL_INVALID_OPERATION);
    // Depth and stencil data for a depth texture is depth data.
    assert_eq!(gl.tex_image_error(GL_DEPTH_COMPONENT24, 1, 1, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, &word), 0);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_DEPTH_COMPONENT, GL_UNSIGNED_BYTE, 1), [255]);
    // ...but has no stencil to read back.
    assert_eq!(gl.get(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 4), [0xAB; 4]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    // Depth data for a depth-stencil texture: its stencil zero.
    assert_eq!(gl.tex_image_error(GL_DEPTH24_STENCIL8, 1, 1, GL_DEPTH_COMPONENT, GL_FLOAT, &0.5f32.to_le_bytes()), 0);
    assert_eq!(gl.get1(GL_TEXTURE_2D, GL_DEPTH_STENCIL, GL_UNSIGNED_INT_24_8, 4), 0x8000_0000u32.to_le_bytes());
}
