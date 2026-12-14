//! JPEG images (JFIF and EXIF files): baseline and progressive, Huffman
//! coded, 8 bits per sample, greyscale or three components (YCbCr, or RGB
//! as Adobe's marker says), any chroma subsampling, with restart markers.
//! Arithmetic coding, lossless and 12-bit JPEG, and CMYK are not read.
//! Integer arithmetic only (the kernel has no floating point to spare).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::Surface;

/// The largest image this decodes, in pixels (a 25-megapixel photo).
pub const MAX_PIXELS: u64 = 25_000_000;

/// Coefficients' zig-zag order: the natural index of the k-th.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57,
    50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Whether `data` is a JPEG file.
pub fn is_jpeg(data: &[u8]) -> bool {
    data.len() > 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF
}

#[derive(Clone, Default)]
struct Huffman {
    /// Per code length (1 to 16): the first code, the last (-1: none) and
    /// where its symbols start.
    min: [i32; 17],
    max: [i32; 17],
    start: [usize; 17],
    symbols: Vec<u8>,
}

impl Huffman {
    fn new(counts: &[u8], symbols: &[u8]) -> Self {
        let mut table = Self { symbols: symbols.to_vec(), ..Self::default() };
        let (mut code, mut at) = (0i32, 0usize);
        for length in 1..=16 {
            let n = counts[length - 1] as usize;
            table.start[length] = at;
            table.min[length] = code;
            code += n as i32;
            at += n;
            table.max[length] = if n > 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        table
    }
}

#[derive(Clone, Default)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    quant: usize,
    dc: usize,
    ac: usize,
    /// Blocks across and down, as stored (whole MCUs).
    blocks_w: usize,
    blocks_h: usize,
    /// The blocks that hold the image (what a scan of this component
    /// alone covers).
    used_w: usize,
    used_h: usize,
    coefficients: Vec<i16>,
    pred: i32,
    /// A baseline scan had this component.
    scanned: bool,
}

/// The entropy-coded data: bits, with stuffed zero bytes removed, up to
/// the next marker.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    buffer: u32,
    count: u32,
    /// A marker was reached: zeros follow.
    marker: bool,
}

impl Bits<'_> {
    fn fill(&mut self) {
        while self.count <= 24 {
            let mut byte = 0;
            if !self.marker && self.at < self.data.len() {
                byte = self.data[self.at];
                if byte == 0xFF {
                    let next = self.data.get(self.at + 1).copied().unwrap_or(0xD9);
                    if next == 0 {
                        self.at += 2;
                    } else {
                        self.marker = true;
                        byte = 0;
                    }
                } else {
                    self.at += 1;
                }
            }
            self.buffer |= (byte as u32) << (24 - self.count);
            self.count += 8;
        }
    }

    fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        self.fill();
        let value = self.buffer >> (32 - n);
        self.buffer <<= n;
        self.count -= n;
        value
    }

    fn bit(&mut self) -> bool {
        self.bits(1) != 0
    }

    /// An `n`-bit value, sign-extended as JPEG codes them.
    fn signed(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        let value = self.bits(n) as i32;
        if value < 1 << (n - 1) {
            value - (1 << n) + 1
        } else {
            value
        }
    }

    fn decode(&mut self, table: &Huffman) -> Option<u8> {
        let mut code = 0i32;
        for length in 1..=16 {
            code = code << 1 | self.bits(1) as i32;
            if code <= table.max[length] {
                return table.symbols.get(table.start[length] + (code - table.min[length]) as usize).copied();
            }
        }
        None
    }

    /// After a restart interval: on past the RSTn marker.
    fn restart(&mut self) {
        self.buffer = 0;
        self.count = 0;
        self.marker = false;
        while self.at + 1 < self.data.len() {
            if self.data[self.at] == 0xFF && (0xD0..=0xD7).contains(&self.data[self.at + 1]) {
                self.at += 2;
                return;
            }
            if self.data[self.at] == 0xFF && self.data[self.at + 1] != 0 && self.data[self.at + 1] != 0xFF {
                return;
            }
            self.at += 1;
        }
    }
}

struct Decoder {
    width: usize,
    height: usize,
    progressive: bool,
    components: Vec<Component>,
    quant: [[u16; 64]; 4],
    dc: [Huffman; 4],
    ac: [Huffman; 4],
    restart: usize,
    /// Adobe's marker said the three components are RGB, not YCbCr.
    rgb: bool,
    eobrun: u32,
    h_max: usize,
    v_max: usize,
}

