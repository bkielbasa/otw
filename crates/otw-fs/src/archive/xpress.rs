//! XPRESS, Windows' fast compression, both ways: the plain form (LZ77)
//! and the Huffman one, as Microsoft describes them in [MS-XCA] ("Xpress
//! Compression Algorithm"). Both work on a whole buffer, and neither says
//! how long the unpacked data is: the caller knows.
//!
//! Plain: 32 flags at a time (the first in the top bit) for what follows
//! them, 0 a byte as it is, 1 a match: 16 bits of distance - 1 (13) and
//! length - 3 (3), a length past those in half a byte that two matches
//! share, then a byte, then 16 bits, then 32.
//!
//! Huffman: for each 65,536 bytes unpacked the lengths of 512 codes, half
//! a byte each, then 16-bit words of codes: a byte (below 256), or a match
//! by the bits of its distance and the length - 3 up to 15, a longer one
//! in bytes between the words, and the rest of the distance.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::deflate::code_lengths;

/// The data is not what the algorithm makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corrupt;

/// A byte as it is, or a match of `length` bytes `distance` before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Byte(u8),
    Match { length: usize, distance: usize },
}

const HASH_BITS: u32 = 15;
/// How many places a match is looked for at.
const CHAIN: usize = 32;
const NONE: u32 = u32::MAX;
const SHORTEST: usize = 3;

/// `data` as bytes and matches of at most `window` back.
fn tokens(data: &[u8], window: usize) -> Vec<Token> {
    let hash = |at: usize| {
        let three = u32::from(data[at]) | u32::from(data[at + 1]) << 8 | u32::from(data[at + 2]) << 16;
        (three.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let mut head = vec![NONE; 1 << HASH_BITS];
    let mut before = vec![NONE; data.len()];
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (mut length, mut distance) = (0, 0);
        if at + SHORTEST <= data.len() {
            let mut place = head[hash(at)];
            for _ in 0..CHAIN {
                if place == NONE || at - place as usize > window {
                    break;
                }
                let from = place as usize;
                let same = data[at..].iter().zip(&data[from..]).take_while(|(a, b)| a == b).count();
                if same > length {
                    (length, distance) = (same, at - from);
                }
                // (Long enough: looking on would cost more than it gives.)
                if length >= 256 {
                    break;
                }
                place = before[from];
            }
        }
        let step = if length >= SHORTEST {
            out.push(Token::Match { length, distance });
            length
        } else {
            out.push(Token::Byte(data[at]));
            1
        };
        for passed in at..(at + step).min(data.len().saturating_sub(SHORTEST - 1)) {
            let slot = hash(passed);
            before[passed] = head[slot];
            head[slot] = passed as u32;
        }
        at += step;
    }
    out
}

/// Copy a match to the end of `out`.
fn copy(out: &mut Vec<u8>, length: usize, distance: usize, size: usize) -> Result<(), Corrupt> {
    let from = out.len().checked_sub(distance).ok_or(Corrupt)?;
    if distance == 0 || length > size - out.len() {
        return Err(Corrupt);
    }
    for i in from..from + length {
        out.push(out[i]);
    }
    Ok(())
}

/// The packed bytes, read front to back.
struct Source<'a> {
    data: &'a [u8],
    at: usize,
}

impl Source<'_> {
    fn number(&mut self, bytes: usize) -> Result<usize, Corrupt> {
        let part = self.data.get(self.at..self.at + bytes).ok_or(Corrupt)?;
        self.at += bytes;
        Ok(part.iter().rev().fold(0, |value, &b| value << 8 | usize::from(b)))
    }
}

/// How far back a plain match may reach.
const PLAIN_WINDOW: usize = 0x2000;

/// Pack `data` in the plain form.
pub fn pack(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 4];
    // The flags' place, those there and how many.
    let (mut place, mut flags, mut count) = (0, 0u32, 0);
    // The byte whose upper half is free.
    let mut half: Option<usize> = None;
    for token in tokens(data, PLAIN_WINDOW) {
        flags <<= 1;
        match token {
            Token::Byte(byte) => out.push(byte),
            Token::Match { length, distance } => {
                flags |= 1;
                let length = length - SHORTEST;
                out.extend((((distance - 1) << 3 | length.min(7)) as u16).to_le_bytes());
                if let Some(rest) = length.checked_sub(7) {
                    match half.take() {
                        Some(at) => out[at] |= (rest.min(15) << 4) as u8,
                        None => {
                            half = Some(out.len());
                            out.push(rest.min(15) as u8);
                        }
                    }
                    if rest >= 15 {
                        out.push((rest - 15).min(255) as u8);
                    }
                    if rest >= 15 + 255 {
                        longest(&mut out, length);
                    }
                }
            }
        }
        count += 1;
        if count == 32 {
            out[place..place + 4].copy_from_slice(&flags.to_le_bytes());
            (place, flags, count) = (out.len(), 0, 0);
            out.extend([0; 4]);
        }
    }
    // The flags left over say matches, where the data ends.
    let rest = 32 - count;
    let flags = ((u64::from(flags) << rest) | ((1u64 << rest) - 1)) as u32;
    out[place..place + 4].copy_from_slice(&flags.to_le_bytes());
    out
}

