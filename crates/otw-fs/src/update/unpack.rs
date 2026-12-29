//! What the boot stub needs to start a packed kernel (#1782): the packed
//! kernel's section found in a PE image, its header read, the kernel
//! unpacked into one buffer and its Adler-32 checked.
//!
//! A packed kernel is the small UEFI program `baremetal/boot` (the boot
//! stub) with the kernel, compressed, in a section of its own named
//! [`SECTION`]: a [`Header`], then a raw LZMA stream with its end marker
//! (#2605; deflate, before that, left a kernel too large for an update on
//! a 40 MiB EFI system partition). An x86_64 kernel went through the x86
//! branch filter first ([`undo_x86`]). `scripts/pack-kernel.py` makes the
//! section, `super::packed` puts it into the stub.
//!
//! This file is the stub's as well (`#[path]` in `baremetal/boot`): it
//! uses `core` alone, allocates nothing and does not panic on any input.
//! The whole output is in memory, so LZMA's dictionary is the output
//! itself; besides it the decoder takes 28 KiB of stack
//! ([`Probabilities`]; UEFI gives at least 128 KiB).

/// The packed kernel's section.
pub const SECTION: [u8; 8] = *b".otwkrnl";
/// The section's first bytes ("OTWPACK1" was a deflated kernel's).
pub const MAGIC: [u8; 8] = *b"OTWPACK2";
/// The header's size.
pub const HEADER: usize = 24;

/// The section's header: magic, the kernel's size, the stream's size, the
/// kernel's Adler-32 (little-endian), LZMA's properties byte, the filter
/// (0 none, 1 x86), two zero bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub size: u32,
    pub packed: u32,
    pub adler32: u32,
    pub properties: Properties,
    /// The kernel went through the x86 branch filter.
    pub x86: bool,
}

impl Header {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.get(..8)? != MAGIC {
            return None;
        }
        let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let &[properties, filter @ (0 | 1), 0, 0] = bytes.get(20..HEADER)? else {
            return None;
        };
        let header = Self { size: word(8)?, packed: word(12)?, adler32: word(16)?, properties: Properties::parse(properties)?, x86: filter == 1 };
        (bytes.len() >= HEADER + header.packed as usize).then_some(header)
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

/// Why a section did not unpack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The header is not one, or more is said to follow it than does.
    Header,
    /// The input ended inside the stream.
    Truncated,
    /// More output than the buffer holds.
    TooLong,
    /// The stream ended before the buffer was full.
    TooShort,
    /// Not an LZMA stream (a distance before the output's start, a bad
    /// first byte or end).
    Invalid,
    /// The output's Adler-32 is not the header's.
    Checksum,
}

/// Unpack `section` (a [`Header`] and its stream) into `out`, which has
/// the header's `size`. Only when this is `Ok` is `out` the kernel packed.
pub fn unpack(section: &[u8], out: &mut [u8]) -> Result<(), Error> {
    let header = Header::parse(section).ok_or(Error::Header)?;
    let stream = section.get(HEADER..HEADER + header.packed as usize).ok_or(Error::Header)?;
    if out.len() != header.size as usize {
        return Err(Error::Header);
    }
    if lzma(stream, header.properties, out)? != out.len() {
        return Err(Error::TooShort);
    }
    if header.x86 {
        undo_x86(out);
    }
    if adler32(out) != header.adler32 {
        return Err(Error::Checksum);
    }
    Ok(())
}

/// How many bits of what choose a probability: the literal's previous byte
/// (`lc`), the literal's position (`lp`), other symbols' position (`pb`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Properties {
    lc: u8,
    lp: u8,
    pb: u8,
}

impl Properties {
    /// From LZMA's properties byte, `(pb * 5 + lp) * 9 + lc`; `lc + lp` at
    /// most 4 (LZMA2's limit too), which [`Probabilities`] has room for.
    pub fn parse(byte: u8) -> Option<Self> {
        let (lc, lp, pb) = (byte % 9, byte / 9 % 5, byte / 45);
        (pb <= 4 && lc + lp <= 4).then_some(Self { lc, lp, pb })
    }
}

/// An adaptive probability that the next bit is 0, of 2048.
type Probability = u16;
const EVEN: Probability = 1024;
/// The states: what the last symbols were (below 7, the last was a literal).
const STATES: usize = 12;

struct Lengths {
    long: [Probability; 2],
    low: [[Probability; 8]; 16],
    middle: [[Probability; 8]; 16],
    high: [Probability; 256],
}

const LENGTHS: Lengths = Lengths { long: [EVEN; 2], low: [[EVEN; 8]; 16], middle: [[EVEN; 8]; 16], high: [EVEN; 256] };

struct Probabilities {
    literal: [[Probability; 0x300]; 16],
    is_match: [[Probability; 16]; STATES],
    is_repeat: [Probability; STATES],
    is_repeat_0: [Probability; STATES],
    is_repeat_0_long: [[Probability; 16]; STATES],
    is_repeat_1: [Probability; STATES],
    is_repeat_2: [Probability; STATES],
    slot: [[Probability; 64]; 4],
    distance: [Probability; 115],
    align: [Probability; 16],
    lengths: Lengths,
    repeat_lengths: Lengths,
}