fn be16(data: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]) as usize)
}

/// Decode a JPEG file into a 24-bit surface (None if it is not one this
/// reads).
pub fn decode(data: &[u8]) -> Option<Surface> {
    if !is_jpeg(data) {
        return None;
    }
    let mut d = Decoder {
        width: 0,
        height: 0,
        progressive: false,
        components: Vec::new(),
        quant: [[0; 64]; 4],
        dc: Default::default(),
        ac: Default::default(),
        restart: 0,
        rgb: false,
        eobrun: 0,
        h_max: 1,
        v_max: 1,
    };
    let mut at = 2;
    let mut frame = false;
    loop {
        // Markers may be padded with 0xFF bytes.
        while data.get(at) == Some(&0xFF) && data.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        if *data.get(at)? != 0xFF {
            return None;
        }
        let marker = *data.get(at + 1)?;
        at += 2;
        if marker == 0xD9 {
            break;
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            continue;
        }
        let length = be16(data, at)?;
        let segment = data.get(at + 2..at + length)?;
        match marker {
            0xC0 | 0xC1 | 0xC2 => {
                d.progressive = marker == 0xC2;
                d.frame(segment)?;
                frame = true;
            }
            // Arithmetic coding, lossless, hierarchical: not read.
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
            0xC4 => d.huffman(segment)?,
            0xDB => d.quantization(segment)?,
            0xDD => d.restart = be16(segment, 0)?,
            0xEE => {
                // Adobe: transform 0 is RGB (or CMYK) as it is.
                if segment.len() >= 12 && segment.starts_with(b"Adobe") {
                    d.rgb = segment[11] == 0;
                }
            }
            0xDA => {
                if !frame {
                    return None;
                }
                let end = d.scan(segment, &data[at + length..])?;
                at += length + end;
                if !d.progressive {
                    // A baseline image is whole after its scans; the rest
                    // of the file may be anything.
                    if d.scans_complete() {
                        break;
                    }
                }
                continue;
            }
            _ => {}
        }
        at += length;
    }
    if !frame {
        return None;
    }
    Some(d.output())
}

impl Decoder {
    fn frame(&mut self, s: &[u8]) -> Option<()> {
        if *s.first()? != 8 {
            return None;
        }
        self.height = be16(s, 1)?;
        self.width = be16(s, 3)?;
        let count = *s.get(5)? as usize;
        if self.width == 0 || self.height == 0 || (self.width as u64 * self.height as u64) > MAX_PIXELS {
            return None;
        }
        if count != 1 && count != 3 {
            return None;
        }
        self.components.clear();
        for i in 0..count {
            let c = s.get(6 + i * 3..9 + i * 3)?;
            let (h, v) = ((c[1] >> 4) as usize, (c[1] & 15) as usize);
            if !(1..=4).contains(&h) || !(1..=4).contains(&v) || c[2] > 3 {
                return None;
            }
            self.components.push(Component { id: c[0], h, v, quant: c[2] as usize, ..Component::default() });
        }
        // One component alone is not subsampled, whatever it says.
        if count == 1 {
            self.components[0].h = 1;
            self.components[0].v = 1;
        }
        self.h_max = self.components.iter().map(|c| c.h).max()?;
        self.v_max = self.components.iter().map(|c| c.v).max()?;
        let mcus_x = self.width.div_ceil(8 * self.h_max);
        let mcus_y = self.height.div_ceil(8 * self.v_max);
        for c in &mut self.components {
            c.blocks_w = mcus_x * c.h;
            c.blocks_h = mcus_y * c.v;
            c.used_w = (self.width * c.h).div_ceil(self.h_max).div_ceil(8);
            c.used_h = (self.height * c.v).div_ceil(self.v_max).div_ceil(8);
            c.coefficients = vec![0; c.blocks_w * c.blocks_h * 64];
        }
        Some(())
    }

    fn huffman(&mut self, mut s: &[u8]) -> Option<()> {
        while !s.is_empty() {
            let (class, id) = (s[0] >> 4, (s[0] & 15) as usize);
            let counts = s.get(1..17)?;
            let total: usize = counts.iter().map(|&n| n as usize).sum();
            let symbols = s.get(17..17 + total)?;
            if id > 3 {
                return None;
            }
            let table = Huffman::new(counts, symbols);
            if class == 0 {
                self.dc[id] = table;
            } else {
                self.ac[id] = table;
            }
            s = &s[17 + total..];
        }
        Some(())
    }

