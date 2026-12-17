//! A QR code encoder (ISO/IEC 18004), for the crash screen (#485): byte
//! mode, versions 1 to 40, the four error correction levels, the mask
//! with the lowest penalty (or one given). No allocation past the code's
//! own modules and its codewords; no table of the code's layout beyond
//! the blocks per version.
//!
//! The steps: the data as bits (mode, count, bytes, terminator, padding),
//! cut into blocks with Reed-Solomon error correction each (GF(256),
//! polynomial 0x11D), interleaved; the function patterns (finders,
//! timing, alignment, the format and version bits); the codewords in the
//! zigzag from the bottom right; a mask over the data.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// How much of the code can be lost and still read: about 7, 15, 25 or
/// 30 per cent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ecc {
    Low,
    Medium,
    Quartile,
    High,
}

impl Ecc {
    fn index(self) -> usize {
        self as usize
    }

    /// The two bits the format information gives it.
    fn format_bits(self) -> u32 {
        match self {
            Ecc::Low => 1,
            Ecc::Medium => 0,
            Ecc::Quartile => 3,
            Ecc::High => 2,
        }
    }
}

/// Error correction codewords per block, by level and version (index 0
/// unused).
const ECC_PER_BLOCK: [[u8; 41]; 4] = [
    [0, 7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30, 30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
    [0, 10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28],
    [0, 13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30, 30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
    [0, 17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
];

/// Error correction blocks, by level and version (index 0 unused).
const BLOCKS: [[u8; 41]; 4] = [
    [0, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25],
    [0, 1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49],
    [0, 1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29, 34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68],
    [0, 1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35, 37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81],
];

/// The modules of a version that carry codewords (data and error
/// correction, and the few remainder bits).
fn raw_data_modules(version: usize) -> usize {
    let mut result = (16 * version + 128) * version + 64;
    if version >= 2 {
        let aligns = version / 7 + 2;
        result -= (25 * aligns - 10) * aligns - 55;
        if version >= 7 {
            result -= 36;
        }
    }
    result
}

/// The data codewords of a version at a level.
fn data_codewords(version: usize, ecc: Ecc) -> usize {
    raw_data_modules(version) / 8 - ECC_PER_BLOCK[ecc.index()][version] as usize * BLOCKS[ecc.index()][version] as usize
}

/// The bits of a byte-mode count.
fn count_bits(version: usize) -> usize {
    if version <= 9 {
        8
    } else {
        16
    }
}

/// The most bytes a version holds at a level (byte mode).
pub fn capacity(version: usize, ecc: Ecc) -> usize {
    (data_codewords(version, ecc) * 8 - 4 - count_bits(version)) / 8
}

/// A QR code: `size` by `size` modules, dark or light.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrCode {
    pub version: usize,
    pub size: usize,
    pub mask: u8,
    modules: Vec<bool>,
    function: Vec<bool>,
}

impl QrCode {
    /// `data` in the smallest version that holds it at `ecc`, with the
    /// best mask. None when it does not fit in version 40.
    pub fn encode(data: &[u8], ecc: Ecc) -> Option<QrCode> {
        let version = (1..=40).find(|&v| data.len() <= capacity(v, ecc))?;
        QrCode::encode_as(data, ecc, version, None)
    }

    /// `data` in `version` at `ecc`, with `mask` (0..8) or the best one.
    pub fn encode_as(data: &[u8], ecc: Ecc, version: usize, mask: Option<u8>) -> Option<QrCode> {
        if !(1..=40).contains(&version) || data.len() > capacity(version, ecc) || mask.is_some_and(|m| m > 7) {
            return None;
        }
        let codewords = codewords(data, ecc, version);
        let size = version * 4 + 17;
        let mut code = QrCode { version, size, mask: 0, modules: vec![false; size * size], function: vec![false; size * size] };
        code.draw_function_patterns(ecc);
        code.draw_codewords(&codewords);
        let mask = mask.unwrap_or_else(|| {
            (0..8u8)
                .min_by_key(|&m| {
                    let mut trial = code.clone();
                    trial.apply_mask(m);
                    trial.draw_format(ecc, m);
                    trial.penalty()
                })
                .unwrap_or(0)
        });
        code.apply_mask(mask);
        code.draw_format(ecc, mask);
        code.mask = mask;
        Some(code)
    }

    /// Whether the module at column `x`, row `y` is dark (outside: light).
    pub fn dark(&self, x: usize, y: usize) -> bool {
        x < self.size && y < self.size && self.modules[y * self.size + x]
    }

    /// The code as text, a row per line: `#` dark, `.` light.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for y in 0..self.size {
            for x in 0..self.size {
                out.push(if self.dark(x, y) { '#' } else { '.' });
            }
            out.push('\n');
        }
        out
    }

    fn set(&mut self, x: usize, y: usize, dark: bool) {
        self.modules[y * self.size + x] = dark;
    }

    fn set_function(&mut self, x: usize, y: usize, dark: bool) {
        self.set(x, y, dark);
        self.function[y * self.size + x] = true;
    }

    fn draw_function_patterns(&mut self, ecc: Ecc) {
        let size = self.size;
        for i in 0..size {
            self.set_function(6, i, i % 2 == 0);
            self.set_function(i, 6, i % 2 == 0);
        }
        for (x, y) in [(3, 3), (size - 4, 3), (3, size - 4)] {
            self.draw_finder(x, y);
        }
        let positions = alignment_positions(self.version);
        let last = positions.len().saturating_sub(1);
        for (i, &x) in positions.iter().enumerate() {
            for (j, &y) in positions.iter().enumerate() {
                // Not over the finders.
                if (i == 0 && j == 0) || (i == 0 && j == last) || (i == last && j == 0) {
                    continue;
                }
                self.draw_alignment(x, y);
            }
        }
        // Reserved for now (the mask is not chosen yet).
        self.draw_format(ecc, 0);
        self.draw_version();
    }

    fn draw_finder(&mut self, x: usize, y: usize) {
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                if xx < 0 || yy < 0 || xx >= self.size as i32 || yy >= self.size as i32 {
                    continue;
                }
                let distance = dx.abs().max(dy.abs());
                self.set_function(xx as usize, yy as usize, distance != 2 && distance != 4);
            }
        }
    }

    fn draw_alignment(&mut self, x: usize, y: usize) {
        for dy in -2i32..=2 {
            for dx in -2i32..=2 {
                self.set_function((x as i32 + dx) as usize, (y as i32 + dy) as usize, dx.abs().max(dy.abs()) != 1);
            }
        }
    }

    /// The format information (level and mask, BCH-coded, masked with
    /// 0x5412), twice, and the dark module.
    fn draw_format(&mut self, ecc: Ecc, mask: u8) {
        let data = ecc.format_bits() << 3 | mask as u32;
        let mut remainder = data;
        for _ in 0..10 {
            remainder = (remainder << 1) ^ ((remainder >> 9) * 0x537);
        }
        let bits = (data << 10 | remainder) ^ 0x5412;
        let bit = |i: usize| (bits >> i) & 1 != 0;
        let size = self.size;
        for i in 0..=5 {
            self.set_function(8, i, bit(i));
        }
        self.set_function(8, 7, bit(6));
        self.set_function(8, 8, bit(7));
        self.set_function(7, 8, bit(8));
        for i in 9..15 {
            self.set_function(14 - i, 8, bit(i));
        }
        for i in 0..8 {
            self.set_function(size - 1 - i, 8, bit(i));
        }
        for i in 8..15 {
            self.set_function(8, size - 15 + i, bit(i));
        }
        self.set_function(8, size - 8, true);
    }

    /// The version information (versions 7 and up), twice.
    fn draw_version(&mut self) {
        if self.version < 7 {
            return;
        }
        let mut remainder = self.version as u32;
        for _ in 0..12 {
            remainder = (remainder << 1) ^ ((remainder >> 11) * 0x1F25);
        }
        let bits = (self.version as u32) << 12 | remainder;
        for i in 0..18 {
            let dark = (bits >> i) & 1 != 0;
            let (a, b) = (self.size - 11 + i % 3, i / 3);
            self.set_function(a, b, dark);
            self.set_function(b, a, dark);
        }
    }

    /// The codewords in the zigzag: two columns at a time from the right,
    /// up and down in turn, past the vertical timing pattern.
    fn draw_codewords(&mut self, codewords: &[u8]) {
        let size = self.size;
        let total = codewords.len() * 8;
        let mut i = 0;
        let mut right = size as i32 - 1;
        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            for vertical in 0..size {
                for j in 0..2 {
                    let x = (right - j) as usize;
                    let upward = (right + 1) & 2 == 0;
                    let y = if upward { size - 1 - vertical } else { vertical };
                    if !self.function[y * size + x] && i < total {
                        let dark = (codewords[i >> 3] >> (7 - (i & 7))) & 1 != 0;
                        self.set(x, y, dark);
                        i += 1;
                    }
                }
            }
            right -= 2;
        }
    }

    /// Flip the data modules where `mask`'s condition holds.
    fn apply_mask(&mut self, mask: u8) {
        for y in 0..self.size {
            for x in 0..self.size {
                let flip = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                let index = y * self.size + x;
                if flip && !self.function[index] {
                    self.modules[index] = !self.modules[index];
                }
            }
        }
    }

    /// The penalty of the four rules: runs of five or more, 2x2 blocks,
    /// finder-like patterns, and how far dark is from half.
    fn penalty(&self) -> usize {
        let size = self.size;
        let mut score = 0;
        let line = |i: usize, along: usize, rows: bool| if rows { self.dark(along, i) } else { self.dark(i, along) };
        for rows in [true, false] {
            for i in 0..size {
                let mut run = 1;
                for along in 1..=size {
                    if along < size && line(i, along, rows) == line(i, along - 1, rows) {
                        run += 1;
                        continue;
                    }
                    if run >= 5 {
                        score += 3 + run - 5;
                    }
                    run = 1;
                }
                for start in 0..size.saturating_sub(10) {
                    let window: [bool; 11] = core::array::from_fn(|k| line(i, start + k, rows));
                    const PATTERN: [bool; 11] = [true, false, true, true, true, false, true, false, false, false, false];
                    let reversed: [bool; 11] = core::array::from_fn(|k| PATTERN[10 - k]);
                    if window == PATTERN || window == reversed {
                        score += 40;
                    }
                }
            }
        }
        for y in 0..size - 1 {
            for x in 0..size - 1 {
                let c = self.dark(x, y);
                if c == self.dark(x + 1, y) && c == self.dark(x, y + 1) && c == self.dark(x + 1, y + 1) {
                    score += 3;
                }
            }
        }
        let dark = self.modules.iter().filter(|&&d| d).count();
        let percent = dark * 100 / (size * size);
        score += percent.abs_diff(50) / 5 * 10;
        score
    }
}

