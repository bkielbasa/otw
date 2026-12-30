//! glGetCompressedTexImage (#328, OpenGL 2.1 section 6.1.4): the blocks
//! a level was given come back byte for byte, a level that was not given
//! as blocks (or changed since) is encoded, into memory or a pixel pack
//! buffer. The encoder's blocks are computed by hand.

use super::compress::{decode, encode, texels_hash};
use super::context::{GL_INVALID_ENUM, GL_INVALID_OPERATION, GL_INVALID_VALUE};
use super::tests_packing::{Gl, GL_TEXTURE_2D, OUT, PIXELS};
use crate::win32::d3d11::bc;
use crate::win32::GuestMemory;

const DXT1: u32 = 0x83F0;
const DXT1_RGBA: u32 = 0x83F1;
const DXT3: u32 = 0x83F2;
const DXT5: u32 = 0x83F3;
const SRGB_DXT1: u32 = 0x8C4C;
const RGTC1: u32 = 0x8DBB;
const RGTC2: u32 = 0x8DBD;
const BPTC: u32 = 0x8E8C;
const GL_TEXTURE_COMPRESSED_IMAGE_SIZE: u32 = 0x86A0;
const GL_TEXTURE_COMPRESSED: u32 = 0x86A1;
const GL_TEXTURE_CUBE_MAP: u32 = 0x8513;
const GL_TEXTURE_CUBE_MAP_POSITIVE_X: u32 = 0x8515;
const GL_PIXEL_PACK_BUFFER: u32 = 0x88EB;
const GL_STREAM_READ: u32 = 0x88E1;
const RED: u32 = 0xFFFF_0000;
const BLACK: u32 = 0xFF00_0000;
const WHITE: u32 = 0xFFFF_FFFF;
const BLUE: u32 = 0xFF00_00FF;

/// A 4 x 4 image whose two left columns are `left` and two right `right`.
fn halves(left: u32, right: u32) -> Vec<u32> {
    (0..16).map(|i| if i % 4 < 2 { left } else { right }).collect()
}

// The encoder.

#[test]
fn bc1_of_one_colour_is_its_565_twice_with_index_0() {
    // Red is 565 0xF800.
    assert_eq!(encode(DXT1, &[RED; 16], 4, 4).unwrap(), [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0]);
    // A 2 x 2 image is one block, its edge repeated.
    assert_eq!(encode(DXT1, &[BLUE; 4], 2, 2).unwrap(), [0x1F, 0x00, 0x1F, 0x00, 0, 0, 0, 0]);
}

#[test]
fn bc1_of_two_colours_puts_them_at_the_ends() {
    // White is c0 (0xFFFF > 0: four colours), black c1. Each row's
    // texels are indices 0, 0, 1, 1: bits 01 01 00 00, 0x50.
    let block = encode(DXT1, &halves(WHITE, BLACK), 4, 4).unwrap();
    assert_eq!(block, [0xFF, 0xFF, 0x00, 0x00, 0x50, 0x50, 0x50, 0x50]);
    let decoded = bc::decode(bc::BC1_UNORM, &block);
    assert_eq!((decoded[0], decoded[3]), ([1.0; 4], [0.0, 0.0, 0.0, 1.0]));
}

#[test]
fn bc1_with_alpha_uses_its_three_colour_mode_for_transparent_texels() {
    // Transparent texels: index 3 (transparent black), so c0 <= c1.
    let block = encode(DXT1_RGBA, &halves(0x0000_0000, RED), 4, 4).unwrap();
    assert_eq!(&block[..4], [0x00, 0xF8, 0x00, 0xF8]);
    // Rows: 3, 3, 0, 0: bits 00 00 11 11, 0x0F.
    assert_eq!(&block[4..], [0x0F; 4]);
    let decoded = bc::decode(bc::BC1_UNORM, &block);
    assert_eq!((decoded[0], decoded[2]), ([0.0; 4], [1.0, 0.0, 0.0, 1.0]));
}