/// The range decoder over the input.
struct Range<'a> {
    data: &'a [u8],
    at: usize,
    range: u32,
    code: u32,
}

impl Range<'_> {
    /// Past the end of the input the bytes are zeros, and `at` tells.
    #[inline(always)]
    fn normalize(&mut self) {
        if self.range < 1 << 24 {
            self.range <<= 8;
            self.code = self.code << 8 | self.data.get(self.at).copied().unwrap_or(0) as u32;
            self.at += 1;
        }
    }

    #[inline(always)]
    fn bit(&mut self, probability: &mut Probability) -> usize {
        self.normalize();
        // The probability stays within 31..=2017, so neither part is empty.
        let bound = (self.range >> 11) * *probability as u32;
        if self.code < bound {
            self.range = bound;
            *probability += (2048 - *probability) >> 5;
            0
        } else {
            self.range -= bound;
            self.code -= bound;
            *probability -= *probability >> 5;
            1
        }
    }

    /// `count` bits of even odds.
    fn direct(&mut self, count: u32) -> u32 {
        let mut value = 0;
        for _ in 0..count {
            self.normalize();
            self.range >>= 1;
            let one = self.code >= self.range;
            if one {
                self.code -= self.range;
            }
            value = value << 1 | one as u32;
        }
        value
    }

    /// A number below `N` (a power of two), its highest bit first.
    #[inline(always)]
    fn tree<const N: usize>(&mut self, probabilities: &mut [Probability; N]) -> usize {
        let mut node = 1;
        while node < N {
            node = node << 1 | self.bit(&mut probabilities[node]);
        }
        node - N
    }

    /// A number of `count` bits, its lowest first.
    fn reverse_tree(&mut self, probabilities: &mut [Probability], count: u32) -> Result<u32, Error> {
        let (mut node, mut value) = (1, 0);
        for i in 0..count {
            let bit = self.bit(probabilities.get_mut(node).ok_or(Error::Invalid)?);
            node = node << 1 | bit;
            value |= (bit as u32) << i;
        }
        Ok(value)
    }

    /// A match's length, less the 2 every match has.
    fn length(&mut self, lengths: &mut Lengths, position: usize) -> usize {
        if self.bit(&mut lengths.long[0]) == 0 {
            self.tree(&mut lengths.low[position])
        } else if self.bit(&mut lengths.long[1]) == 0 {
            8 + self.tree(&mut lengths.middle[position])
        } else {
            16 + self.tree(&mut lengths.high)
        }
    }

    /// A new match's distance, less 1; all ones is the end marker.
    fn distance(&mut self, p: &mut Probabilities, length: usize) -> Result<u32, Error> {
        let slot = self.tree(&mut p.slot[length.min(3)]) as u32;
        if slot < 4 {
            return Ok(slot);
        }
        let bits = (slot >> 1) - 1;
        let base = (2 | slot & 1) << bits;
        if slot < 14 {
            let probabilities = p.distance.get_mut((base - slot) as usize..).ok_or(Error::Invalid)?;
            return Ok(base + self.reverse_tree(probabilities, bits)?);
        }
        let high = self.direct(bits - 4) << 4;
        Ok(base + high + self.reverse_tree(&mut p.align, 4)?)
    }
}