/// A length in 16 bits, or 0 there and it in 32.
fn longest(out: &mut Vec<u8>, length: usize) {
    if length < 0x1_0000 {
        out.extend((length as u16).to_le_bytes());
    } else {
        out.extend([0, 0]);
        out.extend((length as u32).to_le_bytes());
    }
}

/// Unpack `size` bytes of the plain form.
pub fn unpack(data: &[u8], size: usize) -> Result<Vec<u8>, Corrupt> {
    let mut source = Source { data, at: 0 };
    let mut out = Vec::new();
    let (mut flags, mut count) = (0, 0);
    let mut half: Option<usize> = None;
    while out.len() < size {
        if count == 0 {
            (flags, count) = (source.number(4)?, 32);
        }
        count -= 1;
        if flags >> count & 1 == 0 {
            out.push(source.number(1)? as u8);
            continue;
        }
        let word = source.number(2)?;
        let mut length = word & 7;
        if length == 7 {
            let nibble = match half.take() {
                Some(at) => usize::from(data[at] >> 4),
                None => {
                    half = Some(source.at);
                    source.number(1)? & 15
                }
            };
            length += nibble;
            if nibble == 15 {
                let byte = source.number(1)?;
                length += byte;
                if byte == 255 {
                    length = longer(&mut source, 7 + 15)?;
                }
            }
        }
        copy(&mut out, length + SHORTEST, (word >> 3) + 1, size)?;
    }
    // Windows' Decompress refuses data of more than `size` bytes, not a
    // byte after it (nana2588.cpp's `levels`): whether another byte or
    // match is there.
    if count == 0 {
        let Ok(next) = source.number(4) else { return Ok(out) };
        (flags, count) = (next, 32);
    }
    let next = if flags >> (count - 1) & 1 == 0 { 1 } else { 2 };
    if data.len() - source.at >= next { Err(Corrupt) } else { Ok(out) }
}

/// A length [`longest`] wrote: never less than what has a shorter form.
fn longer(source: &mut Source<'_>, least: usize) -> Result<usize, Corrupt> {
    let mut length = source.number(2)?;
    if length == 0 {
        length = source.number(4)?;
    }
    if length < least { Err(Corrupt) } else { Ok(length) }
}

/// Codes of the Huffman form, their longest, and the bytes unpacked that
/// one table is for.
const SYMBOLS: usize = 512;
const LONGEST_CODE: usize = 15;
const CHUNK: usize = 0x1_0000;
/// Where the data ends (else a match of 3 at 1).
const END: usize = 256;

/// The first code of each length, the lengths of `lengths` in order.
fn first_codes(lengths: &[u8]) -> Result<[u32; LONGEST_CODE + 2], Corrupt> {
    let mut first = [0u32; LONGEST_CODE + 2];
    for length in 1..=LONGEST_CODE {
        let number = lengths.iter().filter(|&&l| usize::from(l) == length).count() as u32;
        first[length + 1] = (first[length] + number) << 1;
        if first[length] + number > 1 << length {
            return Err(Corrupt);
        }
    }
    Ok(first)
}

/// The words of codes, with whole bytes put between them: a word's place
/// is kept two ahead, as the reader takes them.
struct Words {
    out: Vec<u8>,
    places: [usize; 2],
    word: u32,
    free: u32,
}

impl Words {
    fn new(mut out: Vec<u8>) -> Self {
        let at = out.len();
        out.extend([0; 4]);
        Words { out, places: [at, at + 2], word: 0, free: 16 }
    }

    fn put(&mut self, bits: u32, count: u32) {
        if self.free >= count {
            self.free -= count;
            self.word = self.word << count | bits;
            return;
        }
        let left = count - self.free;
        self.word = self.word << self.free | bits >> left;
        self.store();
        self.places = [self.places[1], self.out.len()];
        self.out.extend([0; 2]);
        self.free = 16 - left;
        self.word = bits & ((1 << left) - 1);
    }

    fn store(&mut self) {
        let at = self.places[0];
        self.out[at..at + 2].copy_from_slice(&(self.word as u16).to_le_bytes());
    }

    fn end(mut self) -> Vec<u8> {
        self.word <<= self.free;
        self.store();
        self.out
    }
}

/// A match's symbol, and the distance's bits after the code (how many,
/// which).
fn symbol(length: usize, distance: usize) -> (usize, u32, u32) {
    let bits = distance.ilog2();
    (256 + (bits as usize) * 16 + (length - SHORTEST).min(15), bits, distance as u32 - (1 << bits))
}