#[test]
fn bc4_of_two_values_uses_its_eight_value_mode() {
    // e0 255, e1 0; rows 0, 0, 1, 1 of three bits: 0x240 a row, 12 bits.
    let block = encode(RGTC1, &halves(RED, BLACK), 4, 4).unwrap();
    assert_eq!(block, [255, 0, 0x40, 0x02, 0x24, 0x40, 0x02, 0x24]);
    // One value: e0 = e1, every index 0.
    assert_eq!(encode(RGTC1, &[0xFF80_0000; 16], 4, 4).unwrap(), [128, 128, 0, 0, 0, 0, 0, 0]);
    // RGTC2: red's block, then green's (all 0).
    let two = encode(RGTC2, &halves(RED, BLACK), 4, 4).unwrap();
    assert_eq!(two.len(), 16);
    assert_eq!(&two[..8], block);
    assert_eq!(&two[8..], [0; 8]);
}

#[test]
fn bc2_and_bc3_carry_alpha_and_decode_back_close() {
    // Alpha 0x80 x 15 / 255 = 7.53: 8 in each nibble.
    let block = encode(DXT3, &[0x80FF_0000; 16], 4, 4).unwrap();
    assert_eq!(&block[..8], [0x88; 8]);
    assert_eq!(&block[8..12], [0x00, 0xF8, 0x00, 0xF8]);
    // BC3's alpha is a BC4 block: one value, 128.
    let block = encode(DXT5, &[0x80FF_0000; 16], 4, 4).unwrap();
    assert_eq!(&block[..8], [128, 128, 0, 0, 0, 0, 0, 0]);
}

/// A 4 x 4 gradient with alpha, as 0xAARRGGBB.
fn gradient() -> Vec<u32> {
    (0..16u32).map(|i| u32::from_be_bytes([255 - 8 * i as u8, 16 * i as u8, 255 - 16 * i as u8, 64 + 8 * i as u8])).collect()
}

fn close(format: u32, block: &[u8], texels: &[u32], tolerance: f32) {
    let decoded = bc::decode(format, block);
    for (i, &t) in texels.iter().enumerate() {
        let want = crate::win32::raster::unpack_argb(t);
        for c in 0..4 {
            assert!((decoded[i][c] - want[c]).abs() <= tolerance, "texel {i} channel {c}: {} against {}", decoded[i][c], want[c]);
        }
    }
}

#[test]
fn bc7_mode_6_decodes_back_within_a_few_steps() {
    let texels = gradient();
    let block = encode(BPTC, &texels, 4, 4).unwrap();
    // Mode 6: bit 6 of the first byte only.
    assert_eq!(block[0] & 0x7F, 0x40);
    // A gradient along one line: within 4/255 (seven-bit ends with
    // P-bits, sixteen steps).
    close(bc::BC7_UNORM, &block, &texels, 4.0 / 255.0);
    // One colour.
    let one = encode(BPTC, &[0x8040_C020; 16], 4, 4).unwrap();
    close(bc::BC7_UNORM, &one, &[0x8040_C020; 16], 1.0 / 255.0);
}

#[test]
fn srgb_formats_encode_the_srgb_values_of_linear_texels() {
    // Linear 55/255 (0.2157) is sRGB 0.5017: 565 red 15.55, green 31.6,
    // blue 15.55, so 16, 32, 16.
    let linear = 0xFF37_3737;
    let block = encode(SRGB_DXT1, &[linear; 16], 4, 4).unwrap();
    assert_eq!(&block[..2], (16u16 << 11 | 32 << 5 | 16).to_le_bytes());
}

#[test]
fn a_hash_counts_the_size_and_every_texel() {
    assert_ne!(texels_hash(2, 1, &[1, 2]), texels_hash(1, 2, &[1, 2]));
    assert_ne!(texels_hash(2, 1, &[1, 2]), texels_hash(2, 1, &[2, 1]));
    assert_eq!(texels_hash(2, 1, &[1, 2]), texels_hash(2, 1, &[1, 2]));
    // Any one texel of an odd number of them, the last one too.
    let texels = [7u32; 5];
    for i in 0..5 {
        for bit in [0, 31] {
            let mut other = texels;
            other[i] ^= 1 << bit;
            assert_ne!(texels_hash(5, 1, &texels), texels_hash(5, 1, &other), "texel {i}, bit {bit}");
        }
    }
}

