//! Quantum, the cabinet compression of David Stafford's Quantum archiver
//! (type 2 in a CFFOLDER): LZ77 whose literals, match kinds, lengths and
//! position slots are arithmetic-coded with adaptive frequency models; the
//! low bits of positions and lengths follow raw in the bit stream. Microsoft
//! shipped some of its 1990s cabinets with it (IE5's DirectX layer,
//! DXMINI.CAB, #388). As libmspack's `qtmd.c` decodes it.
//!
//! Each CAB data block is one Quantum frame of 32 KiB (the last one shorter):
//! the arithmetic coder starts again at each block (its bit stream is
//! byte-aligned there), while the models and the window go on through the
//! folder.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::cab::CabError;

fn error<T>(message: &str) -> Result<T, CabError> {
    Err(CabError(message.into()))
}

const POSITION_BASE: [u32; 42] = [
    0, 1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768, 1024, 1536, 2048, 3072, 4096, 6144,
    8192, 12288, 16384, 24576, 32768, 49152, 65536, 98304, 131072, 196608, 262144, 393216, 524288, 786432, 1048576,
    1572864,
];
const EXTRA_BITS: [u8; 42] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15,
    16, 16, 17, 17, 18, 18, 19, 19,
];
const LENGTH_BASE: [u32; 27] = [0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 14, 18, 22, 26, 30, 38, 46, 54, 62, 78, 94, 110, 126, 158, 190, 222, 254];
const LENGTH_EXTRA: [u8; 27] = [0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];

/// An adaptive model: symbols with cumulative frequencies, highest first,
/// and one more entry of frequency 0 after them.
#[derive(Clone)]
pub(crate) struct Model {
    shifts_left: u32,
    symbols: Vec<u16>,
    cumulative: Vec<u16>,
}

impl Model {
    pub(crate) fn new(start: u16, entries: usize) -> Self {
        Model {
            shifts_left: 4,
            symbols: (0..=entries as u16).map(|i| start + i).collect(),
            cumulative: (0..=entries as u16).map(|i| entries as u16 - i).collect(),
        }
    }

    fn entries(&self) -> usize {
        self.symbols.len() - 1
    }

    /// After a symbol at `index` was coded: its frequency and those before
    /// it go up, and the model is rescaled once the total passes 3800.
    pub(crate) fn coded(&mut self, index: usize) {
        for c in &mut self.cumulative[..=index] {
            *c += 8;
        }
        if self.cumulative[0] > 3800 {
            self.rescale();
        }
    }

    fn rescale(&mut self) {
        let n = self.entries();
        self.shifts_left -= 1;
        if self.shifts_left > 0 {
            for i in (0..n).rev() {
                self.cumulative[i] >>= 1;
                if self.cumulative[i] <= self.cumulative[i + 1] {
                    self.cumulative[i] = self.cumulative[i + 1] + 1;
                }
            }
            return;
        }
        self.shifts_left = 50;
        // Frequencies, halved; sorted, highest first, by a selection sort
        // (its instability is part of the format); cumulative again.
        for i in 0..n {
            self.cumulative[i] -= self.cumulative[i + 1];
            self.cumulative[i] += 1;
            self.cumulative[i] >>= 1;
        }
        for i in 0..n.saturating_sub(1) {
            for j in i + 1..n {
                if self.cumulative[i] < self.cumulative[j] {
                    self.cumulative.swap(i, j);
                    self.symbols.swap(i, j);
                }
            }
        }
        for i in (0..n).rev() {
            self.cumulative[i] += self.cumulative[i + 1];
        }
    }
}

/// The bit stream: bytes, most significant bit first; zeros past its end.
struct Bits<'a> {
    data: &'a [u8],
    bit: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> u32 {
        let byte = self.data.get(self.bit / 8).copied().unwrap_or(0);
        let value = (byte >> (7 - self.bit % 8)) & 1;
        self.bit += 1;
        u32::from(value)
    }

    fn bits(&mut self, n: u8) -> u32 {
        (0..n).fold(0, |value, _| (value << 1) | self.bit())
    }
}

/// The arithmetic decoder of one frame.
struct Coder {
    high: u16,
    low: u16,
    code: u16,
}

impl Coder {
    fn new(bits: &mut Bits<'_>) -> Self {
        Coder { high: 0xFFFF, low: 0, code: bits.bits(16) as u16 }
    }