/// Pack `data` in the Huffman form.
pub fn pack_huffman(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let tokens = tokens(data, CHUNK - 1);
    let mut tokens = tokens.as_slice();
    loop {
        // A table for the tokens that begin in its bytes.
        let (mut number, mut bytes) = (0, 0);
        while bytes < CHUNK && number < tokens.len() {
            bytes += match tokens[number] {
                Token::Byte(_) => 1,
                Token::Match { length, .. } => length,
            };
            number += 1;
        }
        let (chunk, rest) = tokens.split_at(number);
        let last = rest.is_empty();
        let mut counts = [0u32; SYMBOLS];
        for token in chunk {
            match *token {
                Token::Byte(byte) => counts[usize::from(byte)] += 1,
                Token::Match { length, distance } => counts[symbol(length, distance).0] += 1,
            }
        }
        counts[END] += u32::from(last);
        let lengths = code_lengths(&counts, LONGEST_CODE as u8);
        out.extend(lengths.chunks(2).map(|pair| pair[0] | pair[1] << 4));
        let mut next = first_codes(&lengths).expect("a tree's lengths");
        // (Ordered by length, then by symbol.)
        let codes: Vec<u32> = lengths
            .iter()
            .map(|&length| {
                let code = &mut next[usize::from(length)];
                *code += 1;
                *code - 1
            })
            .collect();
        let mut words = Words::new(out);
        let put = |words: &mut Words, symbol: usize| words.put(codes[symbol], lengths[symbol].into());
        for token in chunk {
            match *token {
                Token::Byte(byte) => put(&mut words, byte.into()),
                Token::Match { length, distance } => {
                    let (symbol, bits, low) = symbol(length, distance);
                    put(&mut words, symbol);
                    if let Some(rest) = (length - SHORTEST).checked_sub(15) {
                        words.out.push(rest.min(255) as u8);
                        if rest >= 255 {
                            longest(&mut words.out, length - SHORTEST);
                        }
                    }
                    words.put(low, bits);
                }
            }
        }
        if last {
            put(&mut words, END);
        }
        out = words.end();
        if last {
            return out;
        }
        tokens = rest;
    }
}

/// Unpack `size` bytes of the Huffman form.
pub fn unpack_huffman(data: &[u8], size: usize) -> Result<Vec<u8>, Corrupt> {
    let mut source = Source { data, at: 0 };
    let mut out = Vec::new();
    while out.len() < size {
        let table = data.get(source.at..source.at + SYMBOLS / 2).ok_or(Corrupt)?;
        source.at += SYMBOLS / 2;
        let lengths: Vec<u8> = table.iter().flat_map(|&pair| [pair & 15, pair >> 4]).collect();
        let first = first_codes(&lengths)?;
        // The symbols by length, then in order; where each length's begin.
        let mut order: Vec<usize> = (0..SYMBOLS).filter(|&s| lengths[s] != 0).collect();
        order.sort_by_key(|&s| lengths[s]);
        let mut starts = [0usize; LONGEST_CODE + 2];
        for length in 1..=LONGEST_CODE {
            starts[length + 1] = starts[length] + order[starts[length]..].iter().take_while(|&&s| usize::from(lengths[s]) == length).count();
        }
        let mut bits = Bits { value: 0, ready: 0 };
        bits.value = (source.number(2)? as u32) << 16 | source.number(2)? as u32;
        bits.ready = 16;
        let end = out.len() + CHUNK.min(size - out.len());
        while out.len() < end {
            let (length, index) = (1..=LONGEST_CODE)
                .find_map(|length| {
                    let index = ((bits.value >> (32 - length)) as usize).checked_sub(first[length] as usize)?;
                    (index < starts[length + 1] - starts[length]).then_some((length, index))
                })
                .ok_or(Corrupt)?;
            let symbol = order[starts[length] + index];
            bits.take(length as u32, &mut source)?;
            if symbol < 256 {
                out.push(symbol as u8);
                continue;
            }
            let (mut length, count) = ((symbol - 256) & 15, ((symbol - 256) >> 4) as u32);
            if length == 15 {
                let byte = source.number(1)?;
                length = if byte == 255 { longer(&mut source, 15)? } else { length + byte };
            }
            let distance = (1 << count) + if count == 0 { 0 } else { (bits.value >> (32 - count)) as usize };
            bits.take(count, &mut source)?;
            // (What there is room for, as Windows' does.)
            let length = (length + SHORTEST).min(size - out.len());
            copy(&mut out, length, distance, size)?;
        }
    }
    Ok(out)
}

/// The next bits of the words, at the top: 16 and `ready` of them at least
/// (past the data's end, zeros).
struct Bits {
    value: u32,
    ready: i32,
}

impl Bits {
    fn take(&mut self, count: u32, source: &mut Source<'_>) -> Result<(), Corrupt> {
        self.value = self.value.checked_shl(count).unwrap_or(0);
        self.ready -= count as i32;
        if self.ready < 0 {
            let word = if source.at + 2 <= source.data.len() { source.number(2)? as u32 } else { 0 };
            self.value |= word << -self.ready;
            self.ready += 16;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "xpress_tests.rs"]
mod tests;
