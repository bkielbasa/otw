//! Inflate: decompress raw deflate streams (RFC 1951), as ZIP, PNG and
//! cabinets' MSZIP use them.
//!
//! The decoder reads its input from any [`Read`] as it goes and stops after
//! about as much output as asked for, so a large entry can be unpacked a
//! piece at a time (the shell's progress window, Cancel). The last 32 KiB of
//! output stay as the window later matches copy from; MSZIP keeps it from
//! one block to the next.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::Read;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InflateError(pub String);

impl std::fmt::Display for InflateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn error<T>(message: &str) -> Result<T, InflateError> {
    Err(InflateError(message.into()))
}

const WINDOW: usize = 32 * 1024;
const MASK: usize = WINDOW - 1;
/// Codes this long or shorter are decoded with one table look-up.
const FAST: u32 = 10;

pub(crate) const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
pub(crate) const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
pub(crate) const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
pub(crate) const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
/// The order code-length code lengths come in.
pub(crate) const CODE_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// A canonical Huffman code for decoding.
#[derive(Clone)]
struct Table {
    /// By the next `FAST` input bits: symbol | length << 9 (0: longer).
    fast: Vec<u16>,
    /// Number of codes of each length.
    counts: [u16; 16],
    /// Symbols ordered by code.
    symbols: Vec<u16>,
}

impl Table {
    fn new(lengths: &[u8]) -> Result<Self, InflateError> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            if length > 15 {
                return error("bad code length");
            }
            counts[length as usize] += 1;
        }
        counts[0] = 0;
        // More codes of a length than there is room for: not a code.
        let mut left: i32 = 1;
        for &count in &counts[1..] {
            left = (left << 1) - count as i32;
            if left < 0 {
                return error("over-subscribed Huffman code");
            }
        }
        let mut offsets = [0u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0u16; lengths.len()];
        let mut next = [0u32; 16];
        let mut code = 0u32;
        for length in 1..16 {
            code = (code + counts[length - 1] as u32) << 1;
            next[length] = code;
        }
        let mut fast = vec![0u16; 1 << FAST];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length == 0 {
                continue;
            }
            symbols[offsets[length as usize] as usize] = symbol as u16;
            offsets[length as usize] += 1;
            let code = next[length as usize];
            next[length as usize] += 1;
            if (length as u32) <= FAST {
                let reversed = reverse(code, length as u32) as usize;
                let mut at = reversed;
                while at < fast.len() {
                    fast[at] = symbol as u16 | (length as u16) << 9;
                    at += 1 << length;
                }
            }
        }
        Ok(Self { fast, counts, symbols })
    }

    fn fixed() -> (Self, Self) {
        let mut lengths = [0u8; 288];
        lengths[..144].fill(8);
        lengths[144..256].fill(9);
        lengths[256..280].fill(7);
        lengths[280..].fill(8);
        (Self::new(&lengths).expect("fixed code"), Self::new(&[5u8; 30]).expect("fixed code"))
    }
}

/// `code`'s low `length` bits in reverse order (deflate sends Huffman codes
/// most significant bit first, everything else least significant first).
pub(crate) fn reverse(code: u32, length: u32) -> u32 {
    code.reverse_bits() >> (32 - length)
}

#[derive(Clone)]
enum State {
    /// Before a block's header.
    Header,
    /// Inside a stored block: bytes left.
    Stored(usize),
    /// Inside a compressed block.
    Codes(Box<(Table, Table)>),
    /// After the last block.
    Done,
}

/// A deflate decoder.
pub struct Inflater {
    window: Box<[u8]>,
    at: usize,
    /// Bytes output so far, the preset dictionary included (how far back a
    /// match may reach).
    total: u64,
    state: State,
    last: bool,
    input: Vec<u8>,
    input_at: usize,
    input_len: usize,
    bits: u64,
    count: u32,
}

impl Default for Inflater {
    fn default() -> Self {
        Self::new()
    }
}

impl Inflater {
    pub fn new() -> Self {
        Self {
            window: vec![0u8; WINDOW].into_boxed_slice(),
            at: 0,
            total: 0,
            state: State::Header,
            last: false,
            input: vec![0u8; 16 * 1024],
            input_at: 0,
            input_len: 0,
            bits: 0,
            count: 0,
        }
    }

