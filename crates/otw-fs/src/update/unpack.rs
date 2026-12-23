//! What the boot stub needs to start a packed kernel (#1782): the packed
//! kernel's section found in a PE image, its header read, the kernel
//! inflated into one buffer and its Adler-32 checked.
//!
//! A packed kernel is the small UEFI program `baremetal/boot` (the boot
//! stub) with the kernel, deflated, in a section of its own named
//! [`SECTION`]: a [`Header`], then a raw deflate stream (RFC 1951).
//! Packing (`super::packed`) halves the room a kernel takes on the EFI
//! system partition, which is what let a 40 MiB partition hold the
//! installed kernel and a staged one.
//!
//! This file is the stub's as well (`#[path]` in `baremetal/boot`): it
//! uses `core` alone, allocates nothing and does not panic on any input.
//! The whole output is in memory, so the window back-references copy from
//! is the output itself.

/// The packed kernel's section.
pub const SECTION: [u8; 8] = *b".otwkrnl";
/// The section's first bytes.
pub const MAGIC: [u8; 8] = *b"OTWPACK1";
/// The header's size.
pub const HEADER: usize = 24;

/// The section's header: magic, the kernel's size, the deflated stream's
/// size, the kernel's Adler-32, a reserved word (all little-endian).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub size: u32,
    pub packed: u32,
    pub adler32: u32,
}

impl Header {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.get(..8)? != MAGIC {
            return None;
        }
        let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let header = Self { size: word(8)?, packed: word(12)?, adler32: word(16)? };
        (bytes.len() >= HEADER + header.packed as usize).then_some(header)
    }

    pub fn bytes(&self) -> [u8; HEADER] {
        let mut out = [0u8; HEADER];
        out[..8].copy_from_slice(&MAGIC);
        out[8..12].copy_from_slice(&self.size.to_le_bytes());
        out[12..16].copy_from_slice(&self.packed.to_le_bytes());
        out[16..20].copy_from_slice(&self.adler32.to_le_bytes());
        out
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// Section `name` of PE image `image`: where its bytes are, and how many,
/// in the file (`mapped` false: `PointerToRawData`, `SizeOfRawData`) or in
/// the image as loaded (`mapped`: `VirtualAddress`, `VirtualSize`).
pub fn section(image: &[u8], name: &[u8; 8], mapped: bool) -> Option<(usize, usize)> {
    let pe = u32_at(image, 0x3C)?;
    if image.get(..2)? != b"MZ" || image.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let count = u16_at(image, pe + 6)?;
    let table = pe + 24 + u16_at(image, pe + 20)?;
    (0..count).find_map(|i| {
        let at = table + i * 40;
        if image.get(at..at + 8)? != name {
            return None;
        }
        let (virtual_size, address, raw_size, raw_at) = (u32_at(image, at + 8)?, u32_at(image, at + 12)?, u32_at(image, at + 16)?, u32_at(image, at + 20)?);
        let (start, len) = if mapped { (address, virtual_size) } else { (raw_at, raw_size.min(virtual_size)) };
        (start.checked_add(len)? <= image.len()).then_some((start, len))
    })
}

/// Adler-32 (RFC 1950).
pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 bytes keep the sums below 2^32 between the reductions.
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// Why a stream did not inflate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The input ended inside the stream.
    Truncated,
    /// More output than the buffer holds.
    TooLong,
    /// Not a deflate stream (a bad block type, code or distance).
    Invalid,
}

const LENGTH_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
const CODE_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
/// Codes this long or shorter are decoded with one look-up.
const FAST: u32 = 9;

/// The input, a bit at a time from the lowest.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    buffer: u64,
    count: u32,
}

impl Bits<'_> {
    /// At least `n` (≤ 32) bits in the buffer; past the end of the input
    /// they are zeros, which [`Self::overrun`] tells.
    fn fill(&mut self, n: u32) {
        while self.count < n {
            let byte = self.data.get(self.at).copied().unwrap_or(0);
            self.at += 1;
            self.buffer |= (byte as u64) << self.count;
            self.count += 8;
        }
    }

    fn take(&mut self, n: u32) -> Result<u32, Error> {
        if n == 0 {
            return Ok(0);
        }
        self.fill(n);
        let value = (self.buffer & ((1u64 << n) - 1)) as u32;
        self.buffer >>= n;
        self.count -= n;
        if self.overrun() {
            return Err(Error::Truncated);
        }
        Ok(value)
    }

    /// Whether bits past the end of the input were used.
    fn overrun(&self) -> bool {
        self.at > self.data.len() + (self.count / 8) as usize
    }
}

/// A canonical Huffman code (puff's tables, and a look-up for short codes).
struct Code {
    count: [u16; 16],
    symbol: [u16; 288],
    /// For the next FAST bits: the symbol and its length (`len << 9 |
    /// symbol`), 0 for a longer code.
    fast: [u16; 1 << FAST],
}