#[test]
fn texels_decoded_in_parts_are_those_of_the_whole_image() {
    let formats = [DXT1, DXT1_RGBA, DXT3, DXT5, SRGB_DXT1, RGTC1, 0x8DBC, RGTC2, 0x8DBE, BPTC];
    // Small ones, cut blocks at the edges, layers, and one split over the
    // processors; the last with data that stops short.
    for (size, short) in [([1, 1, 1], 0), ([6, 5, 1], 0), ([9, 7, 3], 0), ([301, 261, 1], 0), ([10, 9, 1], 21)] {
        for internal in formats {
            let bytes = super::proxy::compressed_image_size(internal, size[0], size[1], size[2]).unwrap() as usize;
            let data = &odd_blocks(bytes / 8)[..bytes - if bytes > short { short } else { 0 }];
            let floats = super::textures::decode_compressed(internal, data, size[0], size[1], size[2]).unwrap();
            let want: Vec<u32> = floats.iter().map(|f| crate::win32::raster::pack_argb(*f)).collect();
            assert!(decode(internal, data, size).unwrap() == want, "{internal:#x} {size:?}");
        }
    }
    assert!(decode(0x1908, &[0; 16], [4, 4, 1]).is_none());
    assert!(decode(DXT5, &[], [8192, 8192, 1]).unwrap().is_empty());
}

// Through opengl32.

/// Blocks no encoder would make (they decode all the same), 8 bytes each.
fn odd_blocks(n: usize) -> Vec<u8> {
    (0..n * 8).map(|i| (i as u8).wrapping_mul(37).wrapping_add(11)).collect()
}

impl Gl {
    /// glCompressedTexImage2D of `data` at PIXELS: its error.
    fn compressed(&mut self, target: u32, level: u32, internal: u32, w: u32, h: u32, data: &[u8]) -> u32 {
        self.memory.write_bytes(PIXELS, data).unwrap();
        self.call("glCompressedTexImage2D", &[target, level, internal, w, h, 0, data.len() as u32, PIXELS].map(u64::from));
        self.error()
    }

    /// glGetCompressedTexImage into `out` (filled with 0xAB first when
    /// memory): its error and `n` bytes there.
    fn get_compressed(&mut self, target: u32, level: i32, out: u32, n: usize) -> (u32, Vec<u8>) {
        self.memory.write_bytes(OUT, &vec![0xAB; n + 8]).unwrap();
        self.call("glGetCompressedTexImage", &[u64::from(target), level as u32 as u64, u64::from(out)]);
        (self.error(), self.memory.read_bytes(OUT, n).unwrap())
    }

    fn level_parameter(&mut self, target: u32, level: u32, pname: u32) -> u32 {
        self.call("glGetTexLevelParameteriv", &[target, level, pname, OUT].map(u64::from));
        self.memory.read_u32(OUT).unwrap()
    }
}

#[test]
fn the_blocks_given_come_back_byte_for_byte() {
    let mut gl = Gl::new();
    // 8 x 8 of DXT1: four blocks, 32 bytes.
    let data = odd_blocks(4);
    assert_eq!(gl.compressed(GL_TEXTURE_2D, 0, DXT1, 8, 8, &data), 0);
    assert_eq!(gl.level_parameter(GL_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED), 1);
    assert_eq!(gl.level_parameter(GL_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED_IMAGE_SIZE), 32);
    let (error, got) = gl.get_compressed(GL_TEXTURE_2D, 0, OUT, 33);
    assert_eq!(error, 0);
    assert_eq!(&got[..32], data);
    assert_eq!(got[32], 0xAB, "nothing past the image");
    // A DXT5 mip level of 5 x 5: four blocks of 16.
    let level1: Vec<u8> = odd_blocks(8).into_iter().rev().collect();
    assert_eq!(gl.compressed(GL_TEXTURE_2D, 1, DXT5, 5, 5, &level1), 0);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 1, OUT, 64), (0, level1));
}

#[test]
fn a_compressed_sub_image_patches_its_blocks() {
    let mut gl = Gl::new();
    let data = odd_blocks(4);
    assert_eq!(gl.compressed(GL_TEXTURE_2D, 0, DXT1, 8, 8, &data), 0);
    // The block at (4, 0), the second of the first row.
    let block = [0x00, 0xF8, 0x1F, 0x00, 0x1B, 0x1B, 0x1B, 0x1B];
    gl.memory.write_bytes(PIXELS, &block).unwrap();
    gl.call("glCompressedTexSubImage2D", &[GL_TEXTURE_2D, 0, 4, 0, 4, 4, DXT1, 8, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    let mut want = data.clone();
    want[8..16].copy_from_slice(&block);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 0, OUT, 32), (0, want));
}