    /// Start another stream that may refer back into this one's output
    /// (MSZIP's blocks): the window stays, the input does not.
    pub fn next_stream(&mut self) {
        self.state = State::Header;
        self.last = false;
        self.input_at = 0;
        self.input_len = 0;
        self.bits = 0;
        self.count = 0;
    }

    /// Whether the stream's last block has been decoded.
    pub fn finished(&self) -> bool {
        matches!(self.state, State::Done)
    }

    /// Bytes output so far.
    pub fn total_out(&self) -> u64 {
        self.total
    }

    /// Fill the bit buffer as far as the input goes.
    fn refill(&mut self, source: &mut dyn Read) -> Result<(), InflateError> {
        while self.count <= 56 {
            if self.input_at == self.input_len {
                let n = source.read(&mut self.input).map_err(|e| InflateError(format!("cannot read the compressed data: {e}")))?;
                if n == 0 {
                    return Ok(());
                }
                self.input_at = 0;
                self.input_len = n;
            }
            self.bits |= (self.input[self.input_at] as u64) << self.count;
            self.input_at += 1;
            self.count += 8;
        }
        Ok(())
    }

    fn need(&mut self, source: &mut dyn Read, n: u32) -> Result<(), InflateError> {
        if self.count < n {
            self.refill(source)?;
            if self.count < n {
                return error("the compressed data ends early");
            }
        }
        Ok(())
    }

    fn take(&mut self, source: &mut dyn Read, n: u32) -> Result<u32, InflateError> {
        if n == 0 {
            return Ok(0);
        }
        self.need(source, n)?;
        let value = (self.bits & ((1u64 << n) - 1)) as u32;
        self.bits >>= n;
        self.count -= n;
        Ok(value)
    }