impl Code {
    fn new(lengths: &[u8]) -> Result<Self, Error> {
        let mut code = Self { count: [0; 16], symbol: [0; 288], fast: [0; 1 << FAST] };
        if lengths.len() > 288 {
            return Err(Error::Invalid);
        }
        for &len in lengths {
            if len > 15 {
                return Err(Error::Invalid);
            }
            code.count[len as usize] += 1;
        }
        code.count[0] = 0;
        // Over-subscribed is not a code; incomplete is allowed (a single
        // distance code).
        let mut left = 1i32;
        for len in 1..16 {
            left = (left << 1) - code.count[len] as i32;
            if left < 0 {
                return Err(Error::Invalid);
            }
        }
        let mut offsets = [0u16; 16];
        for len in 1..15 {
            offsets[len + 1] = offsets[len] + code.count[len];
        }
        for (symbol, &len) in lengths.iter().enumerate() {
            if len != 0 {
                code.symbol[offsets[len as usize] as usize] = symbol as u16;
                offsets[len as usize] += 1;
            }
        }
        // The look-up: each short code, bit-reversed (codes are sent from
        // their highest bit), at every index that starts with it.
        let mut next = 0u32;
        let mut index = 0usize;
        for len in 1..=FAST {
            for _ in 0..code.count[len as usize] {
                let reversed = next.reverse_bits() >> (32 - len);
                let entry = ((len as u16) << 9) | code.symbol[index];
                let mut at = reversed as usize;
                while at < 1 << FAST {
                    code.fast[at] = entry;
                    at += 1 << len;
                }
                next += 1;
                index += 1;
            }
            next <<= 1;
        }
        Ok(code)
    }

    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, Error> {
        bits.fill(FAST);
        let entry = self.fast[(bits.buffer & ((1 << FAST) - 1)) as usize];
        if entry != 0 {
            let len = (entry >> 9) as u32;
            bits.take(len)?;
            return Ok(entry & 0x1FF);
        }
        // Longer: a bit at a time (puff's decode).
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= bits.take(1)? as i32;
            let count = self.count[len] as i32;
            if code - first < count {
                return self.symbol.get((index + code - first) as usize).copied().ok_or(Error::Invalid);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Error::Invalid)
    }
}

/// Inflate the raw deflate stream `input` into `out`: the bytes written.
pub fn inflate(input: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    let mut bits = Bits { data: input, at: 0, buffer: 0, count: 0 };
    let mut at = 0usize;
    loop {
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => {
                // Stored: from the next byte, LEN and its complement.
                let drop = bits.count % 8;
                bits.take(drop)?;
                let len = bits.take(16)? as usize;
                if bits.take(16)? as usize != !len & 0xFFFF {
                    return Err(Error::Invalid);
                }
                for _ in 0..len {
                    *out.get_mut(at).ok_or(Error::TooLong)? = bits.take(8)? as u8;
                    at += 1;
                }
            }
            1 => {
                let mut lengths = [0u8; 288 + 30];
                for (i, len) in lengths.iter_mut().enumerate() {
                    *len = match i {
                        0..=143 => 8,
                        144..=255 => 9,
                        256..=279 => 7,
                        280..=287 => 8,
                        _ => 5,
                    };
                }
                at = codes(&mut bits, out, at, &Code::new(&lengths[..288])?, &Code::new(&lengths[288..])?)?;
            }
            2 => {
                let literals = bits.take(5)? as usize + 257;
                let distances = bits.take(5)? as usize + 1;
                let lengths_count = bits.take(4)? as usize + 4;
                if literals > 286 || distances > 30 {
                    return Err(Error::Invalid);
                }
                let mut code_lengths = [0u8; 19];
                for &index in CODE_ORDER.iter().take(lengths_count) {
                    code_lengths[index] = bits.take(3)? as u8;
                }
                let lengths_code = Code::new(&code_lengths)?;
                let mut lengths = [0u8; 286 + 30];
                let mut i = 0;
                while i < literals + distances {
                    let symbol = lengths_code.decode(&mut bits)?;
                    let (value, repeat) = match symbol {
                        0..=15 => (symbol as u8, 1),
                        16 if i > 0 => (lengths[i - 1], 3 + bits.take(2)? as usize),
                        17 => (0, 3 + bits.take(3)? as usize),
                        18 => (0, 11 + bits.take(7)? as usize),
                        _ => return Err(Error::Invalid),
                    };
                    if i + repeat > literals + distances {
                        return Err(Error::Invalid);
                    }
                    lengths[i..i + repeat].fill(value);
                    i += repeat;
                }
                if lengths[256] == 0 {
                    return Err(Error::Invalid);
                }
                at = codes(&mut bits, out, at, &Code::new(&lengths[..literals])?, &Code::new(&lengths[literals..literals + distances])?)?;
            }
            _ => return Err(Error::Invalid),
        }
        if last {
            return Ok(at);
        }
    }
}