    fn quantization(&mut self, mut s: &[u8]) -> Option<()> {
        while !s.is_empty() {
            let (precision, id) = (s[0] >> 4, (s[0] & 15) as usize);
            if id > 3 {
                return None;
            }
            let size = if precision == 0 { 64 } else { 128 };
            let values = s.get(1..1 + size)?;
            for k in 0..64 {
                let q = if precision == 0 { values[k] as u16 } else { u16::from_be_bytes([values[2 * k], values[2 * k + 1]]) };
                self.quant[id][ZIGZAG[k]] = q;
            }
            s = &s[1 + size..];
        }
        Some(())
    }

    /// Whether every component has had a baseline scan.
    fn scans_complete(&self) -> bool {
        self.components.iter().all(|c| c.scanned)
    }

    /// One scan; returns how many bytes of `rest` its data took.
    fn scan(&mut self, header: &[u8], rest: &[u8]) -> Option<usize> {
        let count = *header.first()? as usize;
        let mut members = Vec::new();
        for i in 0..count {
            let id = *header.get(1 + i * 2)?;
            let tables = *header.get(2 + i * 2)?;
            let index = self.components.iter().position(|c| c.id == id)?;
            self.components[index].dc = (tables >> 4) as usize & 3;
            self.components[index].ac = (tables & 15) as usize & 3;
            members.push(index);
        }
        let tail = header.get(1 + count * 2..4 + count * 2)?;
        let (start, end, high, low) = (tail[0] as usize, tail[1] as usize, (tail[2] >> 4) as u32, (tail[2] & 15) as u32);
        if self.progressive && (start > end || end > 63 || (start > 0 && count != 1)) {
            return None;
        }
        for &i in &members {
            self.components[i].pred = 0;
        }
        self.eobrun = 0;
        let mut bits = Bits { data: rest, at: 0, buffer: 0, count: 0, marker: false };
        let mut decoded = 0usize;
        let mut step = |d: &mut Decoder, bits: &mut Bits<'_>| {
            if d.restart > 0 && decoded > 0 && decoded % d.restart == 0 {
                bits.restart();
                d.eobrun = 0;
                for &i in &members {
                    d.components[i].pred = 0;
                }
            }
            decoded += 1;
        };
        if count == 1 {
            // One component: its blocks in order, only those of the image.
            let i = members[0];
            let (used_w, used_h) = (self.components[i].used_w, self.components[i].used_h);
            for by in 0..used_h {
                for bx in 0..used_w {
                    step(self, &mut bits);
                    self.block(&mut bits, i, bx, by, start, end, high, low)?;
                }
            }
        } else {
            let mcus_x = self.width.div_ceil(8 * self.h_max);
            let mcus_y = self.height.div_ceil(8 * self.v_max);
            for my in 0..mcus_y {
                for mx in 0..mcus_x {
                    step(self, &mut bits);
                    for &i in &members {
                        let (h, v) = (self.components[i].h, self.components[i].v);
                        for y in 0..v {
                            for x in 0..h {
                                self.block(&mut bits, i, mx * h + x, my * v + y, start, end, high, low)?;
                            }
                        }
                    }
                }
            }
        }
        for &i in &members {
            self.components[i].scanned = true;
        }
        // On to the marker after the data.
        let mut at = bits.at;
        while at + 1 < rest.len() && !(rest[at] == 0xFF && rest[at + 1] != 0 && !(0xD0..=0xD7).contains(&rest[at + 1])) {
            at += 1;
        }
        Some(at)
    }

    #[allow(clippy::too_many_arguments)]
    fn block(&mut self, bits: &mut Bits<'_>, i: usize, bx: usize, by: usize, start: usize, end: usize, high: u32, low: u32) -> Option<()> {
        let progressive = self.progressive;
        let c = &self.components[i];
        let at = (by * c.blocks_w + bx) * 64;
        if at + 64 > c.coefficients.len() {
            return Some(());
        }
        let (dc_table, ac_table) = (c.dc, c.ac);
        if !progressive {
            let t = bits.decode(&self.dc[dc_table])? as u32;
            let diff = bits.signed(t);
            let c = &mut self.components[i];
            c.pred += diff;
            let block = &mut c.coefficients[at..at + 64];
            block[0] = c.pred as i16;
            let mut k = 1;
            while k < 64 {
                let rs = bits.decode(&self.ac[ac_table])?;
                let (r, s) = ((rs >> 4) as usize, (rs & 15) as u32);
                if s == 0 {
                    if r == 15 {
                        k += 16;
                        continue;
                    }
                    break;
                }
                k += r;
                if k > 63 {
                    break;
                }
                block[ZIGZAG[k]] = bits.signed(s) as i16;
                k += 1;
            }
            return Some(());
        }
        if start == 0 {
            // DC: the first pass, or one more bit of it.
            if high == 0 {
                let t = bits.decode(&self.dc[dc_table])? as u32;
                let diff = bits.signed(t);
                let c = &mut self.components[i];
                c.pred += diff;
                c.coefficients[at] = (c.pred * (1 << low)) as i16;
            } else if bits.bit() {
                self.components[i].coefficients[at] |= (1 << low) as i16;
            }
            return Some(());
        }
        let table = &self.ac[ac_table];
        let block = &mut self.components[i].coefficients[at..at + 64];
        if high == 0 {
            // AC, first pass.
            if self.eobrun > 0 {
                self.eobrun -= 1;
                return Some(());
            }
            let mut k = start;
            while k <= end {
                let rs = bits.decode(table)?;
                let (r, s) = ((rs >> 4) as u32, (rs & 15) as u32);
                if s == 0 {
                    if r < 15 {
                        self.eobrun = (1 << r) - 1;
                        if r > 0 {
                            self.eobrun += bits.bits(r);
                        }
                        break;
                    }
                    k += 16;
                    continue;
                }
                k += r as usize;
                if k > 63 {
                    break;
                }
                block[ZIGZAG[k]] = (bits.signed(s) * (1 << low)) as i16;
                k += 1;
            }
            return Some(());
        }
        // AC, one more bit (libjpeg's decode_mcu_AC_refine).
        let p1 = 1i16 << low;
        let m1 = -1i16 << low;
        let refine = |bits: &mut Bits<'_>, c: &mut i16| {
            if bits.bit() && *c & p1 == 0 {
                *c += if *c >= 0 { p1 } else { m1 };
            }
        };
        let mut k = start;
        if self.eobrun == 0 {
            while k <= end {
                let rs = bits.decode(table)?;
                let (mut r, s) = ((rs >> 4) as i32, (rs & 15) as u32);
                let mut value = 0i16;
                if s != 0 {
                    value = if bits.bit() { p1 } else { m1 };
                } else if r != 15 {
                    self.eobrun = 1 << r;
                    if r > 0 {
                        self.eobrun += bits.bits(r as u32);
                    }
                    break;
                }
                while k <= end {
                    let c = &mut block[ZIGZAG[k]];
                    if *c != 0 {
                        refine(bits, c);
                    } else {
                        if r == 0 {
                            break;
                        }
                        r -= 1;
                    }
                    k += 1;
                }
                if value != 0 && k <= 63 {
                    block[ZIGZAG[k]] = value;
                }
                k += 1;
            }
        }
        if self.eobrun > 0 {
            while k <= end {
                let c = &mut block[ZIGZAG[k]];
                if *c != 0 {
                    refine(bits, c);
                }
                k += 1;
            }
            self.eobrun -= 1;
        }
        Some(())
    }

    /// The samples of each component (dequantized, transformed), then the
    /// pixels.
    fn output(&self) -> Surface {
        let planes: Vec<(Vec<u8>, usize)> = self
            .components
            .iter()
            .map(|c| {
                let stride = c.blocks_w * 8;
                let mut plane = vec![0u8; stride * c.blocks_h * 8];
                let quant = &self.quant[c.quant];
                let mut block = [0i32; 64];
                for by in 0..c.used_h.min(c.blocks_h) {
                    for bx in 0..c.used_w.min(c.blocks_w) {
                        let at = (by * c.blocks_w + bx) * 64;
                        for k in 0..64 {
                            block[k] = c.coefficients[at + k] as i32 * quant[k] as i32;
                        }
                        idct(&block, &mut plane[by * 8 * stride + bx * 8..], stride);
                    }
                }
                (plane, stride)
            })
            .collect();
        let (width, height) = (self.width, self.height);
        let mut surface = Surface::new(width as i32, height as i32, 24);
        // Each component's sample at a pixel: subsampled planes are
        // stretched with linear interpolation between sample centres.
        let sample_row = |index: usize, y: usize, row: &mut Vec<u8>| {
            let c = &self.components[index];
            let (plane, stride) = &planes[index];
            row.clear();
            let rows = c.used_h * 8;
            let cols = c.used_w * 8;
            let (sy0, sy1, fy) = position(y, c.v, self.v_max, rows);
            for x in 0..width {
                let (sx0, sx1, fx) = position(x, c.h, self.h_max, cols);
                let at = |sx: usize, sy: usize| plane[sy * stride + sx] as i32;
                let top = at(sx0, sy0) * (256 - fx) + at(sx1, sy0) * fx;
                let bottom = at(sx0, sy1) * (256 - fx) + at(sx1, sy1) * fx;
                row.push(((top * (256 - fy) + bottom * fy + (1 << 15)) >> 16) as u8);
            }
        };
        let mut rows: Vec<Vec<u8>> = vec![Vec::with_capacity(width); self.components.len()];
        for y in 0..height {
            for (index, row) in rows.iter_mut().enumerate() {
                sample_row(index, y, row);
            }
            let out = &mut surface.pixels[y * width..(y + 1) * width];
            if rows.len() == 1 {
                for (pixel, &l) in out.iter_mut().zip(&rows[0]) {
                    *pixel = (l as u32) << 16 | (l as u32) << 8 | l as u32;
                }
            } else if self.rgb {
                for x in 0..width {
                    out[x] = (rows[0][x] as u32) << 16 | (rows[1][x] as u32) << 8 | rows[2][x] as u32;
                }
            } else {
                for x in 0..width {
                    out[x] = ycbcr(rows[0][x], rows[1][x], rows[2][x]);
                }
            }
        }
        surface
    }
}

