//! Pixel data in client memory both ways (OpenGL 2.1 sections 3.6.4 and
//! 4.3.2, #286): what a format and type mean (tables 3.5, 3.6 and 3.8,
//! the packed types' bitfields of tables 3.9-3.11), where each group lies
//! under the pixel storage modes (GL_PACK_ALIGNMENT, ROW_LENGTH,
//! SKIP_ROWS, SKIP_PIXELS, IMAGE_HEIGHT, SKIP_IMAGES, SWAP_BYTES and
//! LSB_FIRST), and the conversion of components to and from each type.
//!
//! glReadPixels and glGetTexImage pack through here; the unpack side
//! (glTexImage, glDrawPixels) reads its packed types with the same
//! bitfield table, so a group written by one is read back by the other.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::{GL_INVALID_ENUM, GL_INVALID_OPERATION};

pub const GL_COLOR_INDEX: u32 = 0x1900;
pub const GL_STENCIL_INDEX: u32 = 0x1901;
pub const GL_DEPTH_COMPONENT: u32 = 0x1902;
pub const GL_RED: u32 = 0x1903;
pub const GL_GREEN: u32 = 0x1904;
pub const GL_BLUE: u32 = 0x1905;
pub const GL_ALPHA: u32 = 0x1906;
pub const GL_RGB: u32 = 0x1907;
pub const GL_RGBA: u32 = 0x1908;
pub const GL_LUMINANCE: u32 = 0x1909;
pub const GL_LUMINANCE_ALPHA: u32 = 0x190A;
pub const GL_BGR: u32 = 0x80E0;
pub const GL_BGRA: u32 = 0x80E1;
pub const GL_RG: u32 = 0x8227;

pub const GL_BYTE: u32 = 0x1400;
pub const GL_UNSIGNED_BYTE: u32 = 0x1401;
pub const GL_SHORT: u32 = 0x1402;
pub const GL_UNSIGNED_SHORT: u32 = 0x1403;
pub const GL_INT: u32 = 0x1404;
pub const GL_UNSIGNED_INT: u32 = 0x1405;
pub const GL_FLOAT: u32 = 0x1406;
pub const GL_HALF_FLOAT: u32 = 0x140B;
pub const GL_BITMAP: u32 = 0x1A00;
pub const GL_UNSIGNED_BYTE_3_3_2: u32 = 0x8032;
pub const GL_UNSIGNED_SHORT_4_4_4_4: u32 = 0x8033;
pub const GL_UNSIGNED_SHORT_5_5_5_1: u32 = 0x8034;
pub const GL_UNSIGNED_INT_8_8_8_8: u32 = 0x8035;
pub const GL_UNSIGNED_INT_10_10_10_2: u32 = 0x8036;
pub const GL_UNSIGNED_BYTE_2_3_3_REV: u32 = 0x8362;
pub const GL_UNSIGNED_SHORT_5_6_5: u32 = 0x8363;
pub const GL_UNSIGNED_SHORT_5_6_5_REV: u32 = 0x8364;
pub const GL_UNSIGNED_SHORT_4_4_4_4_REV: u32 = 0x8365;
pub const GL_UNSIGNED_SHORT_1_5_5_5_REV: u32 = 0x8366;
pub const GL_UNSIGNED_INT_8_8_8_8_REV: u32 = 0x8367;
pub const GL_UNSIGNED_INT_2_10_10_10_REV: u32 = 0x8368;

/// glPixelStore's names of the pack modes (table 4.5).
pub const GL_PACK_SWAP_BYTES: u32 = 0x0D00;
pub const GL_PACK_LSB_FIRST: u32 = 0x0D01;
pub const GL_PACK_ROW_LENGTH: u32 = 0x0D02;
pub const GL_PACK_SKIP_ROWS: u32 = 0x0D03;
pub const GL_PACK_SKIP_PIXELS: u32 = 0x0D04;
pub const GL_PACK_ALIGNMENT: u32 = 0x0D05;
pub const GL_PACK_SKIP_IMAGES: u32 = 0x806B;
pub const GL_PACK_IMAGE_HEIGHT: u32 = 0x806C;

/// The unpack modes' names (table 3.1), each the mirror of a pack one.
pub const GL_UNPACK_SWAP_BYTES: u32 = 0x0CF0;
pub const GL_UNPACK_LSB_FIRST: u32 = 0x0CF1;
pub const GL_UNPACK_ROW_LENGTH: u32 = 0x0CF2;
pub const GL_UNPACK_SKIP_ROWS: u32 = 0x0CF3;
pub const GL_UNPACK_SKIP_PIXELS: u32 = 0x0CF4;
pub const GL_UNPACK_ALIGNMENT: u32 = 0x0CF5;
pub const GL_UNPACK_SKIP_IMAGES: u32 = 0x806D;
pub const GL_UNPACK_IMAGE_HEIGHT: u32 = 0x806E;