/// A compressed block's symbols, to its end code.
fn codes(bits: &mut Bits<'_>, out: &mut [u8], mut at: usize, literals: &Code, distances: &Code) -> Result<usize, Error> {
    loop {
        let symbol = literals.decode(bits)? as usize;
        if symbol < 256 {
            *out.get_mut(at).ok_or(Error::TooLong)? = symbol as u8;
            at += 1;
            continue;
        }
        if symbol == 256 {
            return Ok(at);
        }
        let index = symbol - 257;
        let len = *LENGTH_BASE.get(index).ok_or(Error::Invalid)? as usize + bits.take(LENGTH_EXTRA[index] as u32)? as usize;
        let index = distances.decode(bits)? as usize;
        let distance = *DIST_BASE.get(index).ok_or(Error::Invalid)? as usize + bits.take(DIST_EXTRA[index] as u32)? as usize;
        if distance > at {
            return Err(Error::Invalid);
        }
        if at + len > out.len() {
            return Err(Error::TooLong);
        }
        if distance >= len {
            out.copy_within(at - distance..at - distance + len, at);
        } else {
            // Overlapping: the bytes repeat.
            for i in at..at + len {
                out[i] = out[i - distance];
            }
        }
        at += len;
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;
    use crate::archive::deflate::deflate;

    fn round_trip(data: &[u8], level: u32) {
        let packed = deflate(data, level);
        let mut out = vec![0u8; data.len()];
        assert_eq!(inflate(&packed, &mut out), Ok(data.len()), "level {level}, {} bytes", data.len());
        assert!(out == data, "level {level}");
    }

    /// Bytes like a program's: runs, repeats near and far, noise.
    fn sample(len: usize) -> Vec<u8> {
        let mut state = 0x1234_5678u32;
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            match state >> 29 {
                0 => out.extend(core::iter::repeat_n((state >> 8) as u8, (state >> 16) as usize % 40)),
                1 | 2 if out.len() > 300 => {
                    let back = 1 + (state >> 4) as usize % out.len().min(40_000);
                    let start = out.len() - back;
                    for i in 0..(3 + (state >> 20) as usize % 200) {
                        out.push(out[start + i % back]);
                    }
                }
                _ => out.extend_from_slice(&state.to_le_bytes()),
            }
        }
        out.truncate(len);
        out
    }

    #[test]
    fn what_deflate_makes_inflates_back_at_every_level() {
        for level in [0, 1, 6, 9] {
            for len in [0, 1, 100, 70_000, 300_000] {
                round_trip(&sample(len), level);
            }
        }
        round_trip(&[0u8; 200_000], 9);
        round_trip(b"abcabcabcabcabcabcabcabcabcabcabcabc", 9);
    }

    #[test]
    fn fixed_and_stored_blocks_inflate() {
        // Python's zlib (wbits -15, Z_FIXED) of "hello hello hello\n", and
        // its stored block of "abc" (level 0).
        let fixed = [0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x90, 0x5c, 0x00];
        let mut out = [0u8; 64];
        assert_eq!(inflate(&fixed, &mut out), Ok(18));
        assert_eq!(&out[..18], b"hello hello hello\n");
        let stored = [0x01, 0x03, 0x00, 0xfc, 0xff, b'a', b'b', b'c'];
        assert_eq!(inflate(&stored, &mut out), Ok(3));
        assert_eq!(&out[..3], b"abc");
    }

    #[test]
    fn broken_input_is_an_error_never_a_panic() {
        let data = sample(50_000);
        let packed = deflate(&data, 9);
        let mut out = vec![0u8; data.len()];
        assert_eq!(inflate(&packed[..packed.len() / 2], &mut out), Err(Error::Truncated));
        let mut small = vec![0u8; data.len() - 1];
        assert_eq!(inflate(&packed, &mut small), Err(Error::TooLong));
        assert_eq!(inflate(&[0x07], &mut out), Err(Error::Invalid), "block type 3");
        // Every byte flipped in turn: an error or other bytes, no panic.
        for i in (0..packed.len()).step_by(97) {
            let mut bad = packed.clone();
            bad[i] ^= 0x5A;
            let _ = inflate(&bad, &mut out);
        }
        assert_eq!(inflate(&[], &mut out), Err(Error::Truncated));
    }

    #[test]
    fn adler32_is_rfc_1950_s() {
        assert_eq!(adler32(b""), 1);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32(&[0xFF; 100_000]), {
            let (mut a, mut b) = (1u64, 0u64);
            for _ in 0..100_000 {
                a = (a + 0xFF) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16 | a) as u32
        });
    }

    #[test]
    fn headers_round_trip_and_short_ones_are_refused() {
        let header = Header { size: 26_000_000, packed: 4, adler32: 0xDEAD_BEEF };
        let mut bytes = header.bytes().to_vec();
        assert_eq!(Header::parse(&bytes), None, "the stream is missing");
        bytes.extend_from_slice(&[1, 2, 3, 4]);
        assert_eq!(Header::parse(&bytes), Some(header));
        bytes[0] = b'X';
        assert_eq!(Header::parse(&bytes), None);
    }
}