#[test]
fn a_sub_image_of_a_whole_empty_level_is_its_blocks() {
    // As PrusaSlicer gives its print bed's texture: each level made
    // without data, then all of it given.
    let mut gl = Gl::new();
    let blocks = odd_blocks(8);
    for (level, side) in [(0, 8), (1, 4)] {
        gl.call("glTexImage2D", &[GL_TEXTURE_2D, level, DXT5, side, side, 0, 0x1908, 0x1401, 0].map(u64::from));
        let bytes = (side * side) as usize;
        gl.memory.write_bytes(PIXELS, &blocks[..bytes]).unwrap();
        gl.call("glCompressedTexSubImage2D", &[GL_TEXTURE_2D, level, 0, 0, side, side, DXT5, bytes as u32, PIXELS].map(u64::from));
        assert_eq!(gl.error(), 0);
        assert_eq!(gl.get_compressed(GL_TEXTURE_2D, level as i32, OUT, bytes), (0, blocks[..bytes].to_vec()));
    }
}

#[test]
fn a_level_not_given_as_blocks_or_changed_since_is_encoded() {
    let mut gl = Gl::new();
    // glTexImage2D of red bytes into a DXT1 level.
    let red: Vec<u8> = [255, 0, 0, 255].repeat(16);
    gl.tex_image(DXT1, 4, 4, 0x1908, 0x1401, &red);
    assert_eq!(gl.level_parameter(GL_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED), 1);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 0, OUT, 8), (0, vec![0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0]));
    // Blocks given, then the level changed by glTexSubImage2D: its
    // texels are blue now, so the old blocks are not what it holds.
    let given = [0x00, 0xF8, 0x00, 0x00, 0, 0, 0, 0];
    assert_eq!(gl.compressed(GL_TEXTURE_2D, 0, DXT1, 4, 4, &given), 0);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 0, OUT, 8).1, given);
    let blue: Vec<u8> = [0, 0, 255, 255].repeat(16);
    gl.memory.write_bytes(PIXELS, &blue).unwrap();
    gl.call("glTexSubImage2D", &[GL_TEXTURE_2D, 0, 0, 0, 4, 4, 0x1908, 0x1401, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 0, OUT, 8), (0, vec![0x1F, 0x00, 0x1F, 0x00, 0, 0, 0, 0]));
}

#[test]
fn each_cube_map_face_reads_back_its_own_blocks() {
    let mut gl = Gl::new();
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_CUBE_MAP), 2]);
    let faces: Vec<Vec<u8>> = (0..6u8).map(|f| odd_blocks(1).iter().map(|b| b ^ (f * 0x11)).collect()).collect();
    for (f, data) in faces.iter().enumerate() {
        assert_eq!(gl.compressed(GL_TEXTURE_CUBE_MAP_POSITIVE_X + f as u32, 0, DXT1, 4, 4, data), 0);
    }
    for (f, data) in faces.iter().enumerate() {
        assert_eq!(gl.get_compressed(GL_TEXTURE_CUBE_MAP_POSITIVE_X + f as u32, 0, OUT, 8), (0, data.clone()), "face {f}");
    }
}