/// glPixelStore's `pname` as (whether it names an unpack mode, the pack
/// mode of the same meaning); None: not a pixel storage mode.
pub fn store_mode(pname: u32) -> Option<(bool, u32)> {
    Some(match pname {
        0x0D00..=0x0D05 | GL_PACK_SKIP_IMAGES | GL_PACK_IMAGE_HEIGHT => (false, pname),
        0x0CF0..=0x0CF5 => (true, pname + 0x10),
        GL_UNPACK_SKIP_IMAGES | GL_UNPACK_IMAGE_HEIGHT => (true, pname - 2),
        _ => return None,
    })
}

pub const GL_DEPTH_STENCIL: u32 = 0x84F9;
pub const GL_UNSIGNED_INT_24_8: u32 = 0x84FA;
pub const GL_FLOAT_32_UNSIGNED_INT_24_8_REV: u32 = 0x8DAD;

/// One direction's pixel storage modes (table 3.1 for unpacking, 4.5
/// for packing: the same eight modes each side).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelStore {
    pub swap_bytes: bool,
    pub lsb_first: bool,
    pub row_length: u32,
    pub skip_rows: u32,
    pub skip_pixels: u32,
    pub alignment: u32,
    pub image_height: u32,
    pub skip_images: u32,
}

impl Default for PixelStore {
    fn default() -> Self {
        PixelStore { swap_bytes: false, lsb_first: false, row_length: 0, skip_rows: 0, skip_pixels: 0, alignment: 4, image_height: 0, skip_images: 0 }
    }
}

