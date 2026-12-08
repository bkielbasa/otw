//! A baseline JPEG writer, as GDI+'s encoder writes them: JFIF, YCbCr
//! with chroma at half resolution both ways (4:2:0), the standard
//! (Annex K) quantization tables scaled by the Quality encoder parameter
//! the way the IJG library scales them (75 by default), the standard
//! Huffman tables, and the image's properties as an EXIF block.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::image::Bitmap;

pub const DEFAULT_QUALITY: u32 = 75;

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57,
    50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Annex K's tables, in natural order.
pub const LUMINANCE: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22,
    37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
pub const CHROMINANCE: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

const DC_LUM_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_CHROM_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_LUM_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
const AC_LUM_VALUES: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1,
    0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26,
    0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56,
    0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85,
    0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA,
    0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6,
    0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9,
    0xFA,
];
const AC_CHROM_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHROM_VALUES: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42,
    0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33, 0x52, 0xF0, 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18, 0x19,
    0x1A, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55,
    0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x82, 0x83,
    0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8,
    0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4,
    0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9,
    0xFA,
];

/// A base table scaled for a quality from 1 to 100, as libjpeg does.
pub fn scaled(base: &[u16; 64], quality: u32) -> [u16; 64] {
    let q = quality.clamp(1, 100);
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    base.map(|v| ((v as u32 * scale + 50) / 100).clamp(1, 255) as u16)
}

/// A Huffman table's codes by symbol: (code, length).
fn codes(bits: &[u8; 16], values: &[u8]) -> [(u16, u8); 256] {
    let mut out = [(0u16, 0u8); 256];
    let (mut code, mut k) = (0u16, 0usize);
    for (len, &n) in bits.iter().enumerate() {
        for _ in 0..n {
            out[values[k] as usize] = (code, len as u8 + 1);
            code += 1;
            k += 1;
        }
        code <<= 1;
    }
    out
}

struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Bits {
    fn put(&mut self, value: u32, len: u32) {
        if len == 0 {
            return;
        }
        self.acc = self.acc << len | (value & ((1 << len) - 1));
        self.n += len;
        while self.n >= 8 {
            let b = (self.acc >> (self.n - 8)) as u8;
            self.out.push(b);
            if b == 0xFF {
                self.out.push(0);
            }
            self.n -= 8;
        }
        self.acc &= (1 << self.n) - 1;
    }

    fn flush(&mut self) {
        if self.n > 0 {
            let pad = 8 - self.n;
            self.put((1 << pad) - 1, pad);
        }
    }
}

/// A coefficient's size category and its bits.
fn category(v: i32) -> (u32, u32) {
    let a = v.unsigned_abs();
    let size = 32 - a.leading_zeros();
    let bits = if v < 0 { (v - 1) as u32 & ((1 << size) - 1) } else { v as u32 };
    (size, bits)
}

struct Dct {
    cos: [[f32; 8]; 8],
}

impl Dct {
    fn new() -> Dct {
        let mut cos = [[0f32; 8]; 8];
        for (u, row) in cos.iter_mut().enumerate() {
            let c = if u == 0 { core::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            for (x, v) in row.iter_mut().enumerate() {
                *v = c / 2.0 * (((2 * x + 1) * u) as f32 * core::f32::consts::PI / 16.0).cos();
            }
        }
        Dct { cos }
    }

    /// The forward DCT of a block (samples less 128).
    fn forward(&self, block: &[f32; 64]) -> [f32; 64] {
        let mut tmp = [0f32; 64];
        for y in 0..8 {
            for u in 0..8 {
                tmp[y * 8 + u] = (0..8).map(|x| block[y * 8 + x] * self.cos[u][x]).sum();
            }
        }
        let mut out = [0f32; 64];
        for v in 0..8 {
            for u in 0..8 {
                out[v * 8 + u] = (0..8).map(|y| tmp[y * 8 + u] * self.cos[v][y]).sum();
            }
        }
        out
    }
}

struct Writer {
    bits: Bits,
    dct: Dct,
    tables: [[u16; 64]; 2],
    dc: [[(u16, u8); 256]; 2],
    ac: [[(u16, u8); 256]; 2],
    previous: [i32; 3],
}

impl Writer {
    fn block(&mut self, samples: &[f32; 64], component: usize) {
        let table = usize::from(component > 0);
        let coefficients = self.dct.forward(samples);
        let mut q = [0i32; 64];
        for (k, &natural) in ZIGZAG.iter().enumerate() {
            q[k] = (coefficients[natural] / self.tables[table][natural] as f32).round() as i32;
        }
        let diff = q[0] - self.previous[component];
        self.previous[component] = q[0];
        let (size, bits) = category(diff);
        let (code, len) = self.dc[table][size as usize];
        self.bits.put(code as u32, len as u32);
        self.bits.put(bits, size);
        let mut run = 0;
        for &v in &q[1..] {
            if v == 0 {
                run += 1;
                continue;
            }
            while run > 15 {
                let (code, len) = self.ac[table][0xF0];
                self.bits.put(code as u32, len as u32);
                run -= 16;
            }
            let (size, bits) = category(v);
            let (code, len) = self.ac[table][(run << 4 | size) as usize];
            self.bits.put(code as u32, len as u32);
            self.bits.put(bits, size);
            run = 0;
        }
        if run > 0 {
            let (code, len) = self.ac[table][0];
            self.bits.put(code as u32, len as u32);
        }
    }
}

fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
}