    fn symbol(&mut self, model: &mut Model, bits: &mut Bits<'_>) -> u16 {
        let total = u32::from(model.cumulative[0]);
        let range = u32::from(self.high.wrapping_sub(self.low)) + 1;
        let target = ((i64::from(self.code) - i64::from(self.low) + 1) * i64::from(total) - 1) / i64::from(range);
        let target = (target & 0xFFFF) as u16;
        let mut i = 1;
        while i < model.entries() && model.cumulative[i] > target {
            i += 1;
        }
        let symbol = model.symbols[i - 1];
        let range = i64::from(self.high) - i64::from(self.low) + 1;
        let total = i64::from(total);
        let low = i64::from(self.low);
        self.high = (low + i64::from(model.cumulative[i - 1]) * range / total - 1) as u16;
        self.low = (low + i64::from(model.cumulative[i]) * range / total) as u16;
        model.coded(i - 1);
        loop {
            if (self.low & 0x8000) != (self.high & 0x8000) {
                if self.low & 0x4000 != 0 && self.high & 0x4000 == 0 {
                    // Underflow: the middle half, widened.
                    self.code ^= 0x4000;
                    self.low &= 0x3FFF;
                    self.high |= 0x4000;
                } else {
                    break;
                }
            }
            self.low <<= 1;
            self.high = (self.high << 1) | 1;
            self.code = (self.code << 1) | bits.bit() as u16;
        }
        symbol
    }
}

/// The models of a folder.
pub(crate) struct Models {
    pub(crate) literals: [Model; 4],
    pub(crate) match3: Model,
    pub(crate) match4: Model,
    pub(crate) positions: Model,
    pub(crate) lengths: Model,
    pub(crate) selector: Model,
}

impl Models {
    pub(crate) fn new(window_bits: u32) -> Self {
        let slots = (window_bits * 2) as usize;
        Models {
            literals: [Model::new(0, 64), Model::new(64, 64), Model::new(128, 64), Model::new(192, 64)],
            match3: Model::new(0, slots.min(24)),
            match4: Model::new(0, slots.min(36)),
            positions: Model::new(0, slots),
            lengths: Model::new(0, 27),
            selector: Model::new(0, 7),
        }
    }
}