/// Where pixel `p` falls in a component sampled `factor` times in
/// `max` (two neighbouring samples and the weight of the second, of 256),
/// of `count` samples.
fn position(p: usize, factor: usize, max: usize, count: usize) -> (usize, usize, i32) {
    if factor == max {
        let s = p.min(count - 1);
        return (s, s, 0);
    }
    // The sample's centre is at (s + 0.5) * max / factor pixels.
    let at = ((2 * p + 1) * factor * 128 / max) as i32 - 128;
    let at = at.max(0);
    let s0 = ((at >> 8) as usize).min(count - 1);
    let s1 = (s0 + 1).min(count - 1);
    (s0, s1, at & 255)
}

fn clamp(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

/// JFIF's YCbCr to 0x00RRGGBB.
fn ycbcr(y: u8, cb: u8, cr: u8) -> u32 {
    let (y, cb, cr) = ((y as i32) << 16, cb as i32 - 128, cr as i32 - 128);
    let half = 1 << 15;
    let r = clamp((y + 91881 * cr + half) >> 16);
    let g = clamp((y - 22554 * cb - 46802 * cr + half) >> 16);
    let b = clamp((y + 116130 * cb + half) >> 16);
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// One dimension of the inverse DCT (stb_image's, after the IJG's
/// integer one): constants scaled by 4096.
#[allow(clippy::too_many_arguments)]
fn idct_1d(s0: i32, s1: i32, s2: i32, s3: i32, s4: i32, s5: i32, s6: i32, s7: i32) -> ([i32; 4], [i32; 4]) {
    let p1 = (s2 + s6) * 2217;
    let t2 = p1 + s6 * -7567;
    let t3 = p1 + s2 * 3135;
    let t0 = (s0 + s4) * 4096;
    let t1 = (s0 - s4) * 4096;
    let (x0, x3, x1, x2) = (t0 + t3, t0 - t3, t1 + t2, t1 - t2);
    let (t0, t1, t2, t3) = (s7, s5, s3, s1);
    let p3 = t0 + t2;
    let p4 = t1 + t3;
    let p1 = t0 + t3;
    let p2 = t1 + t2;
    let p5 = (p3 + p4) * 4816;
    let t0 = t0 * 1223;
    let t1 = t1 * 8410;
    let t2 = t2 * 12586;
    let t3 = t3 * 6149;
    let p1 = p5 + p1 * -3685;
    let p2 = p5 + p2 * -10497;
    let p3 = p3 * -8034;
    let p4 = p4 * -1597;
    let t3 = t3 + p1 + p4;
    let t2 = t2 + p2 + p3;
    let t1 = t1 + p2 + p4;
    let t0 = t0 + p1 + p3;
    ([x0, x1, x2, x3], [t0, t1, t2, t3])
}

/// The inverse DCT of a dequantized block (natural order) into 8 rows of
/// `out`, `stride` apart.
fn idct(block: &[i32; 64], out: &mut [u8], stride: usize) {
    let mut v = [0i32; 64];
    for i in 0..8 {
        let d = |k: usize| block[k * 8 + i];
        if (1..8).all(|k| d(k) == 0) {
            let dc = d(0) * 4;
            for k in 0..8 {
                v[k * 8 + i] = dc;
            }
            continue;
        }
        let ([x0, x1, x2, x3], [t0, t1, t2, t3]) = idct_1d(d(0), d(1), d(2), d(3), d(4), d(5), d(6), d(7));
        let (x0, x1, x2, x3) = (x0 + 512, x1 + 512, x2 + 512, x3 + 512);
        v[i] = (x0 + t3) >> 10;
        v[56 + i] = (x0 - t3) >> 10;
        v[8 + i] = (x1 + t2) >> 10;
        v[48 + i] = (x1 - t2) >> 10;
        v[16 + i] = (x2 + t1) >> 10;
        v[40 + i] = (x2 - t1) >> 10;
        v[24 + i] = (x3 + t0) >> 10;
        v[32 + i] = (x3 - t0) >> 10;
    }
    for row in 0..8 {
        let r = &v[row * 8..row * 8 + 8];
        let ([x0, x1, x2, x3], [t0, t1, t2, t3]) = idct_1d(r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]);
        let bias = 65536 + (128 << 17);
        let (x0, x1, x2, x3) = (x0 + bias, x1 + bias, x2 + bias, x3 + bias);
        let o = &mut out[row * stride..row * stride + 8];
        o[0] = clamp((x0 + t3) >> 17);
        o[7] = clamp((x0 - t3) >> 17);
        o[1] = clamp((x1 + t2) >> 17);
        o[6] = clamp((x1 - t2) >> 17);
        o[2] = clamp((x2 + t1) >> 17);
        o[5] = clamp((x2 - t1) >> 17);
        o[3] = clamp((x3 + t0) >> 17);
        o[4] = clamp((x3 - t0) >> 17);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A test image (61x45, odd sizes) decoded, against what libjpeg
    /// (Pillow) makes of it: (largest, mean) difference of a channel.
    fn compare(name: &str) -> (i32, f64) {
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("binaries/test-images");
        let file = std::fs::read(dir.join(format!("{name}.jpg"))).unwrap();
        let expected = std::fs::read(dir.join(format!("{name}.rgb"))).unwrap();
        let surface = decode(&file).unwrap_or_else(|| panic!("{name} decodes"));
        assert_eq!((surface.width, surface.height), (61, 45), "{name}");
        let (mut largest, mut total) = (0, 0i64);
        for (pixel, rgb) in surface.pixels.iter().zip(expected.chunks(3)) {
            for (shift, &want) in [16, 8, 0].iter().zip(rgb) {
                let diff = ((pixel >> shift & 0xFF) as i32 - want as i32).abs();
                largest = largest.max(diff);
                total += diff as i64;
            }
        }
        (largest, total as f64 / expected.len() as f64)
    }

    #[test]
    fn full_resolution_baseline_and_progressive_match_libjpeg() {
        for name in ["base444", "prog444", "grey"] {
            let (largest, mean) = compare(name);
            assert!(largest <= 3 && mean < 0.6, "{name}: largest {largest}, mean {mean}");
        }
    }

    #[test]
    fn subsampled_colour_baseline_and_progressive_match_libjpeg() {
        // Chroma is interpolated a little differently from libjpeg's.
        for name in ["base420", "base422", "prog420", "restart"] {
            let (largest, mean) = compare(name);
            assert!(largest <= 40 && mean < 2.0, "{name}: largest {largest}, mean {mean}");
        }
    }

    #[test]
    fn what_is_not_a_jpeg_this_reads_is_refused() {
        assert!(decode(b"GIF89a....").is_none());
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("binaries/test-images");
        let file = std::fs::read(dir.join("base420.jpg")).unwrap();
        assert!(is_jpeg(&file));
        // Cut short, or arithmetic coded (SOF9): none.
        assert!(decode(&file[..20]).is_none());
        let mut arithmetic = file.clone();
        let sof = arithmetic.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        arithmetic[sof + 1] = 0xC9;
        assert!(decode(&arithmetic).is_none());
    }

    #[test]
    fn the_integer_inverse_dct_of_a_flat_block_is_flat() {
        let mut block = [0i32; 64];
        block[0] = 80; // DC 80 / 8 = +10 over the 128 level.
        let mut out = [0u8; 64];
        idct(&block, &mut out, 8);
        assert!(out.iter().all(|&v| v == 138), "{out:?}");
        assert_eq!(ycbcr(128, 128, 128), 0x808080);
        assert_eq!(ycbcr(255, 128, 128), 0xFFFFFF);
    }
}