impl PixelStore {
    /// glPixelStore of a mode by its pack name (`store_mode` gives it
    /// for an unpack one): Ok(false) when `pname` is not one,
    /// Err with the error a bad value raises (section 4.3.1: negative
    /// sizes, an alignment other than 1, 2, 4 or 8).
    pub fn set_pack(&mut self, pname: u32, value: f64) -> Result<bool, u32> {
        let count = || if value < 0.0 { Err(super::context::GL_INVALID_VALUE) } else { Ok(value.round() as u32) };
        match pname {
            GL_PACK_SWAP_BYTES => self.swap_bytes = value != 0.0,
            GL_PACK_LSB_FIRST => self.lsb_first = value != 0.0,
            GL_PACK_ROW_LENGTH => self.row_length = count()?,
            GL_PACK_SKIP_ROWS => self.skip_rows = count()?,
            GL_PACK_SKIP_PIXELS => self.skip_pixels = count()?,
            GL_PACK_IMAGE_HEIGHT => self.image_height = count()?,
            GL_PACK_SKIP_IMAGES => self.skip_images = count()?,
            GL_PACK_ALIGNMENT => {
                let a = count()?;
                if !matches!(a, 1 | 2 | 4 | 8) {
                    return Err(super::context::GL_INVALID_VALUE);
                }
                self.alignment = a;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// glGet of a mode by its pack name.
    pub fn get_pack(&self, pname: u32) -> Option<f64> {
        Some(match pname {
            GL_PACK_SWAP_BYTES => f64::from(u8::from(self.swap_bytes)),
            GL_PACK_LSB_FIRST => f64::from(u8::from(self.lsb_first)),
            GL_PACK_ROW_LENGTH => f64::from(self.row_length),
            GL_PACK_SKIP_ROWS => f64::from(self.skip_rows),
            GL_PACK_SKIP_PIXELS => f64::from(self.skip_pixels),
            GL_PACK_ALIGNMENT => f64::from(self.alignment),
            GL_PACK_IMAGE_HEIGHT => f64::from(self.image_height),
            GL_PACK_SKIP_IMAGES => f64::from(self.skip_images),
            _ => return None,
        })
    }
}

/// The integer formats (GL_RED_INTEGER...) as their plain ones, and
/// whether `format` was one.
pub fn plain(format: u32) -> (u32, bool) {
    let p = super::textures::plain_format(format);
    (p, p != format)
}

/// Elements in a group of `format` (table 3.6); None: not a format.
pub fn components(format: u32) -> Option<u32> {
    Some(match plain(format).0 {
        GL_RGB | GL_BGR => 3,
        GL_RGBA | GL_BGRA => 4,
        GL_LUMINANCE_ALPHA | GL_RG | GL_DEPTH_STENCIL => 2,
        GL_COLOR_INDEX | GL_STENCIL_INDEX | GL_DEPTH_COMPONENT | GL_RED | GL_GREEN | GL_BLUE | GL_ALPHA | GL_LUMINANCE => 1,
        _ => return None,
    })
}

/// A packed type's bitfields (tables 3.9-3.11): its size in bytes and
/// each component's width, first component first; `rev` packs the first
/// component in the least significant bits, else in the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packed {
    pub bytes: u32,
    pub bits: &'static [u32],
    pub rev: bool,
}

impl Packed {
    /// Component `i`'s shift and mask.
    pub fn field(&self, i: usize) -> (u32, u32) {
        let total = self.bytes * 8;
        let bits = self.bits[i];
        let before: u32 = self.bits[..i].iter().sum();
        let shift = if self.rev { before } else { total - before - bits };
        (shift, (1u32 << bits) - 1)
    }

    /// The components of `value`, normalized to [0, 1] (the unpack
    /// conversion, section 3.6.4: c / (2^N - 1)).
    pub fn unpack(&self, value: u32) -> [f32; 4] {
        let mut out = [0.0; 4];
        for (i, slot) in out.iter_mut().enumerate().take(self.bits.len()) {
            let (shift, mask) = self.field(i);
            *slot = ((value >> shift) & mask) as f32 / mask as f32;
        }
        out
    }

    /// `c` packed (table 4.7: each field round((2^N - 1) f), f clamped
    /// to [0, 1]).
    pub fn pack(&self, c: &[f32]) -> u32 {
        let mut value = 0;
        for i in 0..self.bits.len() {
            let (shift, mask) = self.field(i);
            let f = c.get(i).copied().unwrap_or(0.0);
            let f = if f.is_nan() { 0.0 } else { f.clamp(0.0, 1.0) };
            value |= ((f64::from(f) * f64::from(mask)).round() as u32 & mask) << shift;
        }
        value
    }
}

/// The packed type `kind`, if it is one.
pub fn packed(kind: u32) -> Option<Packed> {
    let (bytes, bits, rev): (u32, &'static [u32], bool) = match kind {
        GL_UNSIGNED_BYTE_3_3_2 => (1, &[3, 3, 2], false),
        GL_UNSIGNED_BYTE_2_3_3_REV => (1, &[3, 3, 2], true),
        GL_UNSIGNED_SHORT_5_6_5 => (2, &[5, 6, 5], false),
        GL_UNSIGNED_SHORT_5_6_5_REV => (2, &[5, 6, 5], true),
        GL_UNSIGNED_SHORT_4_4_4_4 => (2, &[4, 4, 4, 4], false),
        GL_UNSIGNED_SHORT_4_4_4_4_REV => (2, &[4, 4, 4, 4], true),
        GL_UNSIGNED_SHORT_5_5_5_1 => (2, &[5, 5, 5, 1], false),
        GL_UNSIGNED_SHORT_1_5_5_5_REV => (2, &[5, 5, 5, 1], true),
        GL_UNSIGNED_INT_8_8_8_8 => (4, &[8, 8, 8, 8], false),
        GL_UNSIGNED_INT_8_8_8_8_REV => (4, &[8, 8, 8, 8], true),
        GL_UNSIGNED_INT_10_10_10_2 => (4, &[10, 10, 10, 2], false),
        GL_UNSIGNED_INT_2_10_10_10_REV => (4, &[10, 10, 10, 2], true),
        _ => return None,
    };
    Some(Packed { bytes, bits, rev })
}

/// Bytes of one element of a non-packed type (table 3.5); None: not a
/// type (GL_BITMAP is bits, 0 here).
pub fn element_size(kind: u32) -> Option<u32> {
    Some(match kind {
        GL_BYTE | GL_UNSIGNED_BYTE => 1,
        GL_SHORT | GL_UNSIGNED_SHORT | GL_HALF_FLOAT => 2,
        GL_INT | GL_UNSIGNED_INT | GL_FLOAT => 4,
        GL_BITMAP => 0,
        // A group in one element (GL 3.0 table 3.5): the 32-bit word,
        // or the float and the word after it.
        GL_UNSIGNED_INT_24_8 => 4,
        GL_FLOAT_32_UNSIGNED_INT_24_8_REV => 8,
        _ => return packed(kind).map(|p| p.bytes),
    })
}

/// Whether `format` and `kind` go together (section 3.6.4): GL_INVALID_ENUM
/// for a name that is neither or GL_BITMAP with a format that is not an
/// index; GL_INVALID_OPERATION for a packed type whose components are not
/// the format's (table 3.8).
pub fn check(format: u32, kind: u32) -> Result<(), u32> {
    let n = components(format).ok_or(GL_INVALID_ENUM)?;
    element_size(kind).ok_or(GL_INVALID_ENUM)?;
    let (plain, _) = plain(format);
    if kind == GL_BITMAP && !matches!(plain, GL_COLOR_INDEX | GL_STENCIL_INDEX) {
        return Err(GL_INVALID_ENUM);
    }
    // GL 3.0 section 3.7.4 (EXT_packed_depth_stencil): GL_DEPTH_STENCIL
    // takes only its two types (else GL_INVALID_ENUM, as Mesa), and
    // they only it (a packed type of other components).
    let depth_stencil_type = matches!(kind, GL_UNSIGNED_INT_24_8 | GL_FLOAT_32_UNSIGNED_INT_24_8_REV);
    if plain == GL_DEPTH_STENCIL {
        return if depth_stencil_type { Ok(()) } else { Err(GL_INVALID_ENUM) };
    }
    if depth_stencil_type {
        return Err(GL_INVALID_OPERATION);
    }
    if let Some(p) = packed(kind) {
        let fits = match p.bits.len() {
            3 => plain == GL_RGB,
            _ => matches!(plain, GL_RGBA | GL_BGRA),
        };
        if !fits || p.bits.len() as u32 != n {
            return Err(GL_INVALID_OPERATION);
        }
    }
    Ok(())
}

/// Whether `kind` is one of GL_DEPTH_STENCIL's two types.
pub fn is_depth_stencil_type(kind: u32) -> bool {
    matches!(kind, GL_UNSIGNED_INT_24_8 | GL_FLOAT_32_UNSIGNED_INT_24_8_REV)
}

/// The bytes GL_*_SWAP_BYTES reverses together (table 3.7): a packed
/// type's whole element, the float and the word of
/// GL_FLOAT_32_UNSIGNED_INT_24_8_REV each, else the type's element (1:
/// bytes and bitmaps, nothing to swap).
pub fn swap_unit(kind: u32) -> usize {
    match kind {
        GL_FLOAT_32_UNSIGNED_INT_24_8_REV => 4,
        _ => element_size(kind).unwrap_or(1).max(1) as usize,
    }
}

/// `bytes`, a block's span from its pointer, with each element's bytes
/// reversed. Every element starts a whole number of elements from the
/// pointer (rows are a group's multiple or padded to an alignment of at
/// least the element; the skips count groups, rows and images), so the
/// span is swapped unit by unit from its start.
pub fn swap_elements(bytes: &mut [u8], kind: u32) {
    let unit = swap_unit(kind);
    if unit > 1 {
        for chunk in bytes.chunks_exact_mut(unit) {
            chunk.reverse();
        }
    }
}

/// A GL_DEPTH_STENCIL group of `kind` (GL 3.0 table 3.11 and section
/// 4.3.2): GL_UNSIGNED_INT_24_8 depth in the high 24 bits and stencil in
/// the low 8; GL_FLOAT_32_UNSIGNED_INT_24_8_REV a float depth, then a
/// word whose low 8 bits are the stencil (the other 24 zero, as Mesa
/// writes them). Depth is clamped to [0, 1].
pub fn depth_stencil_bytes(kind: u32, depth: f32, stencil: i64) -> Vec<u8> {
    let d = if depth.is_nan() { 0.0 } else { depth.clamp(0.0, 1.0) };
    let s = (stencil & 0xFF) as u32;
    if kind == GL_FLOAT_32_UNSIGNED_INT_24_8_REV {
        let mut out = d.to_le_bytes().to_vec();
        out.extend_from_slice(&s.to_le_bytes());
        return out;
    }
    let depth = (f64::from(d) * f64::from(0xFF_FFFFu32)).round() as u32;
    ((depth << 8) | s).to_le_bytes().to_vec()
}

/// A GL_DEPTH_STENCIL group read back: depth (24 bits over 2^24 - 1, or
/// the float as it is) and stencil.
pub fn depth_stencil_of(kind: u32, bytes: &[u8]) -> (f32, u8) {
    let word = |at: usize| u32::from_le_bytes(core::array::from_fn(|i| bytes.get(at + i).copied().unwrap_or(0)));
    if kind == GL_FLOAT_32_UNSIGNED_INT_24_8_REV {
        return (f32::from_bits(word(0)), word(4) as u8);
    }
    let w = word(0);
    (((f64::from(w >> 8)) / f64::from(0xFF_FFFFu32)) as f32, w as u8)
}

/// Where groups lie: bytes a group takes, from one row to the next,
/// from one image to the next, and the first group's offset from the
/// pointer (the skips). For GL_BITMAP, groups and the first's offset are
/// in bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub group: u32,
    pub row: u32,
    pub image: u32,
    pub start: u64,
    pub bitmap: bool,
}

/// The layout of a `width` x `height` x `depth` block of `format` and
/// `kind` under `store` (section 3.6.4, equations 3.12-3.13, and for 3D
/// images section 3.8.1): rows of GL_PACK_ROW_LENGTH groups (else
/// `width`) padded to the alignment, images of GL_PACK_IMAGE_HEIGHT rows
/// (else `height`); the image modes only when `three_d`.
pub fn layout(store: &PixelStore, size: [u32; 3], format: u32, kind: u32, three_d: bool) -> Layout {
    let [width, height, _] = size;
    let n = components(format).unwrap_or(1);
    let groups = if store.row_length > 0 { store.row_length } else { width };
    let alignment = u64::from(store.alignment.max(1));
    if kind == GL_BITMAP {
        let row = u64::from(groups).div_ceil(8).div_ceil(alignment) * alignment;
        let rows = if three_d && store.image_height > 0 { store.image_height } else { height };
        let start_bits = u64::from(store.skip_pixels) + 8 * (u64::from(store.skip_rows) * row + if three_d { u64::from(store.skip_images) * row * u64::from(rows) } else { 0 });
        return Layout { group: 1, row: row as u32, image: (row * u64::from(rows)) as u32, start: start_bits, bitmap: true };
    }
    let group = match packed(kind) {
        Some(p) => p.bytes,
        None if is_depth_stencil_type(kind) => element_size(kind).unwrap_or(4),
        None => element_size(kind).unwrap_or(1) * n,
    };
    // Equation 3.13 with s and a powers of two: the row's bytes rounded
    // up to the alignment.
    let row = (u64::from(group) * u64::from(groups)).div_ceil(alignment) * alignment;
    let rows = if three_d && store.image_height > 0 { store.image_height } else { height };
    let image = row * u64::from(rows);
    let mut start = u64::from(store.skip_pixels) * u64::from(group) + u64::from(store.skip_rows) * row;
    if three_d {
        start += u64::from(store.skip_images) * image;
    }
    Layout { group, row: row as u32, image: image as u32, start, bitmap: false }
}

impl Layout {
    /// Bytes from the pointer to the end of the last group of a
    /// `width` x `height` x `depth` block.
    pub fn span(&self, size: [u32; 3]) -> usize {
        let [w, h, d] = size;
        if w == 0 || h == 0 || d == 0 {
            return 0;
        }
        let last_row = u64::from(d - 1) * u64::from(self.image) + u64::from(h - 1) * u64::from(self.row);
        let end = if self.bitmap { (self.start + u64::from(w)).div_ceil(8) + last_row } else { self.start + last_row + u64::from(w) * u64::from(self.group) };
        end as usize
    }