#[test]
fn into_a_pixel_pack_buffer_at_an_offset_that_must_fit() {
    let mut gl = Gl::new();
    let data = odd_blocks(1);
    assert_eq!(gl.compressed(GL_TEXTURE_2D, 0, DXT1, 4, 4, &data), 0);
    gl.call("glGenBuffers", &[1, u64::from(OUT)]);
    let name = gl.memory.read_u32(OUT).unwrap();
    gl.call("glBindBuffer", &[u64::from(GL_PIXEL_PACK_BUFFER), u64::from(name)]);
    gl.memory.write_bytes(PIXELS, &[0xCD; 16]).unwrap();
    gl.call("glBufferData", &[u64::from(GL_PIXEL_PACK_BUFFER), 16, u64::from(PIXELS), u64::from(GL_STREAM_READ)]);
    // Offset 3: no alignment rule for bytes.
    gl.call("glGetCompressedTexImage", &[u64::from(GL_TEXTURE_2D), 0, 3]);
    assert_eq!(gl.error(), 0);
    gl.call("glGetBufferSubData", &[u64::from(GL_PIXEL_PACK_BUFFER), 0, 16, u64::from(OUT)]);
    let mut want = vec![0xCD; 16];
    want[3..11].copy_from_slice(&data);
    assert_eq!(gl.memory.read_bytes(OUT, 16).unwrap(), want);
    // 9 + 8 passes 16: GL_INVALID_OPERATION, and the buffer stays.
    gl.call("glGetCompressedTexImage", &[u64::from(GL_TEXTURE_2D), 0, 9]);
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
    gl.call("glGetBufferSubData", &[u64::from(GL_PIXEL_PACK_BUFFER), 0, 16, u64::from(OUT)]);
    assert_eq!(gl.memory.read_bytes(OUT, 16).unwrap(), want);
}

#[test]
fn levels_that_are_not_compressed_and_bad_arguments_are_errors() {
    let mut gl = Gl::new();
    // No image yet, then an uncompressed one.
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 0, OUT, 4), (GL_INVALID_OPERATION, vec![0xAB; 4]));
    gl.tex_image(0x8058, 1, 1, 0x1908, 0x1401, &[1, 2, 3, 4]);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 0, OUT, 4), (GL_INVALID_OPERATION, vec![0xAB; 4]));
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, -1, OUT, 4).0, GL_INVALID_VALUE);
    assert_eq!(gl.get_compressed(0x1234, 0, OUT, 4).0, GL_INVALID_ENUM);
    // A compressed level 0, but no level 1.
    assert_eq!(gl.compressed(GL_TEXTURE_2D, 0, DXT1, 4, 4, &odd_blocks(1)), 0);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 1, OUT, 4).0, GL_INVALID_OPERATION);
}

// #344: the checks of compressed images and sub-images, 1D and 3D.

const GL_TEXTURE_1D: u32 = 0x0DE0;
const GL_TEXTURE_2D_ARRAY: u32 = 0x8C1A;

impl Gl {
    /// glCompressedTexSubImage2D of `data` at (x, y), `w` x `h` of
    /// `format`, `size` bytes said: its error.
    #[allow(clippy::too_many_arguments)]
    fn sub2d(&mut self, x: i32, y: i32, w: u32, h: u32, format: u32, size: u32, data: &[u8]) -> u32 {
        self.memory.write_bytes(PIXELS, data).unwrap();
        self.call("glCompressedTexSubImage2D", &[u64::from(GL_TEXTURE_2D), 0, x as u32 as u64, y as u32 as u64, w.into(), h.into(), format.into(), size.into(), PIXELS.into()]);
        self.error()
    }
}

#[test]
fn the_image_size_must_be_the_blocks_size() {
    let mut gl = Gl::new();
    // 8 x 8 DXT1 is 32 bytes: 31 and 33 are GL_INVALID_VALUE.
    gl.memory.write_bytes(PIXELS, &odd_blocks(5)).unwrap();
    for size in [31u32, 33] {
        gl.call("glCompressedTexImage2D", &[GL_TEXTURE_2D, 0, DXT1, 8, 8, 0, size, PIXELS].map(u64::from));
        assert_eq!(gl.error(), GL_INVALID_VALUE, "{size}");
    }
    assert_eq!(gl.level_parameter(GL_TEXTURE_2D, 0, GL_TEXTURE_COMPRESSED), 0, "nothing made");
    // A format OTW does not take.
    gl.call("glCompressedTexImage2D", &[GL_TEXTURE_2D, 0, 0x1908, 4, 4, 0, 16, PIXELS].map(u64::from));
    assert_eq!(gl.error(), GL_INVALID_ENUM);
}