/// Decompress a Quantum folder: its data blocks and what each unpacks to.
pub fn decompress<B: AsRef<[u8]>>(window_bits: u32, blocks: &[(B, u16)], out: &mut Vec<u8>) -> Result<(), CabError> {
    if !(10..=21).contains(&window_bits) {
        return error("bad Quantum window");
    }
    let mut models = Models::new(window_bits);
    let start = out.len();
    for (block, size) in blocks {
        let mut bits = Bits { data: block.as_ref(), bit: 0 };
        let mut coder = Coder::new(&mut bits);
        let end = out.len() + *size as usize;
        while out.len() < end {
            let selector = coder.symbol(&mut models.selector, &mut bits);
            if selector < 4 {
                let literal = coder.symbol(&mut models.literals[selector as usize], &mut bits);
                out.push(literal as u8);
                continue;
            }
            let (length, slot) = match selector {
                4 => (3, coder.symbol(&mut models.match3, &mut bits)),
                5 => (4, coder.symbol(&mut models.match4, &mut bits)),
                6 => {
                    let slot = coder.symbol(&mut models.lengths, &mut bits) as usize;
                    let length = LENGTH_BASE[slot] + bits.bits(LENGTH_EXTRA[slot]) + 5;
                    (length, coder.symbol(&mut models.positions, &mut bits))
                }
                _ => return error("bad Quantum selector"),
            };
            let slot = slot as usize;
            let offset = (POSITION_BASE[slot] + bits.bits(EXTRA_BITS[slot]) + 1) as usize;
            if offset > out.len() - start || out.len() + length as usize > end {
                return error("bad Quantum match");
            }
            for _ in 0..length {
                out.push(out[out.len() - offset]);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// The arithmetic encoder the decoder mirrors (Witten, Neal and
    /// Cleary's, on 16 bits), for symbols with no raw bits.
    struct Encoder {
        high: u16,
        low: u16,
        pending: u32,
        bits: Vec<bool>,
    }

    impl Encoder {
        fn new() -> Self {
            Encoder { high: 0xFFFF, low: 0, pending: 0, bits: Vec::new() }
        }

        fn emit(&mut self, bit: bool) {
            self.bits.push(bit);
            for _ in 0..self.pending {
                self.bits.push(!bit);
            }
            self.pending = 0;
        }

        fn symbol(&mut self, model: &mut Model, symbol: u16) {
            let index = model.symbols.iter().position(|&s| s == symbol).unwrap();
            assert!(index < model.entries());
            let range = i64::from(self.high) - i64::from(self.low) + 1;
            let total = i64::from(model.cumulative[0]);
            let low = i64::from(self.low);
            self.high = (low + i64::from(model.cumulative[index]) * range / total - 1) as u16;
            self.low = (low + i64::from(model.cumulative[index + 1]) * range / total) as u16;
            model.coded(index);
            loop {
                if (self.low & 0x8000) == (self.high & 0x8000) {
                    self.emit(self.high & 0x8000 != 0);
                } else if self.low & 0x4000 != 0 && self.high & 0x4000 == 0 {
                    self.pending += 1;
                    self.low &= 0x3FFF;
                    self.high |= 0x4000;
                } else {
                    break;
                }
                self.low <<= 1;
                self.high = (self.high << 1) | 1;
            }
        }

        /// The frame's bytes: enough bits to fall inside the last
        /// interval, then zeros.
        fn finish(mut self) -> Vec<u8> {
            self.pending += 1;
            self.emit(self.low & 0x4000 != 0);
            self.bits.extend([false; 32]);
            self.bits.chunks(8).map(|byte| byte.iter().fold(0u8, |b, &bit| (b << 1) | u8::from(bit))).collect()
        }
    }

    enum Token {
        Literal(u8),
        /// Selector 4, 5 or 6; offsets 1-4 and lengths 3-10 need no raw bits.
        Match(u16, usize),
    }

    fn encode(window_bits: u32, frames: &[Vec<Token>]) -> Vec<(Vec<u8>, u16)> {
        let mut models = Models::new(window_bits);
        frames
            .iter()
            .map(|tokens| {
                let mut encoder = Encoder::new();
                let mut size = 0;
                for token in tokens {
                    match *token {
                        Token::Literal(byte) => {
                            let selector = u16::from(byte >> 6);
                            encoder.symbol(&mut models.selector, selector);
                            encoder.symbol(&mut models.literals[selector as usize], u16::from(byte));
                            size += 1;
                        }
                        Token::Match(length, offset) => {
                            assert!((1..=4).contains(&offset));
                            let slot = offset as u16 - 1;
                            match length {
                                3 => {
                                    encoder.symbol(&mut models.selector, 4);
                                    encoder.symbol(&mut models.match3, slot);
                                }
                                4 => {
                                    encoder.symbol(&mut models.selector, 5);
                                    encoder.symbol(&mut models.match4, slot);
                                }
                                5..=10 => {
                                    encoder.symbol(&mut models.selector, 6);
                                    encoder.symbol(&mut models.lengths, length - 5);
                                    encoder.symbol(&mut models.positions, slot);
                                }
                                _ => unreachable!(),
                            }
                            size += length;
                        }
                    }
                }
                (encoder.finish(), size)
            })
            .collect()
    }

    fn expand(frames: &[Vec<Token>]) -> Vec<u8> {
        let mut out = Vec::new();
        for token in frames.iter().flatten() {
            match *token {
                Token::Literal(byte) => out.push(byte),
                Token::Match(length, offset) => {
                    for _ in 0..length {
                        out.push(out[out.len() - offset]);
                    }
                }
            }
        }
        out
    }

    /// Text-like tokens from a seed: literals of every model and matches
    /// of every kind, enough for the models to be rescaled and resorted.
    fn tokens(seed: &mut u32, count: usize, first: bool) -> Vec<Token> {
        let mut next = || {
            *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            *seed >> 16
        };
        (0..count)
            .map(|i| {
                let r = next();
                if (first && i < 4) || r % 3 == 0 {
                    // Skewed: some bytes far more often than others.
                    let byte = if r % 7 < 4 { b"etaoin s"[(r as usize / 3) % 8] } else { (r >> 3) as u8 };
                    Token::Literal(byte)
                } else {
                    Token::Match(3 + (r as u16 / 5) % 8, 1 + (r as usize / 7) % 4)
                }
            })
            .collect()
    }

    #[test]
    fn literals_and_matches_decode_across_frames() {
        let mut seed = 388;
        let frames = vec![tokens(&mut seed, 3000, true), tokens(&mut seed, 2500, false), tokens(&mut seed, 40, false)];
        let blocks = encode(21, &frames);
        let mut out = Vec::new();
        decompress(21, &blocks, &mut out).unwrap();
        assert_eq!(out, expand(&frames));
        // The selector model was rescaled (cumulative total over 3800)
        // often enough to be resorted (after four halvings).
        let mut models = Models::new(21);
        // The fourth rescaling (the sort) comes after about 1200 symbols.
        for _ in 0..2000 {
            let index = models.selector.symbols.iter().position(|&s| s == 6).unwrap();
            models.selector.coded(index);
        }
        assert_eq!(models.selector.symbols[0], 6, "the frequent symbol sorted first");
    }

    #[test]
    fn a_model_halves_then_resorts() {
        let mut model = Model::new(0, 3);
        assert_eq!(model.cumulative, [3, 2, 1, 0]);
        model.coded(2);
        assert_eq!(model.cumulative, [11, 10, 9, 0]);
        // Rescaling: halved, kept strictly decreasing.
        model.cumulative = [3801, 3000, 1, 0].to_vec();
        model.rescale();
        assert_eq!(model.cumulative, [1900, 1500, 1, 0]);
        assert_eq!(model.shifts_left, 3);
        // The fourth time: frequencies halved and sorted.
        model.shifts_left = 1;
        model.cumulative = [100, 98, 10, 0].to_vec();
        model.rescale();
        // Frequencies 2, 88, 10 become 1, 44, 5 (rounded up), then sorted.
        assert_eq!(model.symbols[..3], [1, 2, 0]);
        assert_eq!(model.cumulative, [50, 6, 1, 0]);
        assert_eq!(model.shifts_left, 50);
    }

    #[test]
    fn bad_data_is_refused() {
        // A match before the start of the folder.
        let blocks = encode(21, &[vec![Token::Match(3, 2)]]);
        assert!(decompress(21, &blocks, &mut Vec::new()).is_err());
        assert!(decompress::<Vec<u8>>(25, &[], &mut Vec::new()).is_err());
    }
}