    /// Byte offset of group (x, y, z) (bit offset for GL_BITMAP).
    pub fn offset(&self, x: u32, y: u32, z: u32) -> u64 {
        let rows = u64::from(z) * u64::from(self.image) + u64::from(y) * u64::from(self.row);
        if self.bitmap {
            self.start + 8 * rows + u64::from(x)
        } else {
            self.start + rows + u64::from(x) * u64::from(self.group)
        }
    }
}

/// An f32 as a half float (round to nearest even).
pub fn to_half(f: f32) -> u16 {
    let bits = f.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xFF) as i32;
    let mantissa = bits & 0x7F_FFFF;
    if exponent == 0xFF {
        return sign | 0x7C00 | if mantissa != 0 { 0x200 } else { 0 };
    }
    let e = exponent - 127 + 15;
    if e >= 31 {
        return sign | 0x7C00;
    }
    if e <= 0 {
        // A subnormal half (or zero): the mantissa with its leading one,
        // shifted down and rounded.
        if e < -10 {
            return sign;
        }
        let m = mantissa | 0x80_0000;
        let shift = (14 - e) as u32;
        let half = 1u32 << (shift - 1);
        let rest = m & ((1 << shift) - 1);
        let mut v = m >> shift;
        if rest > half || (rest == half && v & 1 == 1) {
            v += 1;
        }
        return sign | v as u16;
    }
    let mut v = ((e as u32) << 10) | (mantissa >> 13);
    let rest = mantissa & 0x1FFF;
    if rest > 0x1000 || (rest == 0x1000 && v & 1 == 1) {
        v += 1;
    }
    sign | v as u16
}