    fn decode(&mut self, source: &mut dyn Read, table: &Table) -> Result<u16, InflateError> {
        if self.count < 15 {
            self.refill(source)?;
        }
        let entry = table.fast[(self.bits & ((1 << FAST) - 1)) as usize];
        if entry != 0 {
            let length = (entry >> 9) as u32;
            if length > self.count {
                return error("the compressed data ends early");
            }
            self.bits >>= length;
            self.count -= length;
            return Ok(entry & 0x1FF);
        }
        // A long code: canonical decoding, a bit at a time.
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..16u32 {
            if length > self.count {
                return error("the compressed data ends early");
            }
            code |= ((self.bits >> (length - 1)) & 1) as i32;
            let count = table.counts[length as usize] as i32;
            if code - count < first {
                self.bits >>= length;
                self.count -= length;
                return Ok(table.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        error("bad Huffman code")
    }

    fn put(&mut self, byte: u8, out: &mut Vec<u8>) {
        self.window[self.at] = byte;
        self.at = (self.at + 1) & MASK;
        self.total += 1;
        out.push(byte);
    }

    /// Put bytes in the window as if output (a preset dictionary).
    pub fn preset(&mut self, dictionary: &[u8]) {
        for &byte in dictionary {
            self.window[self.at] = byte;
            self.at = (self.at + 1) & MASK;
        }
        self.total += dictionary.len() as u64;
    }

    fn header(&mut self, source: &mut dyn Read) -> Result<(), InflateError> {
        self.last = self.take(source, 1)? == 1;
        match self.take(source, 2)? {
            0 => {
                // To the byte boundary; then LEN and its complement.
                let skip = self.count % 8;
                self.take(source, skip)?;
                let length = self.take(source, 16)?;
                let check = self.take(source, 16)?;
                if length != !check & 0xFFFF {
                    return error("bad stored block length");
                }
                self.state = State::Stored(length as usize);
            }
            1 => {
                let (literal, distance) = Table::fixed();
                self.state = State::Codes(Box::new((literal, distance)));
            }
            2 => {
                let literals = self.take(source, 5)? as usize + 257;
                let distances = self.take(source, 5)? as usize + 1;
                let codes = self.take(source, 4)? as usize + 4;
                if literals > 286 || distances > 30 {
                    return error("bad code counts");
                }
                let mut code_lengths = [0u8; 19];
                for &index in CODE_ORDER.iter().take(codes) {
                    code_lengths[index] = self.take(source, 3)? as u8;
                }
                let code = Table::new(&code_lengths)?;
                let mut lengths = vec![0u8; literals + distances];
                let mut index = 0;
                while index < lengths.len() {
                    let symbol = self.decode(source, &code)?;
                    let (value, repeat) = match symbol {
                        0..=15 => (symbol as u8, 1),
                        16 => {
                            let Some(&previous) = index.checked_sub(1).and_then(|i| lengths.get(i)) else {
                                return error("bad repeat");
                            };
                            (previous, 3 + self.take(source, 2)? as usize)
                        }
                        17 => (0, 3 + self.take(source, 3)? as usize),
                        18 => (0, 11 + self.take(source, 7)? as usize),
                        _ => return error("bad code length code"),
                    };
                    if index + repeat > lengths.len() {
                        return error("code lengths overrun");
                    }
                    lengths[index..index + repeat].fill(value);
                    index += repeat;
                }
                if lengths[256] == 0 {
                    return error("no end-of-block code");
                }
                let literal = Table::new(&lengths[..literals])?;
                let distance = Table::new(&lengths[literals..])?;
                self.state = State::Codes(Box::new((literal, distance)));
            }
            _ => return error("bad block type"),
        }
        Ok(())
    }

    /// Decode into `out` until the stream ends (true) or `out` has grown by
    /// about `limit` bytes (false: call again to go on).
    pub fn inflate(&mut self, source: &mut dyn Read, out: &mut Vec<u8>, limit: usize) -> Result<bool, InflateError> {
        let start = out.len();
        loop {
            if out.len() - start >= limit {
                return Ok(self.finished());
            }
            match std::mem::replace(&mut self.state, State::Done) {
                State::Done => {
                    self.state = State::Done;
                    return Ok(true);
                }
                State::Header => self.header(source)?,
                State::Stored(left) => {
                    let mut left = left;
                    // What the bit buffer holds first, then whole buffers.
                    while left > 0 && self.count >= 8 {
                        let byte = self.take(source, 8)? as u8;
                        self.put(byte, out);
                        left -= 1;
                    }
                    while left > 0 && out.len() - start < limit {
                        if self.input_at == self.input_len {
                            let n = source.read(&mut self.input).map_err(|e| InflateError(format!("cannot read the compressed data: {e}")))?;
                            if n == 0 {
                                return error("the compressed data ends early");
                            }
                            self.input_at = 0;
                            self.input_len = n;
                        }
                        let n = left.min(self.input_len - self.input_at);
                        for i in 0..n {
                            let byte = self.input[self.input_at + i];
                            self.put(byte, out);
                        }
                        self.input_at += n;
                        left -= n;
                    }
                    self.state = if left > 0 {
                        State::Stored(left)
                    } else if self.last {
                        State::Done
                    } else {
                        State::Header
                    };
                }
                State::Codes(tables) => {
                    let ended = self.codes(source, &tables, out, start, limit)?;
                    self.state = if !ended {
                        State::Codes(tables)
                    } else if self.last {
                        State::Done
                    } else {
                        State::Header
                    };
                }
            }
        }
    }

    /// Symbols of a compressed block, until its end (true) or the limit.
    fn codes(&mut self, source: &mut dyn Read, tables: &(Table, Table), out: &mut Vec<u8>, start: usize, limit: usize) -> Result<bool, InflateError> {
        let (literal, distance) = tables;
        while out.len() - start < limit {
            let symbol = self.decode(source, literal)? as usize;
            if symbol < 256 {
                self.put(symbol as u8, out);
                continue;
            }
            if symbol == 256 {
                return Ok(true);
            }
            let index = symbol - 257;
            if index >= 29 {
                return error("bad length code");
            }
            let length = LENGTH_BASE[index] as usize + self.take(source, LENGTH_EXTRA[index] as u32)? as usize;
            let code = self.decode(source, distance)? as usize;
            if code >= 30 {
                return error("bad distance code");
            }
            let back = DIST_BASE[code] as usize + self.take(source, DIST_EXTRA[code] as u32)? as usize;
            if back as u64 > self.total {
                return error("a match reaches before the start");
            }
            let mut from = (self.at + WINDOW - back) & MASK;
            for _ in 0..length {
                let byte = self.window[from];
                from = (from + 1) & MASK;
                self.put(byte, out);
            }
        }
        Ok(false)
    }
}

/// Decompress a whole raw deflate stream held in memory.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, InflateError> {
    let mut out = Vec::new();
    let mut source = data;
    let mut inflater = Inflater::new();
    while !inflater.inflate(&mut source, &mut out, usize::MAX)? {}
    Ok(out)
}

/// The first `limit` bytes of a raw deflate stream held in memory: for
/// data whose size is known, so that a few kilobytes that unpack to
/// gigabytes (a deflate bomb) make no more than was wanted (#352).
pub fn inflate_at_most(data: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    let mut out = Vec::new();
    let mut source = data;
    let mut inflater = Inflater::new();
    while out.len() < limit {
        let left = limit - out.len();
        if inflater.inflate(&mut source, &mut out, left)? {
            break;
        }
    }
    out.truncate(limit);
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn stored_fixed_and_dynamic_blocks() {
        // Stored: "hi" (BFINAL=1, BTYPE=00).
        assert_eq!(inflate(&[0x01, 0x02, 0x00, 0xFD, 0xFF, b'h', b'i']).unwrap(), b"hi");
        // Fixed Huffman (zlib's raw deflate of "hello hello hello").
        let fixed = [0xCB, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0xC8, 0x40, 0x90, 0x00];
        assert_eq!(inflate(&fixed).unwrap(), b"hello hello hello");
        // An empty fixed block.
        assert_eq!(inflate(&[0x03, 0x00]).unwrap(), b"");
    }

    #[test]
    fn errors_are_reported() {
        assert!(inflate(&[0x07]).is_err(), "block type 3");
        assert!(inflate(&[0x01, 0x02, 0x00, 0x00, 0x00]).is_err(), "LEN and NLEN disagree");
        assert!(inflate(&[0xCB, 0x48]).is_err(), "ends early");
    }

    #[test]
    fn inflate_at_most_stops_a_bomb_at_its_limit() {
        let bomb = crate::archive::deflate::deflate(&vec![0u8; 8 << 20], 6);
        assert_eq!(inflate_at_most(&bomb, 1000).unwrap(), vec![0u8; 1000]);
        let small = crate::archive::deflate::deflate(b"hello", 6);
        assert_eq!(inflate_at_most(&small, 1000).unwrap(), b"hello");
    }

    #[test]
    fn output_comes_in_pieces_of_about_the_limit() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let packed = crate::archive::deflate::deflate(&data, 6);
        let mut inflater = Inflater::new();
        let mut out = Vec::new();
        let mut source: &[u8] = &packed;
        let mut calls = 0;
        loop {
            let before = out.len();
            let done = inflater.inflate(&mut source, &mut out, 4096).unwrap();
            assert!(out.len() - before <= 4096 + 258);
            calls += 1;
            if done {
                break;
            }
        }
        assert!(calls > 10);
        assert_eq!(out, data);
    }

    #[test]
    fn a_preset_window_is_reachable() {
        // Fixed block: literal 'x', then a match of length 3 at distance 2
        // reaching into the preset "ab".
        let mut inflater = Inflater::new();
        inflater.preset(b"ab");
        let mut writer = crate::archive::deflate::BitWriter::default();
        writer.bits(1, 1);
        writer.bits(1, 2);
        let (lit, _) = crate::archive::deflate::fixed_codes();
        let put = |w: &mut crate::archive::deflate::BitWriter, (code, len): (u16, u8)| w.bits(code as u32, len as u32);
        put(&mut writer, lit[b'x' as usize]);
        put(&mut writer, lit[257]);
        writer.bits(reverse(1, 5), 5);
        put(&mut writer, lit[256]);
        let data = writer.finish();
        let mut out = Vec::new();
        let mut source: &[u8] = &data;
        assert!(inflater.inflate(&mut source, &mut out, usize::MAX).unwrap());
        assert_eq!(out, b"xbxb");
    }
}