#[test]
fn a_sub_image_must_start_on_a_block_and_end_on_one_or_at_the_edge() {
    let mut gl = Gl::new();
    // 10 x 6 of DXT1: 3 x 2 blocks.
    assert_eq!(gl.compressed(GL_TEXTURE_2D, 0, DXT1, 10, 6, &odd_blocks(6)), 0);
    let one: Vec<u8> = odd_blocks(1).iter().map(|b| !b).collect();
    assert_eq!(gl.sub2d(4, 0, 4, 4, DXT1, 8, &one), 0);
    assert_eq!(gl.sub2d(2, 0, 4, 4, DXT1, 8, &one), GL_INVALID_OPERATION, "x not on a block");
    assert_eq!(gl.sub2d(0, 1, 4, 4, DXT1, 8, &one), GL_INVALID_OPERATION, "y not on a block");
    assert_eq!(gl.sub2d(0, 0, 3, 4, DXT1, 8, &one), GL_INVALID_OPERATION, "ends inside a block");
    // 8 + 2 = 10 and 4 + 2 = 6 reach the edges: a partial block is fine.
    assert_eq!(gl.sub2d(8, 4, 2, 2, DXT1, 8, &one), 0);
    assert_eq!(gl.sub2d(8, 4, 4, 4, DXT1, 8, &one), GL_INVALID_VALUE, "passes the level");
    assert_eq!(gl.sub2d(-4, 0, 4, 4, DXT1, 8, &one), GL_INVALID_VALUE);
    assert_eq!(gl.sub2d(0, 0, 4, 4, DXT5, 16, &odd_blocks(2)), GL_INVALID_OPERATION, "another format");
    assert_eq!(gl.sub2d(0, 0, 4, 4, DXT1, 16, &odd_blocks(2)), GL_INVALID_VALUE, "the size");
    // The two that went in, in place: blocks 1 and 5.
    let mut want = odd_blocks(6);
    want[8..16].copy_from_slice(&one);
    want[40..48].copy_from_slice(&one);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D, 0, OUT, 48), (0, want));
    // No image at level 1.
    gl.call("glCompressedTexSubImage2D", &[GL_TEXTURE_2D, 1, 0, 0, 4, 4, DXT1, 8, PIXELS].map(u64::from));
    assert_eq!(gl.error(), GL_INVALID_OPERATION);
}

#[test]
fn compressed_sub_images_of_1d_textures_and_2d_arrays() {
    let mut gl = Gl::new();
    // 1D: 8 texels wide, two blocks; the second replaced.
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_1D), 3]);
    gl.memory.write_bytes(PIXELS, &odd_blocks(2)).unwrap();
    gl.call("glCompressedTexImage1D", &[GL_TEXTURE_1D, 0, DXT1, 8, 0, 16, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    let one: Vec<u8> = odd_blocks(1).iter().map(|b| !b).collect();
    gl.memory.write_bytes(PIXELS, &one).unwrap();
    gl.call("glCompressedTexSubImage1D", &[GL_TEXTURE_1D, 0, 4, 4, DXT1, 8, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    let mut want = odd_blocks(2);
    want[8..].copy_from_slice(&one);
    assert_eq!(gl.get_compressed(GL_TEXTURE_1D, 0, OUT, 16), (0, want));
    // A 2D array of three 4 x 4 layers; layers 1 and 2 replaced at once.
    gl.call("glBindTexture", &[u64::from(GL_TEXTURE_2D_ARRAY), 4]);
    gl.memory.write_bytes(PIXELS, &odd_blocks(3)).unwrap();
    gl.call("glCompressedTexImage3D", &[GL_TEXTURE_2D_ARRAY, 0, DXT1, 4, 4, 3, 0, 24, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    let two: Vec<u8> = odd_blocks(2).iter().map(|b| b ^ 0x5A).collect();
    gl.memory.write_bytes(PIXELS, &two).unwrap();
    gl.call("glCompressedTexSubImage3D", &[GL_TEXTURE_2D_ARRAY, 0, 0, 0, 1, 4, 4, 2, DXT1, 16, PIXELS].map(u64::from));
    assert_eq!(gl.error(), 0);
    let mut want = odd_blocks(3);
    want[8..].copy_from_slice(&two);
    assert_eq!(gl.get_compressed(GL_TEXTURE_2D_ARRAY, 0, OUT, 24), (0, want));
    // Past the last layer.
    gl.call("glCompressedTexSubImage3D", &[GL_TEXTURE_2D_ARRAY, 0, 0, 0, 2, 4, 4, 2, DXT1, 16, PIXELS].map(u64::from));
    assert_eq!(gl.error(), GL_INVALID_VALUE);
}