/// The centres of the alignment patterns, across and down.
fn alignment_positions(version: usize) -> Vec<usize> {
    if version == 1 {
        return Vec::new();
    }
    let aligns = version / 7 + 2;
    let step = (version * 8 + aligns * 3 + 5) / (aligns * 4 - 4) * 2;
    let size = version * 4 + 17;
    let mut result: Vec<usize> = (0..aligns - 1).map(|i| size - 7 - i * step).collect();
    result.push(6);
    result.reverse();
    result
}

/// The data as byte-mode codewords with their error correction,
/// interleaved as the code carries them.
fn codewords(data: &[u8], ecc: Ecc, version: usize) -> Vec<u8> {
    let capacity_bits = data_codewords(version, ecc) * 8;
    let mut bits: Vec<bool> = Vec::with_capacity(capacity_bits);
    let push = |bits: &mut Vec<bool>, value: u32, count: usize| {
        for i in (0..count).rev() {
            bits.push((value >> i) & 1 != 0);
        }
    };
    push(&mut bits, 0b0100, 4);
    push(&mut bits, data.len() as u32, count_bits(version));
    for &b in data {
        push(&mut bits, b as u32, 8);
    }
    let terminator = (capacity_bits - bits.len()).min(4);
    push(&mut bits, 0, terminator);
    let to_byte = (8 - bits.len() % 8) % 8;
    push(&mut bits, 0, to_byte);
    let mut bytes: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0u8, |v, &b| v << 1 | b as u8)).collect();
    for pad in [0xEC, 0x11].iter().cycle() {
        if bytes.len() * 8 >= capacity_bits {
            break;
        }
        bytes.push(*pad);
    }

    let blocks_count = BLOCKS[ecc.index()][version] as usize;
    let ecc_length = ECC_PER_BLOCK[ecc.index()][version] as usize;
    let raw = raw_data_modules(version) / 8;
    let short_blocks = blocks_count - raw % blocks_count;
    let short_length = raw / blocks_count;
    let divisor = rs_divisor(ecc_length);
    let mut blocks: Vec<Vec<u8>> = Vec::with_capacity(blocks_count);
    let mut at = 0;
    for i in 0..blocks_count {
        let length = short_length - ecc_length + usize::from(i >= short_blocks);
        let mut block = bytes[at..at + length].to_vec();
        at += length;
        let ecc_bytes = rs_remainder(&block, &divisor);
        if i < short_blocks {
            block.push(0);
        }
        block.extend_from_slice(&ecc_bytes);
        blocks.push(block);
    }
    let mut out = Vec::with_capacity(raw);
    for i in 0..blocks[0].len() {
        for (j, block) in blocks.iter().enumerate() {
            // The short blocks' place holder byte is not carried.
            if i != short_length - ecc_length || j >= short_blocks {
                out.push(block[i]);
            }
        }
    }
    out
}