/// A JPEG file of the bitmap at `quality` (0 to 100), with an EXIF block
/// when there is one (TIFF structure).
pub fn encode(bitmap: &Bitmap, quality: u32, exif: Option<&[u8]>) -> Vec<u8> {
    let (w, h) = (bitmap.width as usize, bitmap.height as usize);
    let tables = [scaled(&LUMINANCE, quality), scaled(&CHROMINANCE, quality)];
    let mut out = vec![0xFF, 0xD8];
    let dpi = (bitmap.dpi.0.round() as u16, bitmap.dpi.1.round() as u16);
    let mut jfif = b"JFIF\0\x01\x01\x01".to_vec();
    jfif.extend_from_slice(&dpi.0.to_be_bytes());
    jfif.extend_from_slice(&dpi.1.to_be_bytes());
    jfif.extend_from_slice(&[0, 0]);
    segment(&mut out, 0xE0, &jfif);
    if let Some(block) = exif {
        if block.len() + 8 < 0xFFFF {
            let mut body = b"Exif\0\0".to_vec();
            body.extend_from_slice(block);
            segment(&mut out, 0xE1, &body);
        }
    }
    for (id, table) in tables.iter().enumerate() {
        let mut body = vec![id as u8];
        body.extend(ZIGZAG.iter().map(|&n| table[n] as u8));
        segment(&mut out, 0xDB, &body);
    }
    let mut sof = vec![8];
    sof.extend_from_slice(&(h as u16).to_be_bytes());
    sof.extend_from_slice(&(w as u16).to_be_bytes());
    sof.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    segment(&mut out, 0xC0, &sof);
    for (class_id, bits, values) in [(0x00u8, &DC_LUM_BITS, &DC_VALUES[..]), (0x10, &AC_LUM_BITS, &AC_LUM_VALUES[..]), (0x01, &DC_CHROM_BITS, &DC_VALUES[..]), (0x11, &AC_CHROM_BITS, &AC_CHROM_VALUES[..])] {
        let mut body = vec![class_id];
        body.extend_from_slice(bits);
        body.extend_from_slice(values);
        segment(&mut out, 0xC4, &body);
    }
    segment(&mut out, 0xDA, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);
    let mut writer = Writer {
        bits: Bits { out, acc: 0, n: 0 },
        dct: Dct::new(),
        tables,
        dc: [codes(&DC_LUM_BITS, &DC_VALUES), codes(&DC_CHROM_BITS, &DC_VALUES)],
        ac: [codes(&AC_LUM_BITS, &AC_LUM_VALUES), codes(&AC_CHROM_BITS, &AC_CHROM_VALUES)],
        previous: [0; 3],
    };
    // YCbCr (JFIF), edges repeated to whole 16x16 units; transparent
    // pixels as they are (GDI+ drops alpha).
    let ycc = |x: usize, y: usize| -> [f32; 3] {
        let p = bitmap.pixels[y.min(h - 1) * w + x.min(w - 1)];
        let (r, g, b) = ((p >> 16 & 0xFF) as f32, (p >> 8 & 0xFF) as f32, (p & 0xFF) as f32);
        [0.299 * r + 0.587 * g + 0.114 * b, -0.168_736 * r - 0.331_264 * g + 0.5 * b + 128.0, 0.5 * r - 0.418_688 * g - 0.081_312 * b + 128.0]
    };
    if w > 0 && h > 0 {
        for my in (0..h).step_by(16) {
            for mx in (0..w).step_by(16) {
                for (by, bx) in [(0, 0), (0, 8), (8, 0), (8, 8)] {
                    let mut block = [0f32; 64];
                    for (i, s) in block.iter_mut().enumerate() {
                        *s = ycc(mx + bx + i % 8, my + by + i / 8)[0] - 128.0;
                    }
                    writer.block(&block, 0);
                }
                for c in 1..3 {
                    let mut block = [0f32; 64];
                    for (i, s) in block.iter_mut().enumerate() {
                        let (x, y) = (mx + 2 * (i % 8), my + 2 * (i / 8));
                        let sum: f32 = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|&(dx, dy)| ycc(x + dx, y + dy)[c]).sum();
                        *s = sum / 4.0 - 128.0;
                    }
                    writer.block(&block, c);
                }
            }
        }
    }
    writer.bits.flush();
    let mut out = writer.bits.out;
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;
    use crate::win32::gdiplus::image;

    #[test]
    fn the_standard_huffman_tables_have_every_symbol_once() {
        for (bits, values) in [(&AC_LUM_BITS, &AC_LUM_VALUES), (&AC_CHROM_BITS, &AC_CHROM_VALUES)] {
            assert_eq!(bits.iter().map(|&b| b as usize).sum::<usize>(), 162);
            let mut all: Vec<u8> = (0..16).flat_map(|run| (1..=10).map(move |size| run << 4 | size)).collect();
            all.extend([0x00, 0xF0]);
            let mut sorted = values.to_vec();
            sorted.sort();
            all.sort();
            assert_eq!(sorted, all);
        }
    }

    #[test]
    fn quality_scales_the_tables_as_libjpeg_does() {
        assert_eq!(scaled(&LUMINANCE, 50), LUMINANCE);
        assert_eq!(scaled(&LUMINANCE, 100), [1; 64]);
        assert_eq!(scaled(&LUMINANCE, 75)[0], 8);
        assert_eq!(scaled(&LUMINANCE, 10)[0], 80);
        assert_eq!(scaled(&CHROMINANCE, 1)[63], 255);
    }

    fn quadrants(size: u32) -> Bitmap {
        let pixels = (0..size * size)
            .map(|i| {
                let (x, y) = (i % size, i / size);
                match (x < size / 2, y < size / 2) {
                    (true, true) => 0xFFFF_0000,
                    (false, true) => 0xFF00_FF00,
                    (true, false) => 0xFF00_00FF,
                    _ => 0xFFFF_FFFF,
                }
            })
            .collect();
        Bitmap::new(size, size, image::FORMAT_24BPP_RGB, pixels)
    }

    #[test]
    fn our_files_decode_close_to_the_picture_smaller_at_lower_quality() {
        let picture = quadrants(32);
        let good = encode(&picture, 90, None);
        let poor = encode(&picture, 10, None);
        assert!(poor.len() < good.len(), "{} {}", poor.len(), good.len());
        let back = crate::win32::jpeg::decode(&good).expect("our JPEG decodes");
        assert_eq!((back.width, back.height), (32, 32));
        let near = |got: u32, want: u32, tolerance: i32| (0..3).all(|i| ((got >> (8 * i) & 0xFF) as i32 - (want >> (8 * i) & 0xFF) as i32).abs() <= tolerance);
        for (x, y, want) in [(4, 4, 0xFF0000), (27, 4, 0x00FF00), (4, 27, 0x0000FF), (27, 27, 0xFFFFFF)] {
            let got = back.pixels[y * 32 + x];
            assert!(near(got, want, 24), "({x}, {y}): {got:06x}");
        }
        // Odd sizes repeat their edges; EXIF goes in an APP1 block.
        let odd = Bitmap::new(5, 3, image::FORMAT_24BPP_RGB, vec![0xFF80_8080; 15]);
        let file = encode(&odd, 75, Some(b"II*\0\x08\0\0\0\0\0\0\0\0\0"));
        let back = crate::win32::jpeg::decode(&file).unwrap();
        assert_eq!((back.width, back.height), (5, 3));
        assert!(near(back.pixels[7], 0x808080, 3));
        assert_eq!(&file[20..26], b"\xFF\xE1\x00\x16Ex");
    }
}