/// A component value to pack: a normalized one (colours, depth) or an
/// integer format's integer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Norm(f32),
    Int(i64),
}

/// One element of non-packed `kind` (table 4.7). Normalized values are
/// clamped to [0, 1] when `clamp` (else to the type's range), unsigned
/// types take round((2^b - 1) f) and signed ones round((2^(b-1) - 1) f),
/// the inverse of how OTW unpacks them; integers are clamped to the type.
pub fn element(kind: u32, v: Value, clamp: bool) -> Vec<u8> {
    let float = matches!(kind, GL_FLOAT | GL_HALF_FLOAT);
    let f = match v {
        Value::Norm(f) if f.is_nan() && !float => 0.0,
        Value::Norm(f) if clamp => f.clamp(0.0, 1.0),
        Value::Norm(f) => f,
        Value::Int(i) => i as f32,
    };
    let int = |max: f64, min: f64| -> i64 {
        match v {
            Value::Int(i) => (i as f64).clamp(min, max) as i64,
            Value::Norm(_) => {
                let scale = max;
                let lo = if min < 0.0 { -1.0 } else { 0.0 };
                (f64::from(f).clamp(lo, 1.0) * scale).round() as i64
            }
        }
    };
    match kind {
        GL_UNSIGNED_BYTE => vec![int(255.0, 0.0) as u8],
        GL_BYTE => vec![int(127.0, -128.0) as i8 as u8],
        GL_UNSIGNED_SHORT => (int(65535.0, 0.0) as u16).to_le_bytes().to_vec(),
        GL_SHORT => (int(32767.0, -32768.0) as i16).to_le_bytes().to_vec(),
        GL_UNSIGNED_INT => (int(4_294_967_295.0, 0.0) as u32).to_le_bytes().to_vec(),
        GL_INT => (int(2_147_483_647.0, -2_147_483_648.0) as i32).to_le_bytes().to_vec(),
        GL_HALF_FLOAT => to_half(f).to_le_bytes().to_vec(),
        _ => f.to_le_bytes().to_vec(),
    }
}