/// Multiplication in GF(2^8) modulo x^8 + x^4 + x^3 + x^2 + 1.
fn gf_multiply(x: u8, y: u8) -> u8 {
    let mut z: u8 = 0;
    for i in (0..8).rev() {
        z = (z << 1) ^ ((z >> 7) * 0x1D);
        z ^= ((y >> i) & 1) * x;
    }
    z
}

/// The Reed-Solomon generator polynomial of `degree` (its coefficients
/// from the highest power down, the leading 1 left out).
fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut result = vec![0u8; degree];
    result[degree - 1] = 1;
    let mut root: u8 = 1;
    for _ in 0..degree {
        for j in 0..degree {
            result[j] = gf_multiply(result[j], root);
            if j + 1 < degree {
                result[j] ^= result[j + 1];
            }
        }
        root = gf_multiply(root, 2);
    }
    result
}

/// The error correction codewords of `data` (the remainder of its
/// division by the generator).
fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut result = vec![0u8; divisor.len()];
    for &b in data {
        let factor = b ^ result.remove(0);
        result.push(0);
        for (x, &y) in result.iter_mut().zip(divisor) {
            *x ^= gf_multiply(y, factor);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacities_are_the_standard_s() {
        // ISO/IEC 18004 table 7, byte mode.
        assert_eq!(capacity(1, Ecc::Low), 17);
        assert_eq!(capacity(1, Ecc::Medium), 14);
        assert_eq!(capacity(1, Ecc::Quartile), 11);
        assert_eq!(capacity(1, Ecc::High), 7);
        assert_eq!(capacity(5, Ecc::Medium), 84);
        assert_eq!(capacity(9, Ecc::Medium), 180);
        assert_eq!(capacity(10, Ecc::Medium), 213);
        assert_eq!(capacity(10, Ecc::Low), 271);
        assert_eq!(capacity(20, Ecc::Quartile), 482);
        assert_eq!(capacity(40, Ecc::Low), 2953);
        assert_eq!(capacity(40, Ecc::High), 1273);
    }

    #[test]
    fn alignment_patterns_are_where_the_standard_puts_them() {
        assert_eq!(alignment_positions(1), Vec::<usize>::new());
        assert_eq!(alignment_positions(2), vec![6, 18]);
        assert_eq!(alignment_positions(7), vec![6, 22, 38]);
        assert_eq!(alignment_positions(32), vec![6, 34, 60, 86, 112, 138]);
        assert_eq!(alignment_positions(40), vec![6, 30, 58, 86, 114, 142, 170]);
    }

    #[test]
    fn reed_solomon_matches_the_standard_s_example() {
        // ISO/IEC 18004 annex I: "01234567" as 1-M, its 16 data
        // codewords and their 10 error correction codewords.
        let data = [0x10, 0x20, 0x0C, 0x56, 0x61, 0x80, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11];
        assert_eq!(rs_remainder(&data, &rs_divisor(10)), vec![0xA5, 0x24, 0xD4, 0xC1, 0xED, 0x36, 0xC7, 0x87, 0x2C, 0x55]);
    }

    /// Codes another encoder made (python-qrcode 8, byte mode, the version,
    /// level and mask given), module for module: versions with one
    /// block and many, short and long blocks mixed, and the version bits.
    #[test]
    fn codes_match_another_encoder_s_module_for_module() {
        let known = include_str!("qr_known.txt");
        let mut cases = 0;
        for case in known.split("== ").filter(|c| !c.is_empty()) {
            let (head, matrix) = case.split_once('\n').unwrap();
            let fields: Vec<&str> = head.split(' ').collect();
            let version: usize = fields[0].parse().unwrap();
            let ecc = match fields[1] {
                "l" => Ecc::Low,
                "m" => Ecc::Medium,
                "q" => Ecc::Quartile,
                _ => Ecc::High,
            };
            let mask: u8 = fields[2].parse().unwrap();
            let length: usize = fields[3].parse().unwrap();
            let data: Vec<u8> = match version {
                1 => b"OTW".to_vec(),
                3 => b"https://github.com/bkielbasa/otw".to_vec(),
                7 => b"OTW1|0.4.0|x64|12cea600|panicked at baremetal/src/crash.rs:10:5: forced by OTW_TEST_PANIC|1a2b.3c4d|deadbeef".to_vec(),
                _ => (0..length).map(|i| 32 + (i % 95) as u8).collect(),
            };
            assert_eq!(data.len(), length);
            let code = QrCode::encode_as(&data, ecc, version, Some(mask)).unwrap();
            assert_eq!(code.text(), matrix, "version {version}");
            cases += 1;
        }
        assert_eq!(cases, 6);
    }

    #[test]
    fn too_much_data_makes_no_code() {
        assert!(QrCode::encode(&[b'x'; 2953], Ecc::Low).is_some());
        assert!(QrCode::encode(&[b'x'; 2954], Ecc::Low).is_none());
        assert!(QrCode::encode_as(b"hello", Ecc::Low, 41, None).is_none());
        assert!(QrCode::encode_as(b"hello", Ecc::Low, 1, Some(8)).is_none());
        assert!(QrCode::encode_as(&[0; 15], Ecc::Medium, 1, None).is_none());
    }

    #[test]
    fn the_smallest_version_that_holds_the_data_is_chosen() {
        assert_eq!(QrCode::encode(&[b'a'; 14], Ecc::Medium).unwrap().version, 1);
        assert_eq!(QrCode::encode(&[b'a'; 15], Ecc::Medium).unwrap().version, 2);
        let code = QrCode::encode(&[b'a'; 180], Ecc::Medium).unwrap();
        assert_eq!((code.version, code.size), (9, 53));
    }

    #[test]
    fn the_function_patterns_are_in_place() {
        let code = QrCode::encode_as(b"OTW", Ecc::Medium, 7, Some(3)).unwrap();
        // The finders' corners and centres, the separators.
        for (x, y) in [(0, 0), (6, 6), (3, 3), (code.size - 1, 0), (0, code.size - 1)] {
            assert!(code.dark(x, y), "({x},{y})");
        }
        assert!(!code.dark(7, 0) && !code.dark(1, 1) && !code.dark(code.size - 8, 0));
        // Timing between the finders.
        for i in 8..code.size - 8 {
            assert_eq!(code.dark(i, 6), i % 2 == 0);
            assert_eq!(code.dark(6, i), i % 2 == 0);
        }
        // An alignment pattern at (22, 22) and the dark module.
        assert!(code.dark(22, 22) && !code.dark(21, 22) && code.dark(20, 22));
        assert!(code.dark(8, code.size - 8));
    }
}