/// Decode the raw LZMA stream `input`, which ends with the end marker, into
/// `out`: the bytes written.
pub fn lzma(input: &[u8], properties: Properties, out: &mut [u8]) -> Result<usize, Error> {
    // The range coder's first byte is 0, its first code the four after it.
    let Some((&[first, code @ ..], _)) = input.split_first_chunk::<5>() else {
        return Err(Error::Truncated);
    };
    if first != 0 {
        return Err(Error::Invalid);
    }
    let mut range = Range { data: input, at: 5, range: u32::MAX, code: u32::from_be_bytes(code) };
    let mut p = Probabilities {
        literal: [[EVEN; 0x300]; 16],
        is_match: [[EVEN; 16]; STATES],
        is_repeat: [EVEN; STATES],
        is_repeat_0: [EVEN; STATES],
        is_repeat_0_long: [[EVEN; 16]; STATES],
        is_repeat_1: [EVEN; STATES],
        is_repeat_2: [EVEN; STATES],
        slot: [[EVEN; 64]; 4],
        distance: [EVEN; 115],
        align: [EVEN; 16],
        lengths: LENGTHS,
        repeat_lengths: LENGTHS,
    };
    let Properties { lc, lp, pb } = properties;
    let (literal_mask, position_mask) = ((1usize << lp) - 1, (1usize << pb) - 1);
    let mut state = 0usize;
    // The last four distances, each less 1.
    let mut recent = [0u32; 4];
    let mut at = 0usize;
    // Each turn writes a byte at least, or ends.
    loop {
        if range.at > input.len() {
            return Err(Error::Truncated);
        }
        let position = at & position_mask;
        if range.bit(&mut p.is_match[state][position]) == 0 {
            let before = if at == 0 { 0 } else { out[at - 1] as usize };
            let probabilities = &mut p.literal[((at & literal_mask) << lc) + (before >> (8 - lc))];
            let mut node = 1usize;
            if state >= 7 {
                // After a match: the byte the match would have gone on with
                // chooses the probabilities, as long as the literal is it.
                let mut other = at.checked_sub(recent[0] as usize + 1).and_then(|i| out.get(i)).copied().ok_or(Error::Invalid)? as usize;
                while node < 0x100 {
                    let expected = other >> 7 & 1;
                    other <<= 1;
                    let bit = range.bit(&mut probabilities[((1 + expected) << 8) + node]);
                    node = node << 1 | bit;
                    if bit != expected {
                        break;
                    }
                }
            }
            while node < 0x100 {
                node = node << 1 | range.bit(&mut probabilities[node]);
            }
            *out.get_mut(at).ok_or(Error::TooLong)? = node as u8;
            at += 1;
            state = match state {
                0..=3 => 0,
                4..=9 => state - 3,
                _ => state - 6,
            };
            continue;
        }
        let after_literal = state < 7;
        let length = if range.bit(&mut p.is_repeat[state]) == 0 {
            let length = range.length(&mut p.lengths, position);
            recent = [range.distance(&mut p, length)?, recent[0], recent[1], recent[2]];
            if recent[0] == u32::MAX {
                // The end marker: nothing of the input is left, and nothing
                // of the code.
                range.normalize();
                return match range.at.cmp(&input.len()) {
                    core::cmp::Ordering::Greater => Err(Error::Truncated),
                    core::cmp::Ordering::Equal if range.code == 0 => Ok(at),
                    _ => Err(Error::Invalid),
                };
            }
            state = if after_literal { 7 } else { 10 };
            length + 2
        } else {
            // One of the last four distances again, which becomes the last.
            let mut one_byte = false;
            if range.bit(&mut p.is_repeat_0[state]) == 0 {
                one_byte = range.bit(&mut p.is_repeat_0_long[state][position]) == 0;
            } else if range.bit(&mut p.is_repeat_1[state]) == 0 {
                recent.swap(0, 1);
            } else if range.bit(&mut p.is_repeat_2[state]) == 0 {
                recent = [recent[2], recent[0], recent[1], recent[3]];
            } else {
                recent = [recent[3], recent[0], recent[1], recent[2]];
            }
            if one_byte {
                state = if after_literal { 9 } else { 11 };
                1
            } else {
                state = if after_literal { 8 } else { 11 };
                range.length(&mut p.repeat_lengths, position) + 2
            }
        };
        let distance = recent[0] as usize + 1;
        if distance > at {
            return Err(Error::Invalid);
        }
        let end = at + length;
        if end > out.len() {
            return Err(Error::TooLong);
        }
        // Byte by byte: a match may run into what it writes.
        for i in at..end {
            out[i] = out[i - distance];
        }
        at = end;
    }
}

/// Undo the x86 branch filter in `code`. Before compressing, the filter
/// made the relative targets of calls and jumps (E8 and E9, their operand's
/// top byte 00 or FF) absolute, so that calls of one function are the same
/// bytes everywhere. An opcode byte just before may have been a part of an
/// instruction the filter left alone, which decides what it did here.
pub fn undo_x86(code: &mut [u8]) {
    let is_sign = |byte: u8| byte == 0 || byte == 0xFF;
    // Bit n: the byte n + 1 before is an opcode left alone.
    let mut left_alone = 0u8;
    let mut at = 0usize;
    while let Some(instruction) = code.get_mut(at..).and_then(|rest| rest.first_chunk_mut::<5>()) {
        let is_opcode = instruction[0] & 0xFE == 0xE8;
        let distance = match left_alone {
            0 => Some(0),
            1 => Some(1),
            2 => Some(2),
            4 => Some(3),
            _ => None,
        };
        match distance {
            Some(distance) if is_opcode && is_sign(instruction[4]) && (distance == 0 || !is_sign(instruction[4 - distance])) => {
                let next = (at as u32).wrapping_add(5);
                let operand = u32::from_le_bytes([instruction[1], instruction[2], instruction[3], instruction[4]]);
                let mut target = operand.wrapping_sub(next);
                let shift = 24 - 8 * distance as u32;
                if distance != 0 && is_sign((target >> shift) as u8) {
                    target = (target ^ ((0x100 << shift) - 1)).wrapping_sub(next);
                }
                // 25 bits, sign-extended.
                let target = ((target << 7) as i32 >> 7) as u32;
                instruction[1..].copy_from_slice(&target.to_le_bytes());
                left_alone = 0;
                at += 5;
            }
            _ => {
                left_alone = (left_alone << 1 | is_opcode as u8) & 7;
                at += 1;
            }
        }
    }
}

#[cfg(test)]
#[path = "unpack_tests.rs"]
mod tests;