/// `bytes` of an element as SWAP_BYTES leaves them (table 3.7: each 2-
/// or 4-byte element's bytes reversed).
pub fn swapped(mut bytes: Vec<u8>, swap: bool) -> Vec<u8> {
    if swap {
        bytes.reverse();
    }
    bytes
}

/// A group's elements in `format`'s order from R, G, B, A (section
/// 4.3.2; table 3.6's element order). `luminance_sum`: glReadPixels'
/// "Conversion to L", L = R + G + B; glGetTexImage reads L as R (its
/// table 6.1 already put a luminance texture's L in R, G and B zero).
pub fn select(format: u32, rgba: [f32; 4], luminance_sum: bool) -> ([f32; 4], usize) {
    let [r, g, b, a] = rgba;
    let l = if luminance_sum { r + g + b } else { r };
    match plain(format).0 {
        GL_RGB => ([r, g, b, 0.0], 3),
        GL_BGR => ([b, g, r, 0.0], 3),
        GL_RGBA => ([r, g, b, a], 4),
        GL_BGRA => ([b, g, r, a], 4),
        GL_RG => ([r, g, 0.0, 0.0], 2),
        GL_LUMINANCE_ALPHA => ([l, a, 0.0, 0.0], 2),
        GL_LUMINANCE => ([l, 0.0, 0.0, 0.0], 1),
        GL_GREEN => ([g, 0.0, 0.0, 0.0], 1),
        GL_BLUE => ([b, 0.0, 0.0, 0.0], 1),
        GL_ALPHA => ([a, 0.0, 0.0, 0.0], 1),
        _ => ([r, 0.0, 0.0, 0.0], 1), // GL_RED, GL_DEPTH_COMPONENT
    }
}

/// Where packing writes: the block's groups, in order (x fastest, then
/// rows, then images).
pub struct Pack<'a> {
    pub store: &'a PixelStore,
    pub size: [u32; 3],
    pub format: u32,
    pub kind: u32,
    pub three_d: bool,
}

impl Pack<'_> {
    pub fn layout(&self) -> Layout {
        layout(self.store, self.size, self.format, self.kind, self.three_d)
    }

    /// Bytes from the pointer the block reaches.
    pub fn span(&self) -> usize {
        self.layout().span(self.size)
    }

    /// Pack `groups` (each a group's values, already in `format`'s
    /// order) into `out`, the memory from the pointer on (`span` bytes;
    /// what lies between groups is left as it is).
    pub fn colors(&self, out: &mut [u8], groups: impl Iterator<Item = [Value; 4]>, clamp: bool) {
        let layout = self.layout();
        let n = components(self.format).unwrap_or(1) as usize;
        let packed = packed(self.kind);
        let size = element_size(self.kind).unwrap_or(1) as usize;
        for ((x, y, z), group) in self.positions().zip(groups) {
            let at = layout.offset(x, y, z) as usize;
            if let Some(p) = packed {
                let norm = group.map(|v| match v {
                    Value::Norm(f) => f,
                    Value::Int(i) => i as f32,
                });
                let value = p.pack(&norm[..n]);
                let bytes = swapped(value.to_le_bytes()[..p.bytes as usize].to_vec(), self.store.swap_bytes);
                put(out, at, &bytes);
                continue;
            }
            for (i, v) in group.iter().take(n).enumerate() {
                let bytes = swapped(element(self.kind, *v, clamp), self.store.swap_bytes);
                put(out, at + i * size, &bytes);
            }
        }
    }

    /// Pack indices (stencil, colour index): masked to the type (table
    /// 4.6), GL_FLOAT as floats, GL_BITMAP a bit each (the most
    /// significant first unless GL_PACK_LSB_FIRST).
    pub fn indices(&self, out: &mut [u8], values: impl Iterator<Item = i64>) {
        let layout = self.layout();
        for ((x, y, z), v) in self.positions().zip(values) {
            let at = layout.offset(x, y, z);
            if self.kind == GL_BITMAP {
                let (byte, bit) = ((at / 8) as usize, (at % 8) as u32);
                let mask = if self.store.lsb_first { 1u8 << bit } else { 0x80 >> bit };
                if let Some(b) = out.get_mut(byte) {
                    *b = if v & 1 != 0 { *b | mask } else { *b & !mask };
                }
                continue;
            }
            let bytes = match self.kind {
                GL_FLOAT => (v as f32).to_le_bytes().to_vec(),
                GL_HALF_FLOAT => to_half(v as f32).to_le_bytes().to_vec(),
                GL_BYTE => vec![(v & 0x7F) as u8],
                GL_SHORT => ((v & 0x7FFF) as u16).to_le_bytes().to_vec(),
                GL_UNSIGNED_SHORT => (v as u16).to_le_bytes().to_vec(),
                GL_INT => ((v & 0x7FFF_FFFF) as u32).to_le_bytes().to_vec(),
                GL_UNSIGNED_INT => (v as u32).to_le_bytes().to_vec(),
                _ => vec![v as u8],
            };
            put(out, at as usize, &swapped(bytes, self.store.swap_bytes));
        }
    }

    /// Pack GL_DEPTH_STENCIL groups (depth, stencil) as `kind` says.
    pub fn depth_stencil(&self, out: &mut [u8], values: impl Iterator<Item = (f32, i64)>) {
        let layout = self.layout();
        for ((x, y, z), (d, s)) in positions(self.size).zip(values) {
            let mut bytes = depth_stencil_bytes(self.kind, d, s);
            if self.store.swap_bytes {
                swap_elements(&mut bytes, self.kind);
            }
            put(out, layout.offset(x, y, z) as usize, &bytes);
        }
    }

    fn positions(&self) -> impl Iterator<Item = (u32, u32, u32)> {
        positions(self.size)
    }
}

/// A block's groups in order: x fastest, then rows, then images.
pub fn positions(size: [u32; 3]) -> impl Iterator<Item = (u32, u32, u32)> {
    let [w, h, d] = size;
    (0..d).flat_map(move |z| (0..h).flat_map(move |y| (0..w).map(move |x| (x, y, z))))
}

/// Where unpacking reads (section 3.6.4): the mirror of [`Pack`], under
/// the GL_UNPACK_* modes. The span from the pointer is read first
/// ([`Unpack::span`]) and, with GL_UNPACK_SWAP_BYTES, swapped
/// ([`Unpack::prepare`]); then each group is at [`Layout::offset`].
pub struct Unpack<'a> {
    pub store: &'a PixelStore,
    pub size: [u32; 3],
    pub format: u32,
    pub kind: u32,
    pub three_d: bool,
}

impl Unpack<'_> {
    pub fn layout(&self) -> Layout {
        layout(self.store, self.size, self.format, self.kind, self.three_d)
    }

    /// Bytes from the pointer the block reaches.
    pub fn span(&self) -> usize {
        self.layout().span(self.size)
    }

    /// The span as read, its elements' bytes in the machine's order
    /// (GL_UNPACK_SWAP_BYTES, table 3.7; bitmaps and bytes have none).
    pub fn prepare(&self, bytes: &mut [u8]) {
        if self.store.swap_bytes && self.kind != GL_BITMAP {
            swap_elements(bytes, self.kind);
        }
    }

    /// Indices (colour, stencil) of the block in order: each type's
    /// value as it is (section 3.6.4; floats truncated, as OTW's index
    /// path takes them), GL_BITMAP a bit each, the most significant
    /// first unless GL_UNPACK_LSB_FIRST.
    pub fn indices(&self, bytes: &[u8]) -> Vec<i64> {
        let layout = self.layout();
        let b = |at: usize| bytes.get(at).copied().unwrap_or(0);
        positions(self.size)
            .map(|(x, y, z)| {
                let at = layout.offset(x, y, z);
                if self.kind == GL_BITMAP {
                    let (byte, bit) = ((at / 8) as usize, (at % 8) as u32);
                    let mask = if self.store.lsb_first { 1u8 << bit } else { 0x80 >> bit };
                    return i64::from(b(byte) & mask != 0);
                }
                let at = at as usize;
                let word = || u32::from_le_bytes([b(at), b(at + 1), b(at + 2), b(at + 3)]);
                match self.kind {
                    GL_BYTE => i64::from(b(at) as i8),
                    GL_SHORT => i64::from(i16::from_le_bytes([b(at), b(at + 1)])),
                    GL_UNSIGNED_SHORT => i64::from(u16::from_le_bytes([b(at), b(at + 1)])),
                    GL_INT => i64::from(word() as i32),
                    GL_UNSIGNED_INT => i64::from(word()),
                    GL_FLOAT => f32::from_bits(word()) as i64,
                    GL_HALF_FLOAT => super::objects::half(u16::from_le_bytes([b(at), b(at + 1)])) as i64,
                    _ => i64::from(b(at)),
                }
            })
            .collect()
    }

    /// A GL_BITMAP block as tight rows (`width` bits rounded up to bytes,
    /// the leftmost pixel the most significant bit): what glBitmap and
    /// glPolygonStipple keep.
    pub fn bitmap_rows(&self, bytes: &[u8]) -> Vec<u8> {
        let [w, h, _] = self.size;
        let stride = w.div_ceil(8) as usize;
        let mut out = vec![0u8; stride * h as usize];
        for (i, bit) in self.indices(bytes).into_iter().enumerate() {
            let (x, y) = (i % w as usize, i / w as usize);
            if bit != 0 {
                out[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
        out
    }

    /// GL_DEPTH_STENCIL groups of the block in order.
    pub fn depth_stencil(&self, bytes: &[u8]) -> Vec<(f32, u8)> {
        let layout = self.layout();
        let size = element_size(self.kind).unwrap_or(4) as usize;
        positions(self.size)
            .map(|(x, y, z)| {
                let at = layout.offset(x, y, z) as usize;
                depth_stencil_of(self.kind, bytes.get(at..at + size).unwrap_or(&[]))
            })
            .collect()
    }
}

/// Whether internal format `internal` is a depth one.
pub fn is_depth(internal: u32) -> bool {
    super::proxy::component_sizes(internal)[6] > 0
}

/// A texel of internal format `internal` as glGetTexImage assigns it to
/// R, G, B and A (table 6.1): luminance and intensity in R with G and B
/// zero, what the format lacks zero (colours) or one (alpha). `one` is
/// what alpha's one is (an integer format's texels are their bits).
pub fn texture_rgba(internal: u32, t: [f32; 4], one: f32) -> [f32; 4] {
    let [r, g, b, a, l, i, _, _] = super::proxy::component_sizes(internal);
    let alpha = if a > 0 { t[3] } else { one };
    if l > 0 || i > 0 {
        return [t[0], 0.0, 0.0, alpha];
    }
    [if r > 0 { t[0] } else { 0.0 }, if g > 0 { t[1] } else { 0.0 }, if b > 0 { t[2] } else { 0.0 }, alpha]
}

fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
    if let Some(slot) = out.get_mut(at..at + bytes.len()) {
        slot.copy_from_slice(bytes);
    }
}
